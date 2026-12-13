package io.github.loicdelaunay.titanfox.ui

import android.content.ClipData
import android.content.ClipboardManager
import android.content.Intent
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.*
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import io.github.loicdelaunay.titanfox.AppModel
import io.github.loicdelaunay.titanfox.R
import io.github.loicdelaunay.titanfox.browser.LinkMenu

/** Dialogues du navigateur : liens, autorisations, envoi à un appareil, session. */
@Composable
fun Dialogs(model: AppModel, ui: UiState) {
    GroupEditDialog(model, ui)
    val browser = model.browser
    browser.linkMenu?.let { LinkMenuSheet(model, it) { browser.linkMenu = null } }
    if (ui.siteSheet) browser.active?.let { SiteSheet(model, ui, it) } ?: run { ui.siteSheet = false }

    browser.permissionPrompt?.let { prompt ->
        AlertDialog(
            onDismissRequest = {
                browser.permissionPrompt = null
                prompt.onResult(false)
            },
            icon = { TfIcon(R.drawable.ic_shield_lock, null) },
            title = { Text(prompt.origin) },
            text = { Text("Ce site veut utiliser ${prompt.what}.") },
            confirmButton = {
                TextButton(onClick = {
                    browser.permissionPrompt = null
                    val host = browser.host
                    if (host == null) prompt.onResult(false) else host.requestAndroidPermissions(prompt.androidPermissions, prompt.onResult)
                }) { Text("Autoriser") }
            },
            dismissButton = {
                TextButton(onClick = {
                    browser.permissionPrompt = null
                    prompt.onResult(false)
                }) { Text("Refuser") }
            },
        )
    }

    ui.sendUrl?.let { url ->
        val sync by model.sync.state.collectAsState()
        AlertDialog(
            onDismissRequest = { ui.sendUrl = null },
            icon = { TfIcon(R.drawable.ic_smartphone, null) },
            title = { Text("Envoyer vers…") },
            text = {
                Column {
                    sync.devices.filter { !it.current }.forEach { device ->
                        Row(
                            Modifier.fillMaxWidth().clickable {
                                model.sync.sendToDevice(device.id, url)
                                ui.sendUrl = null
                            }.padding(vertical = 12.dp),
                            verticalAlignment = Alignment.CenterVertically,
                        ) {
                            TfIcon(if (device.platform == "android") R.drawable.ic_smartphone else R.drawable.ic_desktop_windows, null)
                            Spacer(Modifier.width(16.dp))
                            Column {
                                Text(device.name, style = MaterialTheme.typography.bodyLarge)
                                Text("Vu ${ago(device.lastSeen)}", style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant)
                            }
                        }
                    }
                }
            },
            confirmButton = { TextButton(onClick = { ui.sendUrl = null }) { Text("Annuler") } },
        )
    }

    if (ui.saveSessionDialog) {
        var name by remember { mutableStateOf("") }
        AlertDialog(
            onDismissRequest = { ui.saveSessionDialog = false },
            title = { Text("Enregistrer les onglets") },
            text = {
                Column {
                    Text("Retrouvez ces onglets sur tous vos appareils, dans « Onglets synchronisés ».", style = MaterialTheme.typography.bodyMedium)
                    Spacer(Modifier.height(12.dp))
                    OutlinedTextField(name, { name = it }, label = { Text("Nom de la session") }, singleLine = true)
                }
            },
            confirmButton = {
                TextButton(enabled = name.isNotBlank(), onClick = {
                    model.sync.saveSession(name.trim())
                    ui.saveSessionDialog = false
                    browser.messages.tryEmit("Session « ${name.trim()} » enregistrée.")
                }) { Text("Enregistrer") }
            },
            dismissButton = { TextButton(onClick = { ui.saveSessionDialog = false }) { Text("Annuler") } },
        )
    }
}

/** Appui long sur un lien ou une image (comme Chrome). */
@Composable
private fun LinkMenuSheet(model: AppModel, menu: LinkMenu, onDismiss: () -> Unit) {
    val browser = model.browser
    val context = LocalContext.current
    val opener = browser.active
    ModalBottomSheet(onDismissRequest = onDismiss) {
        Column(Modifier.padding(bottom = 24.dp)) {
            Text(
                menu.link ?: menu.image.orEmpty(),
                Modifier.padding(horizontal = 24.dp, vertical = 8.dp),
                style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant,
                maxLines = 2, overflow = TextOverflow.Ellipsis,
            )
            menu.link?.let { link ->
                SheetItem(R.drawable.ic_tab, "Ouvrir dans un nouvel onglet") {
                    browser.newTab(link, select = false, incognito = menu.incognito, openerId = opener?.id)
                    browser.messages.tryEmit("Onglet ouvert en arrière-plan.")
                    onDismiss()
                }
                if (browser.incognitoSupported && !menu.incognito) {
                    SheetItem(R.drawable.ic_domino_mask, "Ouvrir dans un onglet privé") {
                        browser.newTab(link, select = true, incognito = true)
                        onDismiss()
                    }
                }
                SheetItem(R.drawable.ic_content_copy, "Copier l'adresse du lien") {
                    context.getSystemService(ClipboardManager::class.java).setPrimaryClip(ClipData.newPlainText("Lien", link))
                    onDismiss()
                }
                SheetItem(R.drawable.ic_open_in_new, "Partager le lien") {
                    val send = Intent(Intent.ACTION_SEND).setType("text/plain").putExtra(Intent.EXTRA_TEXT, link)
                    context.startActivity(Intent.createChooser(send, "Partager").addFlags(Intent.FLAG_ACTIVITY_NEW_TASK))
                    onDismiss()
                }
            }
            menu.image?.let { image ->
                if (menu.link != null) HorizontalDivider(Modifier.padding(vertical = 4.dp))
                SheetItem(R.drawable.ic_image, "Ouvrir l'image dans un nouvel onglet") {
                    browser.newTab(image, select = false, incognito = menu.incognito, openerId = opener?.id)
                    onDismiss()
                }
                SheetItem(R.drawable.ic_download, "Télécharger l'image") {
                    browser.download(image)
                    onDismiss()
                }
                SheetItem(R.drawable.ic_content_copy, "Copier l'adresse de l'image") {
                    context.getSystemService(ClipboardManager::class.java).setPrimaryClip(ClipData.newPlainText("Image", image))
                    onDismiss()
                }
            }
        }
    }
}

@Composable
private fun SheetItem(icon: Int, label: String, onClick: () -> Unit) {
    Row(Modifier.fillMaxWidth().clickable(onClick = onClick).padding(horizontal = 24.dp, vertical = 14.dp), verticalAlignment = Alignment.CenterVertically) {
        TfIcon(icon, null, tint = MaterialTheme.colorScheme.onSurfaceVariant)
        Spacer(Modifier.width(20.dp))
        Text(label, style = MaterialTheme.typography.bodyLarge)
    }
}
