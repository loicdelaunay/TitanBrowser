package io.github.loicdelaunay.titanfox.ui

import android.app.KeyguardManager
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.text.input.PasswordVisualTransformation
import androidx.compose.ui.text.input.VisualTransformation
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.window.DialogProperties
import androidx.compose.ui.window.SecureFlagPolicy
import io.github.loicdelaunay.titanfox.AppModel
import io.github.loicdelaunay.titanfox.AppSettings
import io.github.loicdelaunay.titanfox.R
import io.github.loicdelaunay.titanfox.passwords.PasswordRole
import io.github.loicdelaunay.titanfox.passwords.SecretClipboard
import io.github.loicdelaunay.titanfox.passwords.passwordRole
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import uniffi.titanfox_core_ffi.CoreException
import uniffi.titanfox_core_ffi.HttpLoginRecord
import uniffi.titanfox_core_ffi.PasswordList
import uniffi.titanfox_core_ffi.PasswordRecord
import uniffi.titanfox_core_ffi.PasswordSecret
import uniffi.titanfox_core_ffi.generatePassword

/** Après un déverrouillage, rien n'est redemandé pendant ce temps. */
private const val UNLOCK_LIFE = 60_000L

/** Identifiant ouvert : lecture, puis modification. `login` null : ajout. */
private data class Opened(val login: PasswordRecord?, val secret: PasswordSecret?)

/** Réglages › Mots de passe : réglages, recherche, et chaque identifiant. */
@Composable
internal fun PasswordsSection(model: AppModel, s: AppSettings, update: ((AppSettings) -> AppSettings) -> Unit) {
    val passwords = model.browser.passwords
    val other = remember(s.passwords) { passwords?.otherManager() }
    val context = LocalContext.current
    val secured = remember { context.getSystemService(KeyguardManager::class.java)?.isDeviceSecure == true }
    PasswordOptions(s, other, secured, update)
    if (passwords == null) return
    SecureScreen()

    val scope = rememberCoroutineScope()
    var query by remember { mutableStateOf("") }
    var list by remember { mutableStateOf<Result<PasswordList>?>(null) }
    LaunchedEffect(query, passwords.revision) { list = withContext(Dispatchers.IO) { runCatching { passwords.core.list(query) } } }
    var servers by remember { mutableStateOf<List<HttpLoginRecord>>(emptyList()) }
    LaunchedEffect(passwords.revision) { servers = withContext(Dispatchers.IO) { runCatching { passwords.core.httpLogins() } }.getOrDefault(emptyList()) }
    var opened by remember { mutableStateOf<Opened?>(null) }
    var unlockedAt by remember { mutableLongStateOf(-UNLOCK_LIFE) }

    /** Fait `then` une fois l'appareil déverrouillé. */
    fun unlocked(reason: String, then: () -> Unit) {
        if (System.currentTimeMillis() - unlockedAt < UNLOCK_LIFE) return then()
        model.browser.host?.unlock(reason) { ok ->
            if (!ok) return@unlock
            unlockedAt = System.currentTimeMillis()
            then()
        }
    }

    /** Change le coffre hors du fil de l'interface ; une erreur s'affiche et laisse tout en place. */
    fun change(done: String?, then: () -> Unit = {}, work: () -> Unit) {
        scope.launch {
            val error = withContext(Dispatchers.IO) { runCatching(work).exceptionOrNull() }
            if (error == null) {
                passwords.changed()
                then()
                done?.let { model.browser.messages.tryEmit(it) }
            } else {
                model.browser.messages.tryEmit((error as? CoreException.Failed)?.detail ?: "Le coffre n'a pas pu être modifié.")
            }
        }
    }

    fun open(login: PasswordRecord) = unlocked("Pour voir le mot de passe de ${login.host}") {
        scope.launch {
            val secret = withContext(Dispatchers.IO) { runCatching { passwords.core.reveal(login.id) }.getOrNull() }
            if (secret != null) opened = Opened(login, secret)
        }
    }

    val current = list?.getOrNull()
    if (list?.isFailure == true) {
        Group("Coffre illisible") {
            Text(
                "Android ne donne plus la clé de ce coffre. Vous pouvez le mettre de côté (rien n'est effacé) et repartir d'un coffre vide ; " +
                    "la synchronisation y remettra vos mots de passe si elle est activée.",
                Modifier.padding(16.dp), style = MaterialTheme.typography.bodyMedium,
            )
            ActionRow("Mettre ce coffre de côté", null, R.drawable.ic_folder) { change("Coffre mis de côté.") { passwords.core.setAside() } }
        }
    }
    if (current != null) {
        Group("Mots de passe enregistrés") {
            ActionRow("Ajouter un mot de passe", null, R.drawable.ic_add) { opened = Opened(null, null) }
            if (query.isNotEmpty() || current.logins.isNotEmpty()) {
                OutlinedTextField(
                    query, { query = it }, Modifier.fillMaxWidth().padding(horizontal = 16.dp, vertical = 8.dp),
                    placeholder = { Text("Site ou identifiant") }, leadingIcon = { TfIcon(R.drawable.ic_search, null) }, singleLine = true,
                )
            }
            if (current.damaged > 0u) {
                Text(
                    "${current.damaged} enregistrement(s) altéré(s), illisible(s) : ils sont ignorés et la synchronisation des mots de passe attend.",
                    Modifier.padding(horizontal = 16.dp, vertical = 8.dp), style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.error,
                )
            }
            if (current.logins.isEmpty()) {
                Text(
                    if (query.isEmpty()) "Rien pour l'instant : TitanFox proposera d'enregistrer après une connexion." else "Aucun résultat.",
                    Modifier.padding(horizontal = 16.dp, vertical = 12.dp), style = MaterialTheme.typography.bodyMedium, color = MaterialTheme.colorScheme.onSurfaceVariant,
                )
            }
            current.logins.forEach { login ->
                LoginRow(login, onCopy = {
                    unlocked("Pour copier le mot de passe de ${login.host}") {
                        scope.launch {
                            withContext(Dispatchers.IO) { runCatching { passwords.core.reveal(login.id) }.getOrNull() }?.let {
                                SecretClipboard.copy(context, it.password)
                                model.browser.messages.tryEmit("Mot de passe copié pour 30 secondes.")
                            }
                        }
                    }
                }) { open(login) }
            }
        }
        if (servers.isNotEmpty()) {
            Group("Sites protégés par mot de passe") {
                servers.forEach { login ->
                    val detail = listOf(login.username, login.realm.trim()).filter { it.isNotEmpty() }.joinToString(" · ")
                    ActionRow(login.server.removePrefix("https://"), "$detail. Toucher pour oublier", R.drawable.ic_lock) {
                        change("Identifiants oubliés.") { passwords.core.removeHttpLogin(login.id) }
                    }
                }
            }
        }
        if (current.never.isNotEmpty()) {
            Group("Jamais enregistrés") {
                current.never.forEach { origin ->
                    ActionRow(origin.removePrefix("https://"), "Toucher pour que TitanFox le propose de nouveau", R.drawable.ic_visibility_off) {
                        change("TitanFox pourra de nouveau proposer d'enregistrer.") { passwords.core.allowSite(origin) }
                    }
                }
            }
        }
    }

    opened?.let { shown ->
        PasswordDialog(
            shown.login, shown.secret,
            onCopy = {
                SecretClipboard.copy(context, it)
                model.browser.messages.tryEmit("Mot de passe copié pour 30 secondes.")
            },
            onClose = { opened = null },
            onDelete = { login -> change("Mot de passe supprimé.", { opened = null }) { passwords.core.remove(login.id) } },
            onSave = { site, username, password, note ->
                val login = shown.login
                change("Mot de passe enregistré.", { opened = null }) {
                    if (login == null) passwords.core.add(site, username, password, note) else passwords.core.update(login.id, username, password, note)
                }
            },
        )
    }
}

/** Réglages du gestionnaire ; `other` : gestionnaire choisi dans Android, null s'il n'y en a pas. */
@Composable
internal fun PasswordOptions(s: AppSettings, other: String?, secured: Boolean, update: ((AppSettings) -> AppSettings) -> Unit) {
    val prefs = s.passwords
    val name = other?.ifEmpty { "celui choisi dans Android" }
    Group(null) {
        SwitchRow(
            "Gestionnaire de mots de passe",
            when {
                passwordRole(prefs, other != null) == PasswordRole.ACTIVE || !prefs.enabled ->
                    "Enregistre vos identifiants avec votre accord et les propose sur leur site, au toucher. " +
                        "Chiffrés sur ce téléphone, avec une clé gardée par Android."
                else -> "En retrait : $name s'en charge. TitanFox ne propose rien dans les pages."
            },
            prefs.enabled,
        ) { v -> update { it.copy(passwords = it.passwords.copy(enabled = v)) } }
        if (prefs.enabled) {
            if (name != null) {
                SwitchRow(
                    "Utiliser TitanFox plutôt que $name",
                    "Un seul des deux remplit les pages. Vos autres applications ne changent pas.",
                    prefs.beside == true,
                ) { v -> update { it.copy(passwords = it.passwords.copy(beside = v)) } }
            }
            SwitchRow("Proposer d'enregistrer", "Après une connexion réussie. Jamais en navigation privée.", prefs.offerSave) { v ->
                update { it.copy(passwords = it.passwords.copy(offerSave = v)) }
            }
            SwitchRow("Proposer des mots de passe forts", "Dans les inscriptions et les changements de mot de passe", prefs.suggest) { v ->
                update { it.copy(passwords = it.passwords.copy(suggest = v)) }
            }
        }
        if (!secured) {
            Text(
                "Ce téléphone n'a pas de verrouillage d'écran : rien n'est demandé avant de montrer un mot de passe.",
                Modifier.padding(horizontal = 16.dp, vertical = 8.dp), style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.error,
            )
        }
    }
}

@Composable
private fun LoginRow(login: PasswordRecord, onCopy: () -> Unit, onOpen: () -> Unit) {
    Row(Modifier.fillMaxWidth().clickable(onClick = onOpen).padding(start = 16.dp, end = 4.dp, top = 6.dp, bottom = 6.dp), verticalAlignment = Alignment.CenterVertically) {
        Column(Modifier.weight(1f)) {
            Text(shownSite(login), maxLines = 1, overflow = TextOverflow.Ellipsis, style = MaterialTheme.typography.bodyLarge)
            Text(login.username.ifEmpty { "Sans identifiant" }, maxLines = 1, overflow = TextOverflow.Ellipsis, style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant)
            val issues = listOfNotNull("Faible".takeIf { login.weak }, "Réutilisé sur ${login.reused} autre(s) site(s)".takeIf { login.reused > 0u })
            if (issues.isNotEmpty()) Text(issues.joinToString(" · "), style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.error)
        }
        TfIconButton(R.drawable.ic_content_copy, "Copier le mot de passe de ${login.host}", onCopy)
    }
}

/** L'hôte, avec « http:// » quand la connexion n'est pas chiffrée. */
private fun shownSite(login: PasswordRecord) = if (login.origin.startsWith("http://")) login.origin else login.host

/** Un identifiant : le lire, le modifier, le supprimer ; ou en ajouter un (`login` null). */
@Composable
internal fun PasswordDialog(
    login: PasswordRecord?,
    secret: PasswordSecret?,
    onCopy: (String) -> Unit,
    onClose: () -> Unit,
    onDelete: (PasswordRecord) -> Unit,
    onSave: (site: String, username: String, password: String, note: String) -> Unit,
) {
    var site by remember { mutableStateOf("") }
    var username by remember { mutableStateOf(login?.username.orEmpty()) }
    var password by remember { mutableStateOf(secret?.password.orEmpty()) }
    var note by remember { mutableStateOf(secret?.note.orEmpty()) }
    var visible by remember { mutableStateOf(false) }
    var deleting by remember { mutableStateOf(false) }
    val changed = login == null || username != login.username || password != secret?.password || note != secret.note
    AlertDialog(
        onDismissRequest = onClose,
        // Une boîte de dialogue a sa propre fenêtre : protégée elle aussi des captures d'écran.
        properties = DialogProperties(securePolicy = SecureFlagPolicy.SecureOn),
        title = { Text(login?.let(::shownSite) ?: "Ajouter un mot de passe") },
        text = {
            Column(Modifier.verticalScroll(rememberScrollState()), verticalArrangement = Arrangement.spacedBy(8.dp)) {
                if (login == null) {
                    OutlinedTextField(
                        site, { site = it }, Modifier.fillMaxWidth(), label = { Text("Site") }, placeholder = { Text("exemple.fr") }, singleLine = true,
                        keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Uri, autoCorrectEnabled = false),
                    )
                }
                OutlinedTextField(
                    username, { username = it }, Modifier.fillMaxWidth(), label = { Text("Identifiant") }, singleLine = true,
                    keyboardOptions = KeyboardOptions(autoCorrectEnabled = false),
                )
                OutlinedTextField(
                    password, { password = it }, Modifier.fillMaxWidth(), label = { Text("Mot de passe") }, singleLine = true,
                    textStyle = LocalTextStyle.current.copy(fontFamily = FontFamily.Monospace),
                    visualTransformation = if (visible) VisualTransformation.None else PasswordVisualTransformation(),
                    keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Password, autoCorrectEnabled = false),
                    trailingIcon = {
                        TfIconButton(if (visible) R.drawable.ic_visibility_off else R.drawable.ic_visibility, if (visible) "Masquer" else "Afficher", { visible = !visible })
                    },
                )
                Row(horizontalArrangement = Arrangement.spacedBy(4.dp)) {
                    TextButton(onClick = {
                        password = generatePassword()
                        visible = true
                    }) { Text("Générer") }
                    if (password.isNotEmpty()) TextButton(onClick = { onCopy(password) }) { Text("Copier") }
                }
                OutlinedTextField(note, { note = it }, Modifier.fillMaxWidth(), label = { Text("Note") }, maxLines = 4)
                if (login != null) {
                    // En deux temps : la suppression gagne aussi les autres appareils.
                    TextButton(onClick = { if (deleting) onDelete(login) else deleting = true }) {
                        Text(if (deleting) "Supprimer définitivement" else "Supprimer…", color = MaterialTheme.colorScheme.error)
                    }
                }
            }
        },
        confirmButton = {
            TextButton(enabled = changed && password.isNotEmpty() && (login != null || site.isNotBlank()), onClick = { onSave(site, username, password, note) }) {
                Text("Enregistrer")
            }
        },
        dismissButton = { TextButton(onClick = onClose) { Text("Fermer") } },
    )
}
