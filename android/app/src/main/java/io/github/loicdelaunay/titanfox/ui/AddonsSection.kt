package io.github.loicdelaunay.titanfox.ui

import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Slider
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableFloatStateOf
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.unit.dp
import io.github.loicdelaunay.titanfox.AppModel
import io.github.loicdelaunay.titanfox.AppSettings
import io.github.loicdelaunay.titanfox.JSON
import io.github.loicdelaunay.titanfox.R
import java.io.File
import kotlin.math.roundToInt
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import kotlinx.serialization.Serializable
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.booleanOrNull
import kotlinx.serialization.json.contentOrNull
import kotlinx.serialization.json.doubleOrNull
import uniffi.titanfox_core_ffi.CoreException
import uniffi.titanfox_core_ffi.isUserScript

/** Liste des addons, telle que le cœur Rust l'écrit. */
@Serializable
internal data class AddonList(val addons: List<AddonInfo> = emptyList(), val errors: List<String> = emptyList())

@Serializable
internal data class AddonInfo(
    val id: String,
    val name: String,
    val version: String,
    val description: String = "",
    val author: String = "",
    val removable: Boolean = false,
    val enabled: Boolean = true,
    val supported: Boolean = true,
    val settings: List<AddonSetting> = emptyList(),
    /** Script utilisateur (`.user.js`), et les sites qu'il vise. */
    val script: Boolean = false,
    val sites: List<String> = emptyList(),
)

@Serializable
internal data class AddonSetting(
    val key: String,
    val type: String,
    val label: String,
    val description: String = "",
    val group: String = "",
    val value: JsonPrimitive,
    val unit: String = "",
    val min: Double = 0.0,
    val max: Double = 100.0,
    val step: Double = 1.0,
    val options: List<Option> = emptyList(),
) {
    @Serializable
    data class Option(val value: String, val label: String)
}

/** Addon du catalogue. */
@Serializable
internal data class CatalogueEntry(val id: String, val name: String, val version: String, val description: String = "")

@Serializable
internal data class CatalogueView(val available: List<CatalogueEntry> = emptyList(), val updates: List<CatalogueEntry> = emptyList())

/** Réglages › Addons : activer, régler, installer, retirer. */
@Composable
internal fun AddonsSection(model: AppModel, s: AppSettings, update: ((AppSettings) -> AppSettings) -> Unit) {
    val addons = model.content?.addons
    val context = LocalContext.current
    val scope = rememberCoroutineScope()
    var version by remember { mutableIntStateOf(0) }
    var opened by remember { mutableStateOf<String?>(null) }
    // `configure` d'abord : la liste contient les valeurs en vigueur.
    val list = remember(s.addons, version, model.browser.addonsInstalled) {
        runCatching {
            addons?.configure(s.addons.toString())
            JSON.decodeFromString<AddonList>(addons?.list().orEmpty())
        }.getOrDefault(AddonList())
    }

    fun refresh() {
        version++
        scope.launch {
            // Règles de blocage et mode sombre compris.
            withContext(Dispatchers.Default) { model.content?.apply(model.settings.current) }
            model.browser.updatePageScripts()
        }
    }

    val titanfox = model.updater.currentVersion
    var busy by remember { mutableStateOf(false) }
    // Changé à chaque lecture du catalogue ou installation.
    val catalogue = remember(version, busy) {
        runCatching { JSON.decodeFromString<CatalogueView?>(addons?.catalogue(titanfox) ?: "null") }.getOrNull()
    }

    /** Fait `work` hors du fil de l'interface, puis montre son message. */
    fun background(work: () -> String?) {
        if (busy || addons == null) return
        busy = true
        scope.launch {
            val message = withContext(Dispatchers.IO) {
                try {
                    work()
                } catch (error: CoreException.Failed) {
                    error.detail
                }
            }
            busy = false
            refresh()
            message?.let { model.browser.messages.tryEmit(it) }
        }
    }

    fun readCatalogue() = background {
        val changed = addons?.readCatalogue(s.addonsCatalogue, titanfox, s.addonsAutoUpdate).orEmpty()
        if (changed.isEmpty()) null else "Mis à jour : ${changed.joinToString()}."
    }

    fun install(entry: CatalogueEntry) = background { "« ${addons?.installFromCatalogue(entry.id)} » installé. Rechargez ses sites pour le voir." }

    val picker = rememberLauncherForActivityResult(ActivityResultContracts.GetContent()) { uri ->
        if (uri == null || addons == null) return@rememberLauncherForActivityResult
        scope.launch {
            val message = withContext(Dispatchers.IO) {
                val copy = File(context.cacheDir, "addon.zip")
                try {
                    context.contentResolver.openInputStream(uri)?.use { input -> copy.outputStream().use(input::copyTo) }
                    // Une archive commence par « PK » ; un script est un texte, montré avant d'être installé.
                    val text = copy.takeIf { it.length() < 4_000_000 && it.inputStream().use { file -> file.read() } != 'P'.code }?.readText()
                    if (text != null && isUserScript(text)) {
                        val draft = addons.prepareScript(text, "")
                        withContext(Dispatchers.Main) { model.browser.userScript = draft }
                        return@withContext null
                    }
                    "« ${addons.install(copy.path)} » installé. Rechargez ses sites pour le voir."
                } catch (error: CoreException.Failed) {
                    "Addon refusé : ${error.detail}"
                } catch (_: java.io.IOException) {
                    "Fichier illisible."
                } finally {
                    copy.delete()
                }
            }
            refresh()
            message?.let { model.browser.messages.tryEmit(it) }
        }
    }

    var asking by remember { mutableStateOf(false) }
    if (asking) ScriptAddressDialog({ asking = false }) { url ->
        asking = false
        val address = if ("://" in url) url else "https://$url"
        if (!model.browser.offerUserScript(null, address)) model.browser.messages.tryEmit("L'adresse d'un script finit par « .user.js ».")
    }

    Group(null) {
        Text(
            "Ils modifient les sites que vous visitez. Un addon peut lire et changer les pages qu'il vise : n'installez que ceux de confiance.",
            Modifier.padding(horizontal = 16.dp, vertical = 12.dp),
            style = MaterialTheme.typography.bodySmall,
            color = MaterialTheme.colorScheme.onSurfaceVariant,
        )
        ActionRow("Installer un addon", "Archive .zip, ou script utilisateur .user.js", R.drawable.ic_add) { picker.launch("*/*") }
        ActionRow(
            "Installer un script depuis son adresse",
            "Scripts utilisateur de Greasemonkey et Tampermonkey ; toucher un lien en .user.js les propose aussi. " +
                "Les extensions de Chrome ne peuvent pas tourner sur Android.",
            R.drawable.ic_link,
        ) { asking = true }
        SwitchRow(
            "Mettre à jour automatiquement",
            "Les addons livrés ou venus du catalogue. Un addon installé à la main n'est jamais remplacé.",
            s.addonsAutoUpdate,
        ) { v -> update { it.copy(addonsAutoUpdate = v) } }
        list.errors.forEach { Text(it, Modifier.padding(horizontal = 16.dp, vertical = 6.dp), color = MaterialTheme.colorScheme.error, style = MaterialTheme.typography.bodySmall) }
    }

    Group("Catalogue") {
        val status = when {
            busy -> "Lecture en cours…"
            catalogue == null -> "Addons publiés avec TitanFox, sur GitHub."
            catalogue.available.isEmpty() && catalogue.updates.isEmpty() -> "Rien de nouveau : vous avez déjà tous les addons du catalogue."
            else -> null
        }
        status?.let {
            Text(it, Modifier.padding(horizontal = 16.dp, vertical = 12.dp), style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant)
        }
        catalogue?.updates?.forEach { entry -> ActionRow("Mettre à jour ${entry.name}", "Version ${entry.version}", R.drawable.ic_update) { install(entry) } }
        catalogue?.available?.forEach { entry -> ActionRow("Installer ${entry.name} ${entry.version}", entry.description, R.drawable.ic_download) { install(entry) } }
        ActionRow("Rechercher des addons", null, R.drawable.ic_refresh) { readCatalogue() }
        var address by remember(s.addonsCatalogue) { mutableStateOf(s.addonsCatalogue) }
        OutlinedTextField(
            address,
            { typed ->
                address = typed.trim()
                update { it.copy(addonsCatalogue = address) }
            },
            Modifier.fillMaxWidth().padding(horizontal = 16.dp, vertical = 8.dp),
            label = { Text("Autre catalogue") },
            supportingText = { Text("Adresse d'un index.json ; vide : celui de TitanFox") },
            singleLine = true,
        )
    }

    list.addons.forEach { addon ->
        Group("${addon.name} ${addon.version}") {
            SwitchRow(
                "Activer",
                when {
                    !addon.supported -> "Pas prévu pour Android"
                    addon.script -> listOf("Script utilisateur", addon.sites.take(3).joinToString().replace("<all_urls>", "tous les sites"), addon.description).filter { it.isNotEmpty() }.joinToString(" · ")
                    else -> addon.description
                },
                addon.enabled && addon.supported,
                enabled = addon.supported,
            ) { v -> update { it.withAddon(addon.id, v) } }
            if (addon.settings.isNotEmpty()) {
                val open = opened == addon.id
                ActionRow(if (open) "Masquer les réglages" else "Réglages", null, if (open) R.drawable.ic_expand_less else R.drawable.ic_expand_more) {
                    opened = if (open) null else addon.id
                }
                if (open) {
                    var group = ""
                    addon.settings.forEach { setting ->
                        if (setting.group != group) {
                            group = setting.group
                            Text(group, Modifier.padding(start = 16.dp, top = 12.dp, bottom = 2.dp), style = MaterialTheme.typography.labelLarge, color = MaterialTheme.colorScheme.primary)
                        }
                        SettingRow(setting) { value -> update { it.withAddonSetting(addon.id, setting.key, value) } }
                    }
                }
            }
            if (addon.removable) {
                ActionRow("Retirer", null, R.drawable.ic_delete, MaterialTheme.colorScheme.error) {
                    val result = runCatching { addons?.remove(addon.id) }
                    update { it.copy(addons = kotlinx.serialization.json.JsonObject(it.addons - addon.id)) }
                    refresh()
                    model.browser.messages.tryEmit(if (result.isSuccess) "« ${addon.name} » retiré." else "« ${addon.name} » n'a pas pu être retiré.")
                }
            }
        }
    }
}

@Composable
private fun ScriptAddressDialog(onClose: () -> Unit, onOpen: (String) -> Unit) {
    var url by remember { mutableStateOf("") }
    AlertDialog(
        onDismissRequest = onClose,
        title = { Text("Adresse du script") },
        text = { OutlinedTextField(url, { url = it.trim() }, Modifier.fillMaxWidth(), placeholder = { Text("https://…/nom.user.js") }, singleLine = true) },
        confirmButton = { TextButton(enabled = url.isNotEmpty(), onClick = { onOpen(url) }) { Text("Continuer") } },
        dismissButton = { TextButton(onClick = onClose) { Text("Annuler") } },
    )
}

@Composable
private fun SettingRow(setting: AddonSetting, save: (JsonPrimitive) -> Unit) {
    val description = setting.description.ifEmpty { null }
    when (setting.type) {
        "toggle" -> SwitchRow(setting.label, description, setting.value.booleanOrNull == true) { save(JsonPrimitive(it)) }
        "choice" -> ChoiceRow(setting.label, setting.options.map { it.value to it.label }, setting.value.contentOrNull.orEmpty()) { save(JsonPrimitive(it)) }
        "number" -> {
            val saved = (setting.value.doubleOrNull ?: setting.min).toFloat()
            var value by remember(saved) { mutableFloatStateOf(saved) }
            // Ramené au pas : pas de 0,30000001.
            fun stepped(): Double = (((value - setting.min) / setting.step).roundToInt() * setting.step + setting.min).let { (it * 1000).roundToInt() / 1000.0 }
            Column(Modifier.padding(horizontal = 16.dp, vertical = 8.dp)) {
                Row(Modifier.fillMaxWidth()) {
                    Text(setting.label, Modifier.weight(1f), style = MaterialTheme.typography.bodyLarge)
                    val shown = stepped().let { if (it % 1.0 == 0.0) it.toInt().toString() else it.toString().replace('.', ',') }
                    Text("$shown ${setting.unit}".trim(), color = MaterialTheme.colorScheme.primary)
                }
                description?.let { Text(it, style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant) }
                Slider(value, { value = it }, valueRange = setting.min.toFloat()..setting.max.toFloat(), onValueChangeFinished = { save(JsonPrimitive(stepped())) })
            }
        }
        else -> {
            var text by remember(setting.value) { mutableStateOf(setting.value.contentOrNull.orEmpty()) }
            OutlinedTextField(
                text,
                { typed ->
                    text = typed
                    // Une couleur n'est enregistrée qu'une fois complète.
                    if (setting.type != "color" || Regex("#[0-9a-fA-F]{6}").matches(typed)) save(JsonPrimitive(typed))
                },
                Modifier.fillMaxWidth().padding(horizontal = 16.dp, vertical = 8.dp),
                label = { Text(setting.label) },
                supportingText = description?.let { { Text(it) } },
                singleLine = true,
            )
        }
    }
}
