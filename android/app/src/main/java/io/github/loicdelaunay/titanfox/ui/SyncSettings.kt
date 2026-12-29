package io.github.loicdelaunay.titanfox.ui

import android.content.ClipData
import android.content.ClipboardManager
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.text.input.PasswordVisualTransformation
import androidx.compose.ui.unit.dp
import io.github.loicdelaunay.titanfox.AppModel
import io.github.loicdelaunay.titanfox.R
import io.github.loicdelaunay.titanfox.SyncPrefs
import io.github.loicdelaunay.titanfox.sync.SyncManager
import io.github.loicdelaunay.titanfox.sync.readable
import kotlinx.coroutines.launch

/** Façons de rejoindre un compte. */
private enum class Mode(val label: String) { LOGIN("Se connecter"), REGISTER("Créer un compte"), RECOVER("Clé de secours"), RESET("Code de l'administrateur") }

/** Rubrique Synchronisation : connexion ou compte, choix de ce qui est synchronisé, appareils. */
@Composable
fun SyncSection(model: AppModel) {
    val sync by model.sync.state.collectAsState()
    sync.message?.let { (error, text) ->
        Surface(
            Modifier.padding(16.dp).fillMaxWidth(),
            shape = MaterialTheme.shapes.large,
            color = if (error) MaterialTheme.colorScheme.errorContainer else MaterialTheme.colorScheme.secondaryContainer,
        ) {
            Row(Modifier.padding(start = 16.dp, end = 4.dp), verticalAlignment = Alignment.CenterVertically) {
                Text(text, Modifier.weight(1f).padding(vertical = 12.dp), style = MaterialTheme.typography.bodyMedium)
                TfIconButton(R.drawable.ic_close, "Fermer", { model.sync.dismissMessage() })
            }
        }
    }
    if (sync.signedIn) Account(model, sync) else SignIn(model)
    sync.recoveryKey?.let { RecoveryKeyDialog(it) { model.sync.dismissRecoveryKey() } }
}

@Composable
private fun SignIn(model: AppModel) {
    val settings by model.settings.settings.collectAsState()
    val scope = rememberCoroutineScope()
    var mode by remember { mutableStateOf(Mode.LOGIN) }
    var server by remember { mutableStateOf(settings.sync.server) }
    var login by remember { mutableStateOf("") }
    var password by remember { mutableStateOf("") }
    var confirm by remember { mutableStateOf("") }
    var secret by remember { mutableStateOf("") }
    var deviceName by remember { mutableStateOf(model.sync.deviceName()) }
    var registration by remember { mutableStateOf<String?>(null) }
    var busy by remember { mutableStateOf(false) }
    var error by remember { mutableStateOf<String?>(null) }

    // Mode d'inscription du serveur (ouverte, sur invitation, fermée).
    LaunchedEffect(server) {
        registration = null
        if (server.length > 4) {
            kotlinx.coroutines.delay(600)
            registration = model.sync.serverInfo(server.trim()).getOrNull()?.registration
        }
    }

    Group(null) {
        Column(Modifier.padding(16.dp)) {
            Row(verticalAlignment = Alignment.CenterVertically) {
                TfIcon(R.drawable.ic_cloud, null, tint = MaterialTheme.colorScheme.primary, size = 32.dp)
                Spacer(Modifier.width(16.dp))
                Text(
                    "Onglets, historique, favoris et réglages synchronisés avec votre serveur TitanFox, chiffrés de bout en bout : le serveur ne peut pas les lire.",
                    style = MaterialTheme.typography.bodyMedium,
                )
            }
        }
    }
    Group(null) {
        Column(Modifier.padding(16.dp), verticalArrangement = Arrangement.spacedBy(12.dp)) {
            FlowRow(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                Mode.entries.forEach { m ->
                    FilterChip(
                        selected = mode == m,
                        onClick = { mode = m; error = null },
                        label = { Text(m.label) },
                        leadingIcon = if (mode == m) ({ TfIcon(R.drawable.ic_check, null, size = 18.dp) }) else null,
                    )
                }
            }
            OutlinedTextField(
                server, { server = it }, Modifier.fillMaxWidth(), label = { Text("Adresse du serveur") },
                placeholder = { Text("sync.exemple.fr ou 192.168.1.10:8787") }, singleLine = true,
                keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Uri),
                supportingText = registration?.let { r ->
                    { Text(when (r) { "open" -> "Inscription ouverte"; "invite" -> "Inscription sur invitation"; else -> "Inscription fermée" }) }
                },
            )
            OutlinedTextField(login, { login = it }, Modifier.fillMaxWidth(), label = { Text("Identifiant") }, singleLine = true,
                keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Email))
            if (mode == Mode.RECOVER || mode == Mode.RESET) {
                OutlinedTextField(
                    secret, { secret = it }, Modifier.fillMaxWidth(), singleLine = true,
                    label = { Text(if (mode == Mode.RECOVER) "Clé de secours" else "Code de l'administrateur") },
                    supportingText = {
                        Text(
                            if (mode == Mode.RECOVER) "La clé notée à la création du compte : vos données sont gardées."
                            else "Les données du serveur sont effacées, puis renvoyées par vos appareils encore connectés.",
                        )
                    },
                )
            }
            OutlinedTextField(
                password, { password = it }, Modifier.fillMaxWidth(), singleLine = true,
                label = { Text(if (mode == Mode.LOGIN) "Mot de passe" else "Nouveau mot de passe") },
                visualTransformation = PasswordVisualTransformation(),
                keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Password),
            )
            if (mode != Mode.LOGIN) {
                OutlinedTextField(confirm, { confirm = it }, Modifier.fillMaxWidth(), singleLine = true, label = { Text("Confirmer le mot de passe") },
                    visualTransformation = PasswordVisualTransformation(), keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Password),
                    isError = confirm.isNotEmpty() && confirm != password)
            }
            if (mode == Mode.REGISTER && registration != "open") {
                OutlinedTextField(secret, { secret = it }, Modifier.fillMaxWidth(), singleLine = true, label = { Text("Code d'invitation") },
                    supportingText = { Text("Affiché par le serveur à son premier démarrage, ou créé par l'administrateur.") })
            }
            OutlinedTextField(deviceName, { deviceName = it }, Modifier.fillMaxWidth(), singleLine = true, label = { Text("Nom de cet appareil") })
            error?.let { Text(it, color = MaterialTheme.colorScheme.error, style = MaterialTheme.typography.bodyMedium) }
            Button(
                enabled = !busy && server.isNotBlank() && login.isNotBlank() && password.isNotEmpty() && (mode == Mode.LOGIN || password == confirm),
                onClick = {
                    busy = true
                    error = null
                    model.settings.update { it.copy(sync = it.sync.copy(deviceName = deviceName.trim())) }
                    scope.launch {
                        val s = server.trim()
                        val result = when (mode) {
                            Mode.LOGIN -> model.sync.login(s, login.trim(), password)
                            Mode.REGISTER -> model.sync.register(s, login.trim(), password, secret.trim())
                            Mode.RECOVER -> model.sync.recover(s, login.trim(), secret.trim(), password)
                            Mode.RESET -> model.sync.reset(s, login.trim(), secret.trim(), password)
                        }
                        busy = false
                        result.onFailure { error = it.readable() }.onSuccess { password = ""; confirm = "" }
                    }
                },
                modifier = Modifier.fillMaxWidth(),
            ) {
                if (busy) CircularProgressIndicator(Modifier.size(18.dp), strokeWidth = 2.dp, color = MaterialTheme.colorScheme.onPrimary)
                else Text(mode.label)
            }
        }
    }
}

@Composable
private fun Account(model: AppModel, sync: SyncManager.State) {
    val settings by model.settings.settings.collectAsState()
    val prefs = settings.sync
    val scope = rememberCoroutineScope()
    fun set(change: (SyncPrefs) -> SyncPrefs) = model.settings.update { it.copy(sync = change(it.sync)) }
    LaunchedEffect(Unit) { model.sync.refreshAccount() }
    var dialog by remember { mutableStateOf<String?>(null) }

    Group(null) {
        Column(Modifier.padding(16.dp)) {
            Row(verticalAlignment = Alignment.CenterVertically) {
                TfIcon(R.drawable.ic_check_circle, null, tint = MaterialTheme.colorScheme.primary, size = 32.dp)
                Spacer(Modifier.width(16.dp))
                Column(Modifier.weight(1f)) {
                    Text(sync.login, style = MaterialTheme.typography.titleMedium, fontWeight = FontWeight.SemiBold)
                    Text(sync.server, style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant)
                    Text(
                        when (val st = sync.status) {
                            SyncManager.Status.Off -> "En attente"
                            SyncManager.Status.Running -> "Synchronisation…"
                            is SyncManager.Status.Synced -> "Synchronisé ${ago(st.at)}"
                            is SyncManager.Status.Failed -> st.message
                        },
                        style = MaterialTheme.typography.bodySmall,
                        color = if (sync.status is SyncManager.Status.Failed) MaterialTheme.colorScheme.error else MaterialTheme.colorScheme.primary,
                    )
                }
            }
            sync.info?.let { info ->
                Spacer(Modifier.height(8.dp))
                Text(
                    "${info.name.ifBlank { "Serveur" }} · version ${info.version}",
                    style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant,
                )
            }
            sync.usage?.let { usage ->
                Spacer(Modifier.height(12.dp))
                val ratio = if (usage.quotaBytes > 0u) (usage.bytes.toDouble() / usage.quotaBytes.toDouble()).toFloat() else 0f
                LinearProgressIndicator(progress = { ratio.coerceIn(0f, 1f) }, modifier = Modifier.fillMaxWidth())
                Spacer(Modifier.height(4.dp))
                Text(
                    "${bytes(usage.bytes.toLong())} utilisés" + if (usage.quotaBytes > 0u) " sur ${bytes(usage.quotaBytes.toLong())}" else "",
                    style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant,
                )
            }
            Spacer(Modifier.height(12.dp))
            Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                FilledTonalButton(onClick = { model.sync.syncNow() }) { Text("Synchroniser") }
                OutlinedButton(onClick = { scope.launch { model.sync.logout() } }) { Text("Se déconnecter") }
            }
        }
    }

    Group("Que synchroniser") {
        SegmentRow(
            "Onglets",
            "Autres appareils : vos onglets visibles ailleurs. Miroir : les mêmes onglets partout.",
            listOf("off" to "Non", "devices" to "Appareils", "mirror" to "Miroir"),
            prefs.tabs,
        ) { v -> set { it.copy(tabs = v) } }
        SwitchRow("Historique", checked = prefs.history) { v -> set { it.copy(history = v) } }
        if (prefs.history) {
            ChoiceRow("Ancienneté de l'historique", listOf(30 to "30 jours", 90 to "90 jours", 365 to "Un an", 0 to "Tout"), prefs.historyDays) { v -> set { it.copy(historyDays = v) } }
        }
        SwitchRow("Favoris", checked = prefs.bookmarks) { v -> set { it.copy(bookmarks = v) } }
        SwitchRow("Réglages", "Thème, couleurs, moteur de recherche", prefs.settings) { v -> set { it.copy(settings = v) } }
        SwitchRow("Sites", "Zoom et autorisations par site", prefs.sites) { v -> set { it.copy(sites = v) } }
        SwitchRow("Instantanés des onglets", "Copie automatique, restaurable depuis n'importe quel appareil", prefs.snapshots) { v -> set { it.copy(snapshots = v) } }
        if (prefs.snapshots) {
            ChoiceRow("Fréquence des instantanés", listOf(15 to "Toutes les 15 min", 30 to "Toutes les 30 min", 60 to "Toutes les heures", 360 to "Toutes les 6 h", 1440 to "Une fois par jour"), prefs.snapshotMinutes) { v ->
                set { it.copy(snapshotMinutes = v) }
            }
            ChoiceRow("Instantanés gardés", listOf(5 to "5", 10 to "10", 20 to "20", 50 to "50"), prefs.snapshotKeep) { v -> set { it.copy(snapshotKeep = v) } }
        }
        SwitchRow("Sessions nommées", "Groupes d'onglets enregistrés sous un nom", prefs.sessions) { v -> set { it.copy(sessions = v) } }
        SwitchRow(
            "Mots de passe",
            "Ceux du gestionnaire de TitanFox, avec vos ordinateurs. Chiffrés de bout en bout comme le reste : ils dépendent alors aussi du mot de " +
                "passe de votre compte de synchronisation, choisissez-le long. Désactivé par défaut, à activer sur chaque appareil.",
            prefs.passwords,
        ) { v -> set { it.copy(passwords = v) } }
    }

    Group("Appareils") {
        sync.devices.forEach { device ->
            Row(Modifier.fillMaxWidth().padding(start = 16.dp, end = 4.dp, top = 8.dp, bottom = 8.dp), verticalAlignment = Alignment.CenterVertically) {
                TfIcon(if (device.platform == "android") R.drawable.ic_smartphone else R.drawable.ic_desktop_windows, null, tint = MaterialTheme.colorScheme.onSurfaceVariant)
                Spacer(Modifier.width(16.dp))
                Column(Modifier.weight(1f)) {
                    Text(device.name + if (device.current) " (cet appareil)" else "", style = MaterialTheme.typography.bodyLarge)
                    Text("Vu ${ago(device.lastSeen)}", style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant)
                }
                if (!device.current) {
                    TfIconButton(R.drawable.ic_power_settings_new, "Déconnecter cet appareil", { scope.launch { model.sync.removeDevice(device.id) } })
                }
            }
        }
        if (sync.devices.isEmpty()) Text("…", Modifier.padding(16.dp))
    }

    Group("Sécurité") {
        ActionRow("Changer le mot de passe", icon = R.drawable.ic_lock) { dialog = "password" }
        ActionRow("Nouvelle clé de secours", "L'ancienne ne marchera plus", R.drawable.ic_shield_lock) { dialog = "recovery" }
        ActionRow("Supprimer le compte", "Efface toutes vos données du serveur", R.drawable.ic_delete, MaterialTheme.colorScheme.error) { dialog = "delete" }
    }

    dialog?.let { kind -> AccountDialog(model, kind) { dialog = null } }
}

@Composable
private fun AccountDialog(model: AppModel, kind: String, onDismiss: () -> Unit) {
    var current by remember { mutableStateOf("") }
    var next by remember { mutableStateOf("") }
    var error by remember { mutableStateOf<String?>(null) }
    var busy by remember { mutableStateOf(false) }
    val scope = rememberCoroutineScope()
    AlertDialog(
        onDismissRequest = onDismiss,
        title = {
            Text(when (kind) { "password" -> "Changer le mot de passe"; "recovery" -> "Nouvelle clé de secours"; else -> "Supprimer le compte ?" })
        },
        text = {
            Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
                if (kind == "delete") Text("Toutes vos données synchronisées seront effacées du serveur. Les données de vos appareils restent.")
                OutlinedTextField(current, { current = it }, label = { Text("Mot de passe actuel") }, singleLine = true, visualTransformation = PasswordVisualTransformation())
                if (kind == "password") {
                    OutlinedTextField(next, { next = it }, label = { Text("Nouveau mot de passe") }, singleLine = true, visualTransformation = PasswordVisualTransformation())
                }
                error?.let { Text(it, color = MaterialTheme.colorScheme.error) }
            }
        },
        confirmButton = {
            TextButton(enabled = !busy && current.isNotEmpty() && (kind != "password" || next.isNotEmpty()), onClick = {
                busy = true
                scope.launch {
                    val result = when (kind) {
                        "password" -> model.sync.changePassword(current, next)
                        "recovery" -> model.sync.newRecoveryKey(current)
                        else -> model.sync.deleteAccount(current)
                    }
                    busy = false
                    result.onSuccess {
                        if (kind == "password") model.browser.messages.tryEmit("Mot de passe changé.")
                        onDismiss()
                    }.onFailure { error = it.readable() }
                }
            }) { Text(if (kind == "delete") "Supprimer" else "Valider", color = if (kind == "delete") MaterialTheme.colorScheme.error else MaterialTheme.colorScheme.primary) }
        },
        dismissButton = { TextButton(onClick = onDismiss) { Text("Annuler") } },
    )
}

/** Clé de secours, montrée une seule fois. */
@Composable
private fun RecoveryKeyDialog(key: String, onDismiss: () -> Unit) {
    val context = LocalContext.current
    AlertDialog(
        onDismissRequest = {},
        icon = { TfIcon(R.drawable.ic_shield_lock, null) },
        title = { Text("Votre clé de secours") },
        text = {
            Column {
                Text("Notez-la en lieu sûr : elle seule permet de retrouver vos données si vous oubliez votre mot de passe. Elle ne sera plus affichée.")
                Spacer(Modifier.height(16.dp))
                Surface(shape = MaterialTheme.shapes.medium, color = MaterialTheme.colorScheme.surfaceContainerHighest) {
                    Text(key, Modifier.padding(16.dp), fontFamily = FontFamily.Monospace, style = MaterialTheme.typography.titleMedium)
                }
            }
        },
        confirmButton = { TextButton(onClick = onDismiss) { Text("Je l'ai notée") } },
        dismissButton = {
            TextButton(onClick = {
                context.getSystemService(ClipboardManager::class.java).setPrimaryClip(ClipData.newPlainText("Clé de secours", key))
            }) { Text("Copier") }
        },
    )
}
