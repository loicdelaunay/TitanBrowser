package io.github.loicdelaunay.titanfox.ui

import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.*
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import io.github.loicdelaunay.titanfox.AppModel
import io.github.loicdelaunay.titanfox.AppSettings
import io.github.loicdelaunay.titanfox.DARK_MODES
import io.github.loicdelaunay.titanfox.DarkModePrefs
import io.github.loicdelaunay.titanfox.R
import io.github.loicdelaunay.titanfox.SiteDarkRule
import io.github.loicdelaunay.titanfox.browser.Tab
import kotlinx.coroutines.delay

private fun hostKey(host: String) = host.lowercase().removePrefix("www.")

/** Heure « HH:MM » de minutes depuis minuit. */
private fun hhmm(minutes: Int) = "%02d:%02d".format((minutes / 60) % 24, minutes % 60)

/** Ajoute ou retire un site des exceptions du bloqueur. */
fun toggleException(s: AppSettings, host: String, excepted: Boolean): AppSettings {
    val key = hostKey(host)
    val others = s.adblockExceptions.filter { hostKey(it) != key }
    return s.copy(adblockExceptions = if (excepted) others + key else others)
}

/** Règle du mode sombre d'un site (« auto » retire la règle si elle n'a rien d'autre). */
fun setSiteDark(s: AppSettings, host: String, state: String): AppSettings {
    val key = hostKey(host)
    val rule = (s.darkMode.sites[key] ?: SiteDarkRule()).copy(state = state)
    val empty = rule == SiteDarkRule()
    val sites = if (empty) s.darkMode.sites - key else s.darkMode.sites + (key to rule)
    return s.copy(darkMode = s.darkMode.copy(sites = sites))
}

/** Panneau du site (bouclier de la barre d'adresse) : bloqueur et mode sombre de ce site. */
@Composable
fun SiteSheet(model: AppModel, ui: UiState, tab: Tab) {
    val all by model.settings.settings.collectAsState()
    // Onglet privé : bloqueur de la navigation privée (réglages propres).
    val settings = all.forTab(tab.incognito)
    val host = hostKey(tab.host)
    val excepted = isExcepted(settings, host)
    val cs = MaterialTheme.colorScheme
    ModalBottomSheet(onDismissRequest = { ui.siteSheet = false }) {
        Column(Modifier.padding(bottom = 24.dp)) {
            Row(Modifier.padding(horizontal = 24.dp, vertical = 8.dp), verticalAlignment = Alignment.CenterVertically) {
                SiteIcon(tab.favicon, host, size = 28.dp)
                Spacer(Modifier.width(14.dp))
                Column {
                    Text(host, style = MaterialTheme.typography.titleMedium, maxLines = 1, overflow = TextOverflow.Ellipsis)
                    Text(
                        when {
                            tab.isSecure -> "Connexion sécurisée"
                            tab.certificateAccepted -> "Certificat non vérifié, accepté par vous"
                            else -> "Connexion non chiffrée"
                        },
                        style = MaterialTheme.typography.bodySmall, color = cs.onSurfaceVariant)
                }
            }
            HorizontalDivider(Modifier.padding(vertical = 8.dp))
            Row(Modifier.fillMaxWidth().padding(horizontal = 24.dp, vertical = 8.dp), verticalAlignment = Alignment.CenterVertically) {
                TfIcon(if (settings.adblockEnabled && !excepted) R.drawable.ic_shield_fill else R.drawable.ic_shield, null, tint = cs.primary)
                Spacer(Modifier.width(16.dp))
                Column(Modifier.weight(1f)) {
                    Text("Bloqueur de publicités", style = MaterialTheme.typography.bodyLarge)
                    Text(
                        when {
                            !settings.adblockEnabled && tab.incognito && all.privateOwnSettings -> "Désactivé pour la navigation privée"
                            !settings.adblockEnabled -> "Désactivé dans les réglages"
                            excepted -> "Désactivé sur ce site"
                            tab.blocked == 0 -> "Rien de bloqué sur cette page"
                            tab.blocked == 1 -> "1 publicité ou traqueur bloqué sur cette page"
                            else -> "${tab.blocked} publicités et traqueurs bloqués sur cette page"
                        },
                        style = MaterialTheme.typography.bodySmall, color = cs.onSurfaceVariant,
                    )
                }
                Switch(
                    checked = settings.adblockEnabled && !excepted,
                    enabled = settings.adblockEnabled,
                    onCheckedChange = { on ->
                        model.settings.update { toggleException(it, host, excepted = !on) }
                        model.browser.reload()
                    },
                )
            }
            Column(Modifier.padding(horizontal = 24.dp, vertical = 8.dp)) {
                Row(verticalAlignment = Alignment.CenterVertically) {
                    TfIcon(R.drawable.ic_dark_mode, null, tint = cs.primary)
                    Spacer(Modifier.width(16.dp))
                    Column {
                        Text("Mode sombre sur ce site", style = MaterialTheme.typography.bodyLarge)
                        Text(
                            when {
                                tab.darkApplied -> "Appliqué à cette page"
                                tab.pageIsDark -> "Ce site est déjà sombre"
                                else -> "Page affichée telle quelle"
                            },
                            style = MaterialTheme.typography.bodySmall, color = cs.onSurfaceVariant,
                        )
                    }
                }
                Spacer(Modifier.height(10.dp))
                val state = settings.darkMode.sites[host]?.state ?: "auto"
                SingleChoiceSegmentedButtonRow(Modifier.fillMaxWidth()) {
                    listOf("auto" to "Auto", "force_on" to "Toujours", "force_off" to "Jamais").forEachIndexed { i, (value, label) ->
                        SegmentedButton(selected = state == value, onClick = { model.settings.update { setSiteDark(it, host, value) } }, shape = SegmentedButtonDefaults.itemShape(i, 3)) {
                            Text(label)
                        }
                    }
                }
            }
            HorizontalDivider(Modifier.padding(vertical = 8.dp))
            // Filtrer plus : masquer un élément choisi, ou bloquer tout le site.
            ActionRow("Masquer un élément de la page…", "Touchez l'élément, puis « Masquer » ; ajouté à « Mes filtres »", R.drawable.ic_arrow_selector_tool) {
                ui.siteSheet = false
                model.browser.pickElement(tab)
            }
            val siteBlocked = all.isSiteBlocked(host)
            ActionRow(
                if (siteBlocked) "Débloquer ce site" else "Bloquer ce site",
                if (siteBlocked) "Il pourra de nouveau s'ouvrir" else "Il ne s'ouvrira plus, ni ses fenêtres",
                R.drawable.ic_shield,
            ) {
                model.settings.update { it.toggleSiteBlock(host) }
                ui.siteSheet = false
                model.browser.reload()
            }
            // Avertissement passé (http, certificat) : on peut revenir dessus.
            if (tab.problem == null && model.browser.exceptions.hasAny(android.net.Uri.parse(tab.url).host.orEmpty(), tab.incognito)) {
                ActionRow("Ne plus faire confiance à ce site", "L'avertissement de sécurité reviendra", R.drawable.ic_gpp_maybe) {
                    ui.siteSheet = false
                    model.browser.forgetExceptions(tab)
                }
            }
            ActionRow("Réglages du bloqueur", icon = R.drawable.ic_tune) { ui.siteSheet = false; ui.open(Screen.SETTINGS, "adblock") }
            ActionRow("Réglages du mode sombre", icon = R.drawable.ic_tune) { ui.siteSheet = false; ui.open(Screen.SETTINGS, "dark") }
        }
    }
}

@Composable
fun AdblockSection(model: AppModel, s: AppSettings, update: ((AppSettings) -> AppSettings) -> Unit) {
    val content = model.content
    val catalog = content?.catalog.orEmpty()
    val lists = s.filterLists ?: content?.defaultLists().orEmpty()
    var rules by remember { mutableIntStateOf(content?.rules() ?: 0) }
    LaunchedEffect(content) {
        while (content != null) {
            rules = content.rules()
            delay(1_000)
        }
    }
    Group(null) {
        SwitchRow("Bloquer les publicités et les traqueurs", "Avec adblock-rust (le moteur de Brave) et les listes choisies, comme sur ordinateur", s.adblockEnabled) { v ->
            update { it.copy(adblockEnabled = v) }
        }
        if (s.adblockEnabled) {
            ActionRow(
                "Mettre à jour les listes",
                if (rules > 0) "%,d règles actives".format(rules).replace(',', ' ') else "Chargement des listes…",
                R.drawable.ic_refresh,
            ) { content?.refresh() }
        }
    }
    Group("Listes de filtres") {
        catalog.forEach { list ->
            val on = list.url in lists
            Row(
                Modifier.fillMaxWidth().clickable(enabled = s.adblockEnabled) {
                    update { it.copy(filterLists = if (on) lists - list.url else lists + list.url) }
                }.padding(start = 8.dp, end = 16.dp, top = 6.dp, bottom = 6.dp),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Checkbox(checked = on, onCheckedChange = null, enabled = s.adblockEnabled, modifier = Modifier.padding(8.dp))
                Column(Modifier.weight(1f)) {
                    Text(list.name, style = MaterialTheme.typography.bodyLarge)
                    Text(list.description, style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant)
                }
            }
        }
        if (catalog.isEmpty()) Text("Catalogue indisponible.", Modifier.padding(16.dp))
    }
    Group("Sites sans blocage") {
        if (s.adblockExceptions.isEmpty()) {
            Text(
                "Aucun. Ajoutez-en depuis le bouclier de la barre d'adresse.",
                Modifier.padding(16.dp), style = MaterialTheme.typography.bodyMedium, color = MaterialTheme.colorScheme.onSurfaceVariant,
            )
        }
        s.adblockExceptions.forEach { host ->
            Row(Modifier.fillMaxWidth().padding(start = 16.dp, end = 4.dp), verticalAlignment = Alignment.CenterVertically) {
                SiteIcon(null, host, size = 24.dp)
                Spacer(Modifier.width(16.dp))
                Text(host, Modifier.weight(1f), style = MaterialTheme.typography.bodyLarge)
                TfIconButton(R.drawable.ic_close, "Bloquer à nouveau sur ce site", { update { toggleException(it, host, excepted = false) } })
            }
        }
    }
    UserFiltersGroup(s, update)
}

/**
 * « Mes filtres » : règles du bloqueur de l'utilisateur, au format des listes
 * (sites bloqués, éléments masqués, adresses), comme sur ordinateur.
 */
@Composable
private fun UserFiltersGroup(s: AppSettings, update: ((AppSettings) -> AppSettings) -> Unit) {
    Group("Mes filtres") {
        Text(
            "Sites bloqués, éléments masqués (« Masquer un élément », ou « site##sélecteur ») et adresses à bloquer (« ||domaine^ »).",
            Modifier.padding(horizontal = 16.dp, vertical = 8.dp),
            style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant,
        )
        s.userFilters.forEach { rule ->
            Row(Modifier.fillMaxWidth().padding(start = 16.dp, end = 4.dp), verticalAlignment = Alignment.CenterVertically) {
                Text(rule, Modifier.weight(1f), style = MaterialTheme.typography.bodyMedium, maxLines = 2, overflow = TextOverflow.Ellipsis)
                TfIconButton(R.drawable.ic_close, "Retirer cette règle", { update { it.copy(userFilters = it.userFilters - rule) } })
            }
        }
        var text by remember { mutableStateOf("") }
        val add = {
            val rule = text.trim()
            if (rule.isNotEmpty() && !rule.startsWith("!")) update { if (rule in it.userFilters) it else it.copy(userFilters = it.userFilters + rule) }
            text = ""
        }
        Row(Modifier.fillMaxWidth().padding(horizontal = 16.dp, vertical = 8.dp), verticalAlignment = Alignment.CenterVertically) {
            OutlinedTextField(
                value = text,
                onValueChange = { text = it },
                modifier = Modifier.weight(1f),
                placeholder = { Text("||pub.exemple.fr^ ou exemple.fr##.bandeau") },
                singleLine = true,
                keyboardOptions = androidx.compose.foundation.text.KeyboardOptions(imeAction = androidx.compose.ui.text.input.ImeAction.Done),
                keyboardActions = androidx.compose.foundation.text.KeyboardActions(onDone = { add() }),
            )
            Spacer(Modifier.width(8.dp))
            FilledTonalButton(onClick = add, enabled = text.isNotBlank()) { Text("Ajouter") }
        }
    }
}

/** Réglages du mode sombre des pages : les mêmes que sur ordinateur. */
@Composable
fun DarkModeSection(s: AppSettings, update: ((AppSettings) -> AppSettings) -> Unit) {
    val d = s.darkMode
    fun set(change: (DarkModePrefs) -> DarkModePrefs) = update { it.copy(darkMode = change(it.darkMode)) }
    var picking by remember { mutableStateOf<String?>(null) }

    Group(null) {
        SwitchRow("Mode sombre sur les sites clairs", "Comme Dark Reader : les pages claires passent en sombre", d.enabled) { v -> set { it.copy(enabled = v) } }
        SwitchRow("Laisser les sites déjà sombres", "Seules les pages claires sont transformées", d.autoDetectDark) { v -> set { it.copy(autoDetectDark = v) } }
        SwitchRow("Anti-flash blanc", "Fond sombre pendant le chargement ; pages trop blanches atténuées", d.antiWhiteFlash) { v -> set { it.copy(antiWhiteFlash = v) } }
    }
    Group("Rendu") {
        ChoiceRow("Algorithme", DARK_MODES, d.mode) { v -> set { it.copy(mode = v) } }
        SliderRow("Luminosité", d.brightness, 50..150, "%") { v -> set { it.copy(brightness = v) } }
        SliderRow("Contraste", d.contrast, 50..150, "%") { v -> set { it.copy(contrast = v) } }
        SliderRow("Sépia", d.sepia, 0..100, "%") { v -> set { it.copy(sepia = v) } }
        SliderRow("Niveaux de gris", d.grayscale, 0..100, "%") { v -> set { it.copy(grayscale = v) } }
    }
    Group("Plage horaire") {
        SwitchRow("Activer automatiquement", "De ${hhmm(d.scheduleStart)} à ${hhmm(d.scheduleEnd)}", d.scheduleEnabled) { v -> set { it.copy(scheduleEnabled = v) } }
        ActionRow("Début", hhmm(d.scheduleStart), R.drawable.ic_bedtime) { picking = "start" }
        ActionRow("Fin", hhmm(d.scheduleEnd), R.drawable.ic_light_mode) { picking = "end" }
    }
    if (d.sites.isNotEmpty()) {
        Group("Sites") {
            d.sites.toSortedMap().forEach { (host, rule) ->
                Row(Modifier.fillMaxWidth().padding(start = 16.dp, end = 4.dp), verticalAlignment = Alignment.CenterVertically) {
                    SiteIcon(null, host, size = 24.dp)
                    Spacer(Modifier.width(16.dp))
                    Column(Modifier.weight(1f)) {
                        Text(host, style = MaterialTheme.typography.bodyLarge)
                        Text(
                            when (rule.state) { "force_on" -> "Toujours sombre"; "force_off" -> "Jamais sombre"; else -> "Réglages personnalisés" },
                            style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant,
                        )
                    }
                    TfIconButton(R.drawable.ic_close, "Oublier ce site", { set { it.copy(sites = it.sites - host) } })
                }
            }
        }
    }
    picking?.let { which ->
        val initial = if (which == "start") d.scheduleStart else d.scheduleEnd
        val state = rememberTimePickerState(initial / 60, initial % 60, is24Hour = true)
        AlertDialog(
            onDismissRequest = { picking = null },
            title = { Text(if (which == "start") "Début du mode sombre" else "Fin du mode sombre") },
            text = { TimePicker(state) },
            confirmButton = {
                TextButton(onClick = {
                    val minutes = state.hour * 60 + state.minute
                    set { if (which == "start") it.copy(scheduleStart = minutes) else it.copy(scheduleEnd = minutes) }
                    picking = null
                }) { Text("Valider") }
            },
            dismissButton = { TextButton(onClick = { picking = null }) { Text("Annuler") } },
        )
    }
}

/** Curseur : la valeur n'est enregistrée qu'au relâchement (les pages ne sont pas recalculées à chaque pas). */
@Composable
fun SliderRow(title: String, value: Int, range: IntRange, unit: String, onChange: (Int) -> Unit) {
    var current by remember(value) { mutableFloatStateOf(value.toFloat()) }
    Column(Modifier.fillMaxWidth().padding(horizontal = 16.dp, vertical = 6.dp)) {
        Row {
            Text(title, Modifier.weight(1f), style = MaterialTheme.typography.bodyLarge)
            Text("${current.toInt()} $unit", style = MaterialTheme.typography.bodyMedium, color = MaterialTheme.colorScheme.primary)
        }
        Slider(
            value = current,
            onValueChange = { current = it },
            onValueChangeFinished = { onChange(current.toInt()) },
            valueRange = range.first.toFloat()..range.last.toFloat(),
        )
    }
}
