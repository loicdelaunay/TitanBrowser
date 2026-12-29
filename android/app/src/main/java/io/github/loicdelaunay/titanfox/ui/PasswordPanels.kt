package io.github.loicdelaunay.titanfox.ui

import android.app.Activity
import android.content.Context
import android.content.ContextWrapper
import android.view.WindowManager
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import io.github.loicdelaunay.titanfox.AppModel
import io.github.loicdelaunay.titanfox.R
import io.github.loicdelaunay.titanfox.browser.Tab
import uniffi.titanfox_core_ffi.PasswordOffer
import uniffi.titanfox_core_ffi.PasswordPopup

/** Écrans qui montrent un mot de passe en ce moment (plusieurs peuvent se recouvrir pendant une animation). */
private var secureScreens = 0

internal fun activityOf(context: Context): Activity? {
    var current: Context? = context
    while (current is ContextWrapper) {
        if (current is Activity) return current
        current = current.baseContext
    }
    return null
}

/** Tant qu'il est affiché : ni capture d'écran, ni aperçu dans les applications récentes. */
@Composable
internal fun SecureScreen() {
    val context = LocalContext.current
    DisposableEffect(context) {
        val window = activityOf(context)?.window
        if (secureScreens++ == 0) window?.addFlags(WindowManager.LayoutParams.FLAG_SECURE)
        onDispose { if (--secureScreens == 0) window?.clearFlags(WindowManager.LayoutParams.FLAG_SECURE) }
    }
}

/**
 * Mots de passe de l'onglet, en bas de la page (au-dessus du clavier) :
 * toujours au même endroit, que la page ne choisit pas. Liste des
 * identifiants d'un champ de connexion, ou proposition d'enregistrer.
 */
@Composable
internal fun PasswordPanels(model: AppModel, ui: UiState, tab: Tab, modifier: Modifier = Modifier) {
    val passwords = model.browser.passwords ?: return
    val popup = passwords.popup?.takeIf { it.tab === tab }
    val offer = passwords.offers[tab.id]
    when {
        popup != null -> PasswordList(
            popup.content, modifier,
            onFill = passwords::fill,
            onSuggestion = passwords::useSuggestion,
            onManage = {
                passwords.closePopup()
                ui.open(Screen.SETTINGS, "passwords")
            },
            onClose = passwords::closePopup,
        )
        offer != null -> SavePassword(
            offer, modifier,
            onSave = { passwords.accept(tab, it) },
            onLater = { passwords.refuse(tab, never = false) },
            onNever = { passwords.refuse(tab, never = true) },
        )
        passwords.askChoice == tab.id -> ChooseManager(passwords.otherManager().orEmpty(), modifier) { use ->
            passwords.choiceMade()
            model.settings.update { it.copy(passwords = it.passwords.copy(beside = use)) }
        }
    }
}

@Composable
private fun Panel(modifier: Modifier, content: @Composable ColumnScope.() -> Unit) {
    Surface(
        modifier.widthIn(max = 560.dp).fillMaxWidth().padding(8.dp),
        shape = RoundedCornerShape(24.dp),
        color = MaterialTheme.colorScheme.surfaceContainerHigh,
        shadowElevation = 6.dp,
    ) { Column(Modifier.padding(vertical = 8.dp), content = content) }
}

/** Identifiants à mettre dans le champ touché, ou mot de passe fort proposé. */
@Composable
internal fun PasswordList(
    popup: PasswordPopup,
    modifier: Modifier = Modifier,
    onFill: (String) -> Unit,
    onSuggestion: () -> Unit,
    onManage: () -> Unit,
    onClose: () -> Unit,
) {
    // Le mot de passe fort proposé se lit à l'écran.
    if (popup.suggestion != null) SecureScreen()
    Panel(modifier) {
        Row(Modifier.fillMaxWidth().padding(start = 16.dp, end = 4.dp), verticalAlignment = Alignment.CenterVertically) {
            TfIcon(R.drawable.ic_key, null, tint = MaterialTheme.colorScheme.primary, size = 18.dp)
            Spacer(Modifier.width(8.dp))
            Text(
                "TitanFox · ${popup.host}", Modifier.weight(1f), maxLines = 1, overflow = TextOverflow.Ellipsis,
                style = MaterialTheme.typography.labelMedium, color = MaterialTheme.colorScheme.onSurfaceVariant,
            )
            TfIconButton(R.drawable.ic_settings, "Gérer les mots de passe", onManage)
            TfIconButton(R.drawable.ic_close, "Fermer la liste des mots de passe", onClose)
        }
        if (popup.insecure) {
            Text(
                "Connexion non sécurisée : ce que vous envoyez peut être lu en chemin.", Modifier.padding(horizontal = 16.dp, vertical = 4.dp),
                style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.error,
            )
        }
        Column(Modifier.heightIn(max = 168.dp).verticalScroll(rememberScrollState())) {
            popup.entries.forEach { entry ->
                Entry(
                    if (entry.otherHost == null) R.drawable.ic_lock else R.drawable.ic_info,
                    entry.username.ifEmpty { "Sans identifiant" },
                    entry.otherHost?.let { "Autre adresse du site : $it" } ?: "••••••••",
                ) { onFill(entry.id) }
            }
            popup.suggestion?.let { Entry(R.drawable.ic_shield, "Utiliser ce mot de passe fort", it, FontFamily.Monospace, onSuggestion) }
        }
    }
}

@Composable
private fun Entry(icon: Int, title: String, detail: String, font: FontFamily? = null, onClick: () -> Unit) {
    Row(Modifier.fillMaxWidth().clickable(onClick = onClick).padding(horizontal = 16.dp, vertical = 8.dp), verticalAlignment = Alignment.CenterVertically) {
        TfIcon(icon, null, tint = MaterialTheme.colorScheme.onSurfaceVariant, size = 20.dp)
        Spacer(Modifier.width(16.dp))
        Column(Modifier.weight(1f)) {
            Text(title, maxLines = 1, overflow = TextOverflow.Ellipsis, style = MaterialTheme.typography.bodyLarge)
            Text(detail, maxLines = 1, overflow = TextOverflow.Ellipsis, fontFamily = font, style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant)
        }
    }
}

/** Après une connexion réussie : enregistrer, ou mettre à jour ? */
@Composable
internal fun SavePassword(
    offer: PasswordOffer,
    modifier: Modifier = Modifier,
    onSave: (String) -> Unit,
    onLater: () -> Unit,
    onNever: () -> Unit,
) {
    var username by remember(offer) { mutableStateOf(offer.username) }
    Panel(modifier) {
        Row(Modifier.fillMaxWidth().padding(start = 16.dp, end = 4.dp), verticalAlignment = Alignment.CenterVertically) {
            TfIcon(R.drawable.ic_key, null, tint = MaterialTheme.colorScheme.primary)
            Spacer(Modifier.width(12.dp))
            Column(Modifier.weight(1f).padding(vertical = 4.dp)) {
                Text(if (offer.update) "Mettre à jour le mot de passe ?" else "Enregistrer le mot de passe ?", style = MaterialTheme.typography.titleMedium)
                Text(offer.host, maxLines = 1, overflow = TextOverflow.Ellipsis, style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant)
            }
            TfIconButton(R.drawable.ic_close, "Pas maintenant", onLater)
        }
        OutlinedTextField(
            username, { username = it }, Modifier.fillMaxWidth().padding(horizontal = 16.dp, vertical = 4.dp),
            label = { Text("Identifiant (facultatif)") }, singleLine = true,
        )
        Row(Modifier.fillMaxWidth().padding(horizontal = 8.dp), horizontalArrangement = Arrangement.End) {
            TextButton(onClick = onNever) { Text("Jamais pour ce site") }
            Spacer(Modifier.width(8.dp))
            Button(onClick = { onSave(username) }) { Text(if (offer.update) "Mettre à jour" else "Enregistrer") }
        }
    }
}

/** Android remplit déjà les mots de passe : un seul des deux doit s'en charger. Demandé une fois. */
@Composable
internal fun ChooseManager(other: String, modifier: Modifier = Modifier, onChoice: (Boolean) -> Unit) {
    val name = other.ifEmpty { "le gestionnaire choisi dans Android" }
    Panel(modifier) {
        Column(Modifier.padding(horizontal = 16.dp, vertical = 4.dp)) {
            Text("Qui retient vos mots de passe ?", style = MaterialTheme.typography.titleMedium)
            Spacer(Modifier.height(4.dp))
            Text(
                "TitanFox peut les enregistrer et les remplir, et les partager avec vos ordinateurs. Pour l'instant, c'est $name qui s'en charge. " +
                    "Vous pourrez changer d'avis dans Réglages › Mots de passe.",
                style = MaterialTheme.typography.bodyMedium, color = MaterialTheme.colorScheme.onSurfaceVariant,
            )
        }
        Row(Modifier.fillMaxWidth().padding(horizontal = 8.dp), horizontalArrangement = Arrangement.End) {
            TextButton(onClick = { onChoice(false) }) { Text("Ne rien changer") }
            Spacer(Modifier.width(8.dp))
            Button(onClick = { onChoice(true) }) { Text("Utiliser TitanFox") }
        }
    }
}
