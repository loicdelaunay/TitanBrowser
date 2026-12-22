package io.github.loicdelaunay.titanfox

import io.github.loicdelaunay.titanfox.browser.BackHistory
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test

class BackHistoryTest {
    private fun BackHistory.visit(index: Int, url: String, previous: String? = null, touch: Boolean = false) {
        commit(index, url, previous)
        if (touch) touched = true
    }

    @Test
    fun redirect_pages_are_skipped() {
        // Lien de Gemini : page de redirection, puis l'article.
        val history = BackHistory()
        history.visit(0, "redirection")
        history.visit(1, "article", "redirection")
        assertNull("rien où revenir : l'autre application", history.steps())
        // Un lien touché dans l'article : « Retour » revient à l'article.
        history.touched = true
        history.visit(2, "suite", "article")
        assertEquals(-1, history.steps())
    }

    @Test
    fun several_redirects_are_skipped_at_once() {
        val history = BackHistory()
        history.visit(0, "recherche", touch = true)
        history.visit(1, "redirection 1", "recherche")
        history.visit(2, "redirection 2", "redirection 1")
        history.visit(3, "article", "redirection 2")
        assertEquals(-3, history.steps())
        // Revenu à la recherche sans la toucher, puis en avant par le bouton.
        history.visit(0, "recherche")
        assertNull(history.steps())
        history.touched = true
        history.visit(3, "article", "redirection 2")
        assertEquals(-3, history.steps())
    }

    @Test
    fun a_new_path_forgets_the_old_one() {
        val history = BackHistory()
        history.visit(0, "a", touch = true)
        history.visit(1, "redirection", "a")
        history.visit(2, "b", "redirection")
        history.visit(0, "a", touch = true)
        history.visit(1, "c", "a", touch = true)
        history.visit(2, "d", "c")
        assertEquals(-1, history.steps())
    }

    @Test
    fun a_full_history_shifts() {
        val history = BackHistory()
        for (i in 0..48) history.visit(i, "page $i", if (i > 0) "page ${i - 1}" else null, touch = true)
        history.visit(49, "redirection", "page 48")
        // 50 pages au plus : la première disparaît, la place reste 49.
        history.visit(49, "article", "redirection")
        assertEquals(-2, history.steps())
    }
}
