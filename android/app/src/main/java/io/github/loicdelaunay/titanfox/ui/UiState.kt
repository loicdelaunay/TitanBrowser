package io.github.loicdelaunay.titanfox.ui

import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.text.TextRange
import androidx.compose.ui.text.input.TextFieldValue
import io.github.loicdelaunay.titanfox.browser.Tab

/** Écrans posés sur le navigateur. */
enum class Screen { TABS, HISTORY, BOOKMARKS, SYNCED, SETTINGS, DOWNLOADS }

/** État de l'interface (hors onglets) : écran ouvert, saisie d'adresse, dialogues. */
class UiState {
    var screen by mutableStateOf<Screen?>(null)
    /** Rubrique des réglages ouverte (null : la liste). */
    var settingsSection by mutableStateOf<String?>(null)
    /** Grille des onglets : onglets privés affichés. */
    var privateTabs by mutableStateOf(false)
    var editing by mutableStateOf(false)
    /** Bord à bord : la barre d'état est cachée. */
    var statusHidden by mutableStateOf(false)
    var editText by mutableStateOf(TextFieldValue())
    var menuOpen by mutableStateOf(false)
    /** Adresse à envoyer à un autre appareil (choix de l'appareil). */
    var sendUrl by mutableStateOf<String?>(null)
    var saveSessionDialog by mutableStateOf(false)
    /** Panneau du site affiché (bloqueur, mode sombre). */
    var siteSheet by mutableStateOf(false)
    /** Réglages du mode lecture (thème, taille, police) ouverts sur l'article. */
    var readerSheet by mutableStateOf(false)
    /** Mode livre à deux pages : l'onglet actif est dans la page de gauche. */
    var splitActiveLeft by mutableStateOf(false)
    /** Groupe d'onglets dont on modifie le nom et la couleur. */
    var editGroupId by mutableStateOf<Long?>(null)
    /** Grille des onglets : groupe ouvert (ses onglets seulement). */
    var openGroupId by mutableStateOf<Long?>(null)

    fun startEditing(tab: Tab?) {
        val text = tab?.displayUrl.orEmpty()
        editText = TextFieldValue(text, TextRange(0, text.length))
        editing = true
    }

    fun open(target: Screen, section: String? = null) {
        editing = false
        menuOpen = false
        settingsSection = section
        screen = target
    }
}
