package io.github.loicdelaunay.titanfox

import android.content.Context
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.serialization.SerialName
import kotlinx.serialization.Serializable
import kotlinx.serialization.json.Json

/** Où se place la barre d'adresse. */
@Serializable
enum class BarPosition { @SerialName("top") TOP, @SerialName("bottom") BOTTOM }

/** Comment s'affichent les onglets. */
@Serializable
enum class TabsLayout {
    /** Grille plein écran derrière le bouton des onglets (comme Chrome sur téléphone). */
    @SerialName("grid") GRID,

    /** Barre d'onglets horizontale (comme sur ordinateur et tablette). */
    @SerialName("strip") STRIP,

    /** Colonne d'onglets sur le côté (onglets verticaux de l'ordinateur). */
    @SerialName("side") SIDE,
}

/** Côté de l'écran. */
@Serializable
enum class Side { @SerialName("left") LEFT, @SerialName("right") RIGHT }

/** Mode table (pliable posé, à moitié plié) : ce que montre la moitié basse. */
@Serializable
enum class TabletopStyle {
    /** Barre d'adresse et onglets. */
    @SerialName("classic") CLASSIC,

    /** Pupitre : barre d'adresse, commandes du média de la page, actions et onglets. */
    @SerialName("remote") REMOTE,
}

/** Quand le navigateur passe en mode livre (pliable tenu comme un livre). */
@Serializable
enum class BookTrigger {
    @SerialName("never") NEVER,

    /** Pliable à moitié ouvert, charnière verticale (tenu comme un livre). */
    @SerialName("half_opened") HALF_OPENED,

    /** Pliable déplié, à plat ou à moitié ouvert (charnière verticale). */
    @SerialName("unfolded") UNFOLDED,

    /** Tout écran large : pliable déplié, ou tablette (coupée au milieu). */
    @SerialName("wide") WIDE,
}

/** Ce que montre le mode livre. */
@Serializable
enum class BookStyle {
    /** Les onglets d'un côté de la charnière, la page de l'autre. */
    @SerialName("tabs") TABS,

    /** Deux onglets côte à côte, un de chaque côté de la charnière. */
    @SerialName("split") SPLIT,
}

/** Lecture automatique des vidéos et des sons des pages. */
@Serializable
enum class Autoplay {
    /** Sans son seulement (comme Chrome) : aperçus et vidéos muettes ; le son attend un geste sur la page. */
    @SerialName("muted") MUTED,

    /** Toujours, même avec le son. */
    @SerialName("always") ALWAYS,

    /** Jamais : rien ne démarre sans un geste sur la page, même sans son. */
    @SerialName("never") NEVER,
}

/** Onglet affiché quand celui qu'on regarde se ferme. */
@Serializable
enum class AfterClose {
    /** La page qui l'avait ouvert, sinon le suivant (comme Chrome). */
    @SerialName("auto") AUTO,
    @SerialName("last_used") LAST_USED,
    @SerialName("left") LEFT,
    @SerialName("right") RIGHT,
}

/** Optimisation réseau : à quel point les images sont réduites. */
@Serializable
enum class OptimizeLevel(
    /** Qualité WebP, de 10 à 90. */
    val quality: Int,
    /** Largeur au-delà de laquelle une image est réduite (0 : dimensions gardées). */
    val maxWidth: Int,
) {
    @SerialName("balanced") BALANCED(60, 0),
    @SerialName("maximum") MAXIMUM(30, 1280),
}

/** Navigation privée : réglages propres (quand `privateOwnSettings` est activé). */
@Serializable
data class PrivatePrefs(
    /** Mêmes identifiants que `AppSettings.searchEngine`. */
    val searchEngine: String = "duck_duck_go",
    val searchSuggestions: Boolean = false,
    val adblockEnabled: Boolean = true,
    /** Mode sombre des pages (les autres réglages du mode sombre restent communs). */
    val darkPages: Boolean = false,
    val thirdPartyCookies: Boolean = false,
    val autoplay: Autoplay = Autoplay.MUTED,
)

/**
 * Réglages de la page « Disposition et pliables ». La navigation privée peut
 * avoir les siens (`AppSettings.privateOwnLayout`) ; mêmes valeurs par défaut
 * que les champs de `AppSettings`.
 */
@Serializable
data class LayoutSettings(
    val narrow: LayoutPrefs = LayoutPrefs(),
    val wideOwnLayout: Boolean = true,
    val wide: LayoutPrefs = LayoutPrefs(tabs = TabsLayout.STRIP),
    val tabletop: Boolean = true,
    val tabletopStyle: TabletopStyle = TabletopStyle.REMOTE,
    val tabletopMedia: Boolean = true,
    val tabletopActions: Boolean = true,
    val focusAddressOnNewTab: Boolean = true,
    val splitView: Boolean = true,
    val tabLongPress: Boolean = true,
    val groupNewTabs: Boolean = true,
    val swipeTabs: Boolean = true,
    val linkMenuAtFinger: Boolean = true,
    val bookTrigger: BookTrigger = BookTrigger.HALF_OPENED,
    val bookStyle: BookStyle = BookStyle.TABS,
    val swipeUpCloseTab: Boolean = true,
    val hideBarsOnScroll: Boolean = true,
)

/** Disposition d'un type d'écran : barre d'adresse et onglets. */
@Serializable
data class LayoutPrefs(
    val bar: BarPosition = BarPosition.TOP,
    val tabs: TabsLayout = TabsLayout.GRID,
    /** Barre d'onglets (STRIP) : au-dessus ou en dessous de la page. */
    val tabsPosition: BarPosition = BarPosition.TOP,
    /** Onglets sur le côté (SIDE), ou dans la barre à portée de pouce : à gauche ou à droite. */
    val tabsSide: Side = Side.LEFT,
    /** Écran large : onglets et barre d'adresse sur une seule ligne en bas, à portée de pouce. */
    val thumbBar: Boolean = false,
)

/** Réglages de la synchronisation (mêmes clés que `SyncSettings` du cœur Rust). */
@Serializable
data class SyncPrefs(
    val server: String = "",
    @SerialName("device_name") val deviceName: String = "",
    /** « off », « devices » ou « mirror ». */
    val tabs: String = "devices",
    val history: Boolean = true,
    @SerialName("history_days") val historyDays: Int = 90,
    val bookmarks: Boolean = true,
    val settings: Boolean = true,
    val sites: Boolean = true,
    val apps: Boolean = false,
    val snapshots: Boolean = true,
    @SerialName("snapshot_minutes") val snapshotMinutes: Int = 60,
    @SerialName("snapshot_keep") val snapshotKeep: Int = 10,
    val sessions: Boolean = true,
    /** Mots de passe du gestionnaire de TitanFox : seulement si l'utilisateur le demande. */
    val passwords: Boolean = false,
)

/** Gestionnaire de mots de passe : propre à cet appareil, jamais synchronisé. */
@Serializable
data class PasswordPrefs(
    /** Interrupteur général : proposer d'enregistrer et de remplir. */
    val enabled: Boolean = true,
    val offerSave: Boolean = true,
    /** Proposer un mot de passe fort dans les inscriptions. */
    val suggest: Boolean = true,
    /**
     * Android a déjà un gestionnaire (Google, Bitwarden…) : TitanFox agit-il
     * quand même ? null : pas encore demandé.
     */
    val beside: Boolean? = null,
)

/** Règle du mode sombre pour un site (comme sur ordinateur). */
@Serializable
data class SiteDarkRule(
    /** « auto », « force_on » ou « force_off ». */
    val state: String = "auto",
    val mode: String? = null,
    val brightness: Int? = null,
    val contrast: Int? = null,
    val sepia: Int? = null,
    val grayscale: Int? = null,
)

/**
 * Mode sombre des pages (style Dark Reader) et anti-flashs blancs : mêmes
 * réglages et même format que sur ordinateur (clé `dark_mode`, synchronisée).
 */
@Serializable
data class DarkModePrefs(
    /** Mode sombre sur les sites clairs. */
    val enabled: Boolean = false,
    /** Ne pas toucher aux sites déjà sombres. */
    @SerialName("auto_detect_dark") val autoDetectDark: Boolean = true,
    @SerialName("anti_white_flash") val antiWhiteFlash: Boolean = false,
    /** « dynamic », « filter », « filter_plus », « static » ou « dim ». */
    val mode: String = "dynamic",
    val brightness: Int = 100,
    val contrast: Int = 100,
    val sepia: Int = 0,
    val grayscale: Int = 0,
    @SerialName("schedule_enabled") val scheduleEnabled: Boolean = false,
    /** Minutes depuis minuit. */
    @SerialName("schedule_start_minutes") val scheduleStart: Int = 20 * 60,
    @SerialName("schedule_end_minutes") val scheduleEnd: Int = 7 * 60,
    val sites: Map<String, SiteDarkRule> = emptyMap(),
)

/** Algorithmes du mode sombre (les mêmes que sur ordinateur). */
val DARK_MODES = listOf(
    "dynamic" to "Dynamique",
    "filter" to "Filtre",
    "filter_plus" to "Filtre+",
    "static" to "Statique",
    "dim" to "Atténué",
)

/** Réglages de l'application (enregistrés en JSON). */
@Serializable
data class AppSettings(
    /** « system », « light » ou « dark ». */
    val themeMode: String = "system",
    /** Couleur source 0xRRGGBB ; absente : couleurs du fond d'écran (Material You). */
    val seed: Int? = null,
    /** « tonal », « vibrant », « expressive », « neutral » ou « monochrome ». */
    val style: String = "tonal",
    /** « standard », « medium » ou « high ». */
    val contrast: String = "standard",
    /** Teinter la barre d'outils et l'onglet actif de la couleur du site. */
    val tabThemeColor: Boolean = true,
    /** « duck_duck_go », « qwant », « brave », « google » ou « bing ». */
    val searchEngine: String = "duck_duck_go",
    val searchSuggestions: Boolean = true,
    /** Écran étroit : téléphone, ou pliable replié. */
    val narrow: LayoutPrefs = LayoutPrefs(),
    /** Écran large (pliable déplié, tablette) : réglages propres, ou ceux de l'écran étroit. */
    val wideOwnLayout: Boolean = true,
    val wide: LayoutPrefs = LayoutPrefs(tabs = TabsLayout.STRIP),
    /** Pliable à moitié ouvert, à plat sur une table : page en haut, commandes en bas. */
    val tabletop: Boolean = true,
    val tabletopStyle: TabletopStyle = TabletopStyle.REMOTE,
    /** Mode table en pupitre : commandes du média de la page (lecture, position, son, vitesse). */
    val tabletopMedia: Boolean = true,
    /** Mode table en pupitre : boutons d'action (précédente, suivante, haut et bas de la page…). */
    val tabletopActions: Boolean = true,
    /** Nouvel onglet ouvert : le clavier va directement à la barre d'adresse. */
    val focusAddressOnNewTab: Boolean = true,
    /** Écran large : deux onglets côte à côte (« Afficher à côté »). */
    val splitView: Boolean = true,
    /** Appui long sur un onglet : menu (afficher à côté, grouper, fermer). */
    val tabLongPress: Boolean = true,
    /** Un onglet ouvert depuis un onglet groupé rejoint son groupe, comme Chrome. */
    val groupNewTabs: Boolean = true,
    /** Glisser sur la barre d'adresse vers la gauche ou la droite : onglet voisin. */
    val swipeTabs: Boolean = true,
    /** Appui long sur un lien ou une image : menu à l'endroit du doigt (sinon par le bas). */
    val linkMenuAtFinger: Boolean = true,
    /** Mode lecture : sites ouverts toujours en mode lecture (noms d'hôte). */
    val readerSites: List<String> = emptyList(),
    /** Mode lecture : « auto » (thème de TitanFox), « light », « sepia » ou « dark ». */
    val readerTheme: String = "auto",
    /** Mode lecture : taille du texte, en pixels CSS. */
    val readerFontSize: Int = 19,
    val readerSerif: Boolean = true,
    /** Accueil : proposer de faire de TitanFox le navigateur par défaut (jusqu'à refus). */
    val defaultBrowserCard: Boolean = true,
    /** Téléchargements : demander le nom et le dossier de chaque fichier. */
    val downloadAsk: Boolean = false,
    /** Dossier des téléchargements : « titanfox » (Téléchargements/TitanFox), « download » ou « documents ». */
    val downloadFolder: String = "titanfox",
    /** Téléchargements : segments téléchargés en parallèle par fichier. */
    val downloadSegments: Int = 8,
    /** Téléchargements menés en même temps (les autres attendent). */
    val downloadConcurrent: Int = 3,
    /** Mode livre : quand il se déclenche ; rien n'est posé sous la charnière. */
    val bookTrigger: BookTrigger = BookTrigger.HALF_OPENED,
    /** Mode livre : onglets et page, ou deux pages côte à côte. */
    val bookStyle: BookStyle = BookStyle.TABS,
    /** Lecture automatique des vidéos et des sons. */
    val autoplay: Autoplay = Autoplay.MUTED,
    /**
     * Navigateur annoncé aux sites : « chrome » (par défaut), « edge »,
     * « firefox », « safari », « engine » (WebView sans retouche) ou « custom ».
     */
    val userAgent: String = "chrome",
    /** Agent utilisateur complet du préréglage « custom ». */
    val customUserAgent: String = "",
    /** Paiements sur le Web (Payment Request) avec les applications de paiement (Google Pay…). */
    val webPayments: Boolean = true,
    /** « Mes filtres » : règles du bloqueur de l'utilisateur (sites bloqués, éléments masqués…). */
    val userFilters: List<String> = emptyList(),
    /** Addons de TitanFox : actifs ou non, et leurs réglages (réglage `addons` de l'ordinateur). */
    val addons: kotlinx.serialization.json.JsonObject = kotlinx.serialization.json.JsonObject(emptyMap()),
    /** Met à jour tout seul les addons livrés ou venus du catalogue. */
    val addonsAutoUpdate: Boolean = true,
    /** Adresse du catalogue des addons ; vide : celui de TitanFox, sur GitHub. */
    val addonsCatalogue: String = "",
    /** Glisser vers le haut sur le bouton des onglets : ferme l'onglet affiché. */
    val swipeUpCloseTab: Boolean = true,
    /** Onglet affiché après une fermeture. */
    val afterClose: AfterClose = AfterClose.AUTO,
    /** Navigation privée : réglages propres (moteur, bloqueur, mode sombre, cookies, lecture automatique). */
    val privateOwnSettings: Boolean = false,
    val privateSettings: PrivatePrefs = PrivatePrefs(),
    /** Navigation privée : disposition propre (page « Disposition et pliables »). */
    val privateOwnLayout: Boolean = false,
    /** Disposition des onglets privés ; absente : copie de la classique, prise à l'activation. */
    val privateLayout: LayoutSettings? = null,
    /**
     * Onglets en arrière-plan gardés actifs (les autres dorment). Toutes les
     * pages d'Android partagent un même fil de rendu : moins il y en a,
     * plus la page affichée reste fluide.
     */
    val backgroundLivePages: Int = 2,
    /** Mise en veille des onglets en arrière-plan après ce délai, en secondes (0 : jamais). */
    val sleepBackgroundAfter: Int = 120,
    /** Un onglet qui joue du son (musique, vidéo) n'est pas mis en veille. */
    val keepPlayingTabsAwake: Boolean = true,
    /** Économie de mémoire automatique quand Android est en économie d'énergie. */
    val memorySaverAuto: Boolean = true,
    /**
     * Optimisation réseau : images réduites par le serveur de synchronisation.
     * Propre à cet appareil (jamais synchronisée) : elle dépend de sa connexion.
     */
    val optimize: Boolean = false,
    val optimizeLevel: OptimizeLevel = OptimizeLevel.BALANCED,
    /** Masquer les barres en faisant défiler la page vers le bas. */
    val hideBarsOnScroll: Boolean = true,
    /**
     * Bord à bord : la barre d'état cachée, celle de TitanFox à sa place, de
     * part et d'autre de la caméra. Propre à cet appareil, jamais synchronisé.
     */
    val edgeToEdge: Boolean = false,
    /** Le mode a été proposé (une seule fois). */
    val edgePromptDone: Boolean = false,
    val restoreSession: Boolean = true,
    val thirdPartyCookies: Boolean = false,
    /** Bloqueur de publicités et de traqueurs. */
    val adblockEnabled: Boolean = true,
    /** Adresses des listes de filtres ; absentes : celles du catalogue activées par défaut. */
    val filterLists: List<String>? = null,
    /** Sites où rien n'est bloqué (noms d'hôte). */
    val adblockExceptions: List<String> = emptyList(),
    val darkMode: DarkModePrefs = DarkModePrefs(),
    /** Confidentialité réglée sur ordinateur (clé `privacy`, reçue par la synchronisation). */
    val privacy: kotlinx.serialization.json.JsonObject? = null,
    val passwords: PasswordPrefs = PasswordPrefs(),
    val updateCheck: Boolean = true,
    val updateHours: Int = 1,
    val sync: SyncPrefs = SyncPrefs(),
) {
    /** Disposition à appliquer selon la largeur de l'écran. */
    fun layout(wide: Boolean): LayoutPrefs = if (wide && wideOwnLayout) this.wide else narrow

    /**
     * Réglages qui s'appliquent à un onglet : ceux de la navigation privée
     * pour un onglet privé (s'ils sont activés). Sans réglages propres, un
     * onglet privé n'envoie pas sa saisie au moteur (pas de suggestions).
     */
    fun forTab(incognito: Boolean): AppSettings {
        if (!incognito) return this
        // Disposition propre aux onglets privés, indépendante des autres réglages.
        val base = if (privateOwnLayout) withLayout(privateLayoutOrCopy()) else this
        return if (privateOwnSettings) {
            privateSettings.let { p ->
                base.copy(
                    searchEngine = p.searchEngine,
                    searchSuggestions = p.searchSuggestions,
                    adblockEnabled = p.adblockEnabled,
                    darkMode = darkMode.copy(enabled = p.darkPages),
                    thirdPartyCookies = p.thirdPartyCookies,
                    autoplay = p.autoplay,
                )
            }
        } else {
            base.copy(searchSuggestions = false)
        }
    }

    /** Réglages de la page « Disposition et pliables » (navigation classique). */
    fun layoutSettings(): LayoutSettings = LayoutSettings(
        narrow = narrow,
        wideOwnLayout = wideOwnLayout,
        wide = wide,
        tabletop = tabletop,
        tabletopStyle = tabletopStyle,
        tabletopMedia = tabletopMedia,
        tabletopActions = tabletopActions,
        focusAddressOnNewTab = focusAddressOnNewTab,
        splitView = splitView,
        tabLongPress = tabLongPress,
        groupNewTabs = groupNewTabs,
        swipeTabs = swipeTabs,
        linkMenuAtFinger = linkMenuAtFinger,
        bookTrigger = bookTrigger,
        bookStyle = bookStyle,
        swipeUpCloseTab = swipeUpCloseTab,
        hideBarsOnScroll = hideBarsOnScroll,
    )

    /** Mêmes réglages avec la disposition `l`. */
    fun withLayout(l: LayoutSettings): AppSettings = copy(
        narrow = l.narrow,
        wideOwnLayout = l.wideOwnLayout,
        wide = l.wide,
        tabletop = l.tabletop,
        tabletopStyle = l.tabletopStyle,
        tabletopMedia = l.tabletopMedia,
        tabletopActions = l.tabletopActions,
        focusAddressOnNewTab = l.focusAddressOnNewTab,
        splitView = l.splitView,
        tabLongPress = l.tabLongPress,
        groupNewTabs = l.groupNewTabs,
        swipeTabs = l.swipeTabs,
        linkMenuAtFinger = l.linkMenuAtFinger,
        bookTrigger = l.bookTrigger,
        bookStyle = l.bookStyle,
        swipeUpCloseTab = l.swipeUpCloseTab,
        hideBarsOnScroll = l.hideBarsOnScroll,
    )

    /** Disposition des onglets privés (copie de la classique tant qu'elle n'a pas été réglée). */
    fun privateLayoutOrCopy(): LayoutSettings = privateLayout ?: layoutSettings()

    /** Le site `host` est-il bloqué par « Mes filtres » ? */
    fun isSiteBlocked(host: String): Boolean = siteBlockRule(host) in userFilters

    /** Bloque ou débloque le site `host` (règle `||hôte^$document`). */
    fun toggleSiteBlock(host: String): AppSettings {
        val rule = siteBlockRule(host)
        return copy(userFilters = if (rule in userFilters) userFilters - rule else userFilters + rule)
    }

    /** Active ou coupe l'addon `id`. */
    fun withAddon(id: String, enabled: Boolean): AppSettings =
        withAddonState(id) { it + ("enabled" to kotlinx.serialization.json.JsonPrimitive(enabled)) }

    /** Change le réglage `key` de l'addon `id`. */
    fun withAddonSetting(id: String, key: String, value: kotlinx.serialization.json.JsonElement): AppSettings =
        withAddonState(id) { state ->
            val settings = state["settings"] as? kotlinx.serialization.json.JsonObject ?: kotlinx.serialization.json.JsonObject(emptyMap())
            state + ("settings" to kotlinx.serialization.json.JsonObject(settings + (key to value)))
        }

    private fun withAddonState(
        id: String,
        change: (Map<String, kotlinx.serialization.json.JsonElement>) -> Map<String, kotlinx.serialization.json.JsonElement>,
    ): AppSettings {
        val state = addons[id] as? kotlinx.serialization.json.JsonObject ?: kotlinx.serialization.json.JsonObject(emptyMap())
        return copy(addons = kotlinx.serialization.json.JsonObject(addons + (id to kotlinx.serialization.json.JsonObject(change(state)))))
    }

    /** Active ou coupe le mode sombre des pages, pour la navigation privée ou la classique. */
    fun withDarkPages(incognito: Boolean, enabled: Boolean): AppSettings =
        if (incognito && privateOwnSettings) copy(privateSettings = privateSettings.copy(darkPages = enabled))
        else copy(darkMode = darkMode.copy(enabled = enabled))

    /** Adresse de recherche (la requête encodée s'ajoute à la fin). */
    fun searchPrefix(): String = SEARCH_ENGINES.firstOrNull { it.id == searchEngine }?.query ?: SEARCH_ENGINES[0].query
}

/** Règle de « Mes filtres » qui bloque tout le site (comme sur ordinateur). */
fun siteBlockRule(host: String): String = "||${host.removePrefix("www.")}^\$document"

/** Moteur de recherche : mêmes choix que sur ordinateur. */
data class SearchEngine(val id: String, val name: String, val query: String, val suggest: String)

val SEARCH_ENGINES = listOf(
    SearchEngine("duck_duck_go", "DuckDuckGo", "https://duckduckgo.com/?q=", "https://duckduckgo.com/ac/?type=list&q="),
    SearchEngine("qwant", "Qwant", "https://www.qwant.com/?q=", "https://api.qwant.com/v3/suggest?locale=fr_FR&q="),
    SearchEngine("brave", "Brave Search", "https://search.brave.com/search?q=", "https://search.brave.com/api/suggest?q="),
    SearchEngine("google", "Google", "https://www.google.com/search?q=", "https://suggestqueries.google.com/complete/search?client=firefox&q="),
    SearchEngine("bing", "Bing", "https://www.bing.com/search?q=", "https://api.bing.com/osjson.aspx?query="),
)

/** Couleurs sources proposées (les mêmes que sur ordinateur). */
val SEED_PRESETS = listOf(
    "Violet" to 0x6750A4,
    "Bleu" to 0x0061A4,
    "Sarcelle" to 0x006A60,
    "Vert" to 0x386A20,
    "Jaune" to 0x695F00,
    "Orange" to 0x8B5000,
    "Rouge" to 0xBA1A1A,
    "Rose" to 0x984061,
)

val JSON = Json {
    ignoreUnknownKeys = true
    encodeDefaults = true
    explicitNulls = false
}

/** Réglages enregistrés dans les préférences de l'application. */
class SettingsStore(context: Context) {
    private val prefs = context.getSharedPreferences("titanfox", Context.MODE_PRIVATE)
    private val state = MutableStateFlow(load())
    val settings: StateFlow<AppSettings> = state

    /** Appelé après chaque changement fait par l'utilisateur (synchronisation des réglages partagés). */
    var onChanged: ((before: AppSettings, after: AppSettings) -> Unit)? = null

    private fun load(): AppSettings =
        prefs.getString(KEY, null)?.let { runCatching { JSON.decodeFromString<AppSettings>(it) }.getOrNull() } ?: AppSettings()

    val current: AppSettings get() = state.value

    fun update(change: (AppSettings) -> AppSettings) {
        val before = state.value
        val after = change(before)
        if (after == before) return
        state.value = after
        prefs.edit().putString(KEY, JSON.encodeToString(after)).apply()
        onChanged?.invoke(before, after)
    }

    /** Applique des réglages reçus d'un autre appareil (sans les renvoyer). */
    fun replaceFromSync(after: AppSettings) {
        if (after == state.value) return
        state.value = after
        prefs.edit().putString(KEY, JSON.encodeToString(after)).apply()
    }

    private companion object {
        const val KEY = "settings"
    }
}
