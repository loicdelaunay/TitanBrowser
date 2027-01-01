package io.github.loicdelaunay.titanfox.ui

import android.content.ClipData
import android.content.ClipboardManager
import android.content.Intent
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.selection.toggleable
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material3.*
import androidx.compose.material3.Checkbox
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.text.input.PasswordVisualTransformation
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import io.github.loicdelaunay.titanfox.AppModel
import io.github.loicdelaunay.titanfox.R
import io.github.loicdelaunay.titanfox.browser.LinkMenu
import io.github.loicdelaunay.titanfox.browser.LoginPrompt

/** Dialogues du navigateur : liens, autorisations, envoi à un appareil, session. */
@Composable
fun Dialogs(model: AppModel, ui: UiState) {
    model.browser.downloadPrompt?.let { DownloadPromptDialog(model, it) }
    if (ui.readerSheet) model.browser.active?.takeIf { it.readerMode }?.let { ReaderSheet(model, ui, it) } ?: run { ui.readerSheet = false }
    GroupEditDialog(model, ui)
    val browser = model.browser
    browser.linkMenu?.let { LinkMenuSheet(model, it) { browser.linkMenu = null } }
    if (ui.siteSheet) browser.active?.let { SiteSheet(model, ui, it) } ?: run { ui.siteSheet = false }

    browser.permissionPrompt?.let { prompt ->
        var remember by remember(prompt) { mutableStateOf(true) }
        AlertDialog(
            onDismissRequest = {
                browser.permissionPrompt = null
                prompt.onResult(false, false)
            },
            icon = { TfIcon(R.drawable.ic_shield_lock, null) },
            title = { Text(prompt.origin) },
            text = {
                Column {
                    Text("Ce site veut utiliser ${prompt.what}.")
                    prompt.note?.let { Text(it, Modifier.padding(top = 8.dp), style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant) }
                    if (prompt.canRemember) {
                        Row(Modifier.fillMaxWidth().clickable { remember = !remember }.padding(top = 12.dp), verticalAlignment = Alignment.CenterVertically) {
                            Checkbox(checked = remember, onCheckedChange = { remember = it })
                            Text("Mémoriser pour ce site", style = MaterialTheme.typography.bodyMedium)
                        }
                    }
                }
            },
            confirmButton = {
                TextButton(onClick = {
                    browser.permissionPrompt = null
                    val host = browser.host
                    // Refus d'Android (caméra, micro…) : rien n'est mémorisé pour le site.
                    if (host == null) prompt.onResult(false, false) else host.requestAndroidPermissions(prompt.androidPermissions) { ok -> prompt.onResult(ok, remember && ok) }
                }) { Text("Autoriser") }
            },
            dismissButton = {
                TextButton(onClick = {
                    browser.permissionPrompt = null
                    prompt.onResult(false, remember)
                }) { Text("Refuser") }
            },
        )
    }

    // Avec son onglet : elle passerait sinon pour la question d'une autre page.
    browser.loginPrompt?.takeIf { it.tab == browser.active?.id }?.let { LoginDialog(it, browser::answerLogin) { browser.askLogin(null) } }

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

/** Identifiant et mot de passe demandés par un site protégé (« htaccess »). */
@Composable
fun LoginDialog(prompt: LoginPrompt, onAnswer: (String, String, Boolean) -> Unit, onCancel: () -> Unit) {
    var user by remember(prompt) { mutableStateOf(prompt.saved?.username.orEmpty()) }
    // Refusé : le mot de passe est à retaper.
    var password by remember(prompt) { mutableStateOf(prompt.saved?.password?.takeIf { !prompt.refused }.orEmpty()) }
    var keep by remember(prompt) { mutableStateOf(prompt.saved != null) }
    val focus = remember { FocusRequester() }
    LaunchedEffect(prompt) { focus.requestFocus() }
    AlertDialog(
        onDismissRequest = onCancel,
        title = { Text("Connexion à ${prompt.server}") },
        text = {
            Column(verticalArrangement = Arrangement.spacedBy(12.dp)) {
                if (prompt.refused) Text("Identifiant ou mot de passe refusé.", color = MaterialTheme.colorScheme.error)
                if (prompt.realm.isNotEmpty()) Text("Le site indique : « ${prompt.realm} »")
                if (!prompt.secure) Text("Connexion non chiffrée : le mot de passe peut être lu sur le réseau.")
                OutlinedTextField(
                    user, { user = it }, Modifier.fillMaxWidth().focusRequester(focus), label = { Text("Identifiant") }, singleLine = true,
                    keyboardOptions = KeyboardOptions(autoCorrectEnabled = false, imeAction = ImeAction.Next),
                )
                OutlinedTextField(
                    password, { password = it }, Modifier.fillMaxWidth(), label = { Text("Mot de passe") }, singleLine = true,
                    visualTransformation = PasswordVisualTransformation(),
                    keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Password, imeAction = ImeAction.Go),
                    keyboardActions = KeyboardActions(onGo = { onAnswer(user, password, keep) }),
                )
                if (prompt.canRemember) {
                    Row(Modifier.fillMaxWidth().toggleable(keep, role = Role.Checkbox) { keep = it }, verticalAlignment = Alignment.CenterVertically) {
                        Checkbox(keep, onCheckedChange = null, Modifier.padding(vertical = 12.dp).padding(end = 12.dp))
                        Text("Se souvenir de ces identifiants")
                    }
                }
            }
        },
        confirmButton = { TextButton(onClick = { onAnswer(user, password, keep) }) { Text("Se connecter") } },
        dismissButton = { TextButton(onClick = onCancel) { Text("Annuler") } },
    )
}

/** Action du menu d'appui long ; `section` : premier élément d'un nouveau groupe (trait avant). */
private class LinkAction(val icon: Int, val label: String, val section: Boolean = false, val run: () -> Unit)

/** Actions sur un lien ou une image (comme Chrome). */
@Composable
private fun linkActions(model: AppModel, menu: LinkMenu, onDismiss: () -> Unit): List<LinkAction> {
    val browser = model.browser
    val context = LocalContext.current
    val opener = browser.active
    fun copy(label: String, text: String) = context.getSystemService(ClipboardManager::class.java).setPrimaryClip(ClipData.newPlainText(label, text))
    val actions = mutableListOf<LinkAction>()
    menu.link?.let { link ->
        actions += LinkAction(R.drawable.ic_tab, "Ouvrir dans un nouvel onglet") {
            browser.newTab(link, select = false, incognito = menu.incognito, openerId = opener?.id)
            browser.messages.tryEmit("Onglet ouvert en arrière-plan.")
        }
        if (browser.incognitoSupported && !menu.incognito) {
            actions += LinkAction(R.drawable.ic_domino_mask, "Ouvrir dans un onglet privé") { browser.newTab(link, select = true, incognito = true) }
        }
        actions += LinkAction(R.drawable.ic_content_copy, "Copier l'adresse du lien") { copy("Lien", link) }
        actions += LinkAction(R.drawable.ic_download, "Télécharger le lien") { browser.download(link) }
        actions += LinkAction(R.drawable.ic_apps, "Ouvrir avec une application…") { openUrlWithApp(context, link) }
        actions += LinkAction(R.drawable.ic_open_in_new, "Partager le lien") {
            val send = Intent(Intent.ACTION_SEND).setType("text/plain").putExtra(Intent.EXTRA_TEXT, link)
            context.startActivity(Intent.createChooser(send, "Partager").addFlags(Intent.FLAG_ACTIVITY_NEW_TASK))
        }
    }
    menu.image?.let { image ->
        actions += LinkAction(R.drawable.ic_image, "Ouvrir l'image dans un nouvel onglet", section = menu.link != null) {
            browser.newTab(image, select = false, incognito = menu.incognito, openerId = opener?.id)
        }
        actions += LinkAction(R.drawable.ic_download, "Télécharger l'image") { browser.download(image) }
        actions += LinkAction(R.drawable.ic_content_copy, "Copier l'adresse de l'image") { copy("Image", image) }
    }
    return actions.map { action -> LinkAction(action.icon, action.label, action.section) { action.run(); onDismiss() } }
}

/** Appui long sur un lien ou une image : menu à l'endroit du doigt, ou par le bas (réglage). */
@Composable
private fun LinkMenuSheet(model: AppModel, menu: LinkMenu, onDismiss: () -> Unit) {
    val settings = activeTabSettings(model)
    val actions = linkActions(model, menu, onDismiss)
    val title = menu.link ?: menu.image.orEmpty()
    if (settings.linkMenuAtFinger && menu.x != null && menu.y != null) {
        // Ancre invisible à l'endroit du doigt : le menu s'y ouvre (et se décale s'il déborde).
        Box(Modifier.offset { androidx.compose.ui.unit.IntOffset(menu.x, menu.y) }.size(1.dp)) {
            TfDropdownMenu(expanded = true, onDismissRequest = onDismiss, modifier = Modifier.widthIn(max = 320.dp)) {
                Text(
                    title, Modifier.padding(horizontal = 16.dp, vertical = 8.dp),
                    style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant,
                    maxLines = 2, overflow = TextOverflow.Ellipsis,
                )
                actions.forEach { action ->
                    if (action.section) HorizontalDivider()
                    DropdownMenuItem(text = { Text(action.label) }, leadingIcon = { TfIcon(action.icon, null) }, onClick = action.run)
                }
            }
        }
        return
    }
    ModalBottomSheet(onDismissRequest = onDismiss) {
        Column(Modifier.padding(bottom = 24.dp)) {
            Text(
                title,
                Modifier.padding(horizontal = 24.dp, vertical = 8.dp),
                style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant,
                maxLines = 2, overflow = TextOverflow.Ellipsis,
            )
            actions.forEach { action ->
                if (action.section) HorizontalDivider(Modifier.padding(vertical = 4.dp))
                SheetItem(action.icon, action.label, action.run)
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

/** Réglages du mode lecture sur l'article ouvert ; le site peut s'ouvrir toujours en lecture. */
@Composable
private fun ReaderSheet(model: AppModel, ui: UiState, tab: io.github.loicdelaunay.titanfox.browser.Tab) {
    val settings by model.settings.settings.collectAsState()
    val host = remember(tab.url) { runCatching { android.net.Uri.parse(tab.url).host }.getOrNull().orEmpty() }
    ModalBottomSheet(onDismissRequest = { ui.readerSheet = false }) {
        Column(Modifier.padding(bottom = 24.dp)) {
            ReaderOptions(settings) { change -> model.settings.update(change) }
            if (host.isNotEmpty()) {
                SwitchRow("Toujours ouvrir $host en mode lecture", "Les articles de ce site s'ouvrent directement en lecture", host in settings.readerSites) { always ->
                    model.settings.update { s -> s.copy(readerSites = if (always) (s.readerSites + host).distinct() else s.readerSites - host) }
                }
            }
            TextButton(onClick = {
                ui.readerSheet = false
                model.browser.toggleReader(tab)
            }, modifier = Modifier.padding(horizontal = 8.dp)) { Text("Quitter le mode lecture") }
        }
    }
}

/** Thème, taille du texte et police du mode lecture (aussi dans les réglages). */
@Composable
fun ReaderOptions(s: io.github.loicdelaunay.titanfox.AppSettings, update: ((io.github.loicdelaunay.titanfox.AppSettings) -> io.github.loicdelaunay.titanfox.AppSettings) -> Unit) {
    SegmentRow(
        "Thème",
        options = listOf("auto" to "Auto", "light" to "Clair", "sepia" to "Sépia", "dark" to "Sombre"),
        selected = s.readerTheme,
    ) { v -> update { it.copy(readerTheme = v) } }
    Row(Modifier.fillMaxWidth().padding(horizontal = 16.dp, vertical = 8.dp), verticalAlignment = Alignment.CenterVertically) {
        Text("Taille du texte", Modifier.weight(1f), style = MaterialTheme.typography.bodyLarge)
        TextButton(onClick = { update { it.copy(readerFontSize = (it.readerFontSize - 1).coerceAtLeast(12)) } }) { Text("A−") }
        Text("${s.readerFontSize}", style = MaterialTheme.typography.titleMedium)
        TextButton(onClick = { update { it.copy(readerFontSize = (it.readerFontSize + 1).coerceAtMost(32)) } }) { Text("A+") }
    }
    SegmentRow("Police", options = listOf(true to "Avec empattements", false to "Sans empattements"), selected = s.readerSerif) { v ->
        update { it.copy(readerSerif = v) }
    }
}

/** « Toujours demander où enregistrer » : nom du fichier et dossier, avant de télécharger. */
@Composable
private fun DownloadPromptDialog(model: AppModel, prompt: io.github.loicdelaunay.titanfox.browser.DownloadPrompt) {
    val browser = model.browser
    val settings by model.settings.settings.collectAsState()
    var name by remember(prompt) { mutableStateOf(prompt.name) }
    var folder by remember(prompt) { mutableStateOf(settings.downloadFolder) }
    AlertDialog(
        onDismissRequest = { browser.downloadPrompt = null },
        icon = { TfIcon(R.drawable.ic_download, null) },
        title = { Text("Enregistrer sous") },
        text = {
            Column {
                OutlinedTextField(name, { name = it }, Modifier.fillMaxWidth(), singleLine = true, label = { Text("Nom du fichier") })
                Spacer(Modifier.height(12.dp))
                io.github.loicdelaunay.titanfox.download.DownloadCenter.FOLDERS.forEach { (key, label) ->
                    Row(Modifier.fillMaxWidth().clickable { folder = key }.padding(vertical = 2.dp), verticalAlignment = Alignment.CenterVertically) {
                        RadioButton(selected = folder == key, onClick = { folder = key })
                        Text(label, style = MaterialTheme.typography.bodyLarge)
                    }
                }
            }
        },
        confirmButton = {
            TextButton(enabled = name.isNotBlank(), onClick = {
                browser.downloadPrompt = null
                val dir = model.downloads?.folderFor(folder)?.path
                browser.downloader?.http(prompt.url, prompt.referrer, prompt.cookies, prompt.userAgent, name.trim(), dir)
            }) { Text("Télécharger") }
        },
        dismissButton = { TextButton(onClick = { browser.downloadPrompt = null }) { Text("Annuler") } },
    )
}
