package io.github.loicdelaunay.titanfox.browser

import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.graphics.Color

/**
 * Couleurs des groupes d'onglets : les mêmes noms et teintes que sur
 * ordinateur (`shell/src/browser/groups.rs`), pour que la session s'y retrouve.
 */
enum class GroupColor(val key: String, val label: String, private val light: Long, private val dark: Long) {
    GREY("grey", "Gris", 0xFF5F6368, 0xFFDADCE0),
    BLUE("blue", "Bleu", 0xFF1A73E8, 0xFF8AB4F8),
    RED("red", "Rouge", 0xFFD93025, 0xFFF28B82),
    YELLOW("yellow", "Jaune", 0xFFF9AB00, 0xFFFDD663),
    GREEN("green", "Vert", 0xFF188038, 0xFF81C995),
    PINK("pink", "Rose", 0xFFD01884, 0xFFFF8BCB),
    PURPLE("purple", "Violet", 0xFF9334E6, 0xFFC58AF9),
    CYAN("cyan", "Cyan", 0xFF007B83, 0xFF78D9EC),
    ORANGE("orange", "Orange", 0xFFE8710A, 0xFFFCAD70),
    ;

    /** Teinte de la pastille et du filet, lisible sur le thème clair ou sombre. */
    fun swatch(dark: Boolean): Color = Color(if (dark) this.dark else light)

    companion object {
        /** Ordre des couleurs des nouveaux groupes (le gris en dernier, comme Chrome). */
        val ORDER: List<GroupColor> = listOf(BLUE, RED, YELLOW, GREEN, PINK, PURPLE, CYAN, ORANGE, GREY)

        fun parse(key: String): GroupColor = entries.firstOrNull { it.key == key } ?: BLUE
    }
}

/** Groupe d'onglets : nom (facultatif), couleur, replié ou non. */
class TabGroup(val id: Long, title: String = "", color: GroupColor = GroupColor.BLUE, collapsed: Boolean = false) {
    var title by mutableStateOf(title)
    var color by mutableStateOf(color)
    var collapsed by mutableStateOf(collapsed)
}
