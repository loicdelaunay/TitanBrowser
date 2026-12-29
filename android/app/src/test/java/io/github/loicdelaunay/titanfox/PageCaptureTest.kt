package io.github.loicdelaunay.titanfox

import io.github.loicdelaunay.titanfox.browser.Area
import io.github.loicdelaunay.titanfox.browser.PageMetrics
import io.github.loicdelaunay.titanfox.browser.fitCapture
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

/** Découpe et mémoire des captures de page. */
class PageCaptureTest {
    private val page = PageMetrics(x = 0.0, y = 200.0, viewWidth = 400.0, viewHeight = 800.0, width = 400.0, height = 5_000.0, layoutWidth = 400.0)

    @Test
    fun areas_are_cut_to_the_page() {
        assertTrue(page.shows(Area(10.0, 250.0, 100.0, 700.0)))
        assertFalse(page.shows(Area(10.0, 250.0, 100.0, 800.0)))
        assertFalse(page.shows(Area(10.0, 100.0, 100.0, 200.0)))
        assertEquals(Area(0.0, 4_900.0, 400.0, 100.0), page.clip(Area(-50.0, 4_900.0, 1e9, 1e9)))
        // La zone vient de la page : elle peut dire n'importe quoi.
        assertNull(page.clip(Area(500.0, 0.0, 10.0, 10.0)))
        assertNull(page.clip(Area(0.0, 0.0, 10.0, 0.0)))
        assertNull(page.clip(Area(Double.NaN, 0.0, 10.0, 10.0)))
        assertNull(page.clip(Area(0.0, 0.0, Double.POSITIVE_INFINITY, 10.0)))
    }

    @Test
    fun long_pages_stay_within_memory() {
        val max = 40_000_000.0
        fun pixels(area: Area, scale: Double) = fitCapture(area, scale, max).let { area.width * scale * it.shrink * it.height * scale * it.shrink }
        val short = Area(0.0, 0.0, 400.0, 3_000.0)
        assertEquals(1.0, fitCapture(short, 2.75, max).shrink, 0.0)
        // Longue : réduite, mais entière.
        val long = Area(0.0, 0.0, 400.0, 30_000.0)
        val fit = fitCapture(long, 2.75, max)
        assertTrue("${fit.shrink}", fit.shrink in 0.4..0.99)
        assertEquals(long.height, fit.height, 0.001)
        assertTrue(pixels(long, 2.75) <= max * 1.001)
        // Sans fin : réduite au plus, puis coupée.
        val endless = Area(0.0, 0.0, 400.0, 1e8)
        assertEquals(0.4, fitCapture(endless, 2.75, max).shrink, 1e-9)
        assertTrue(fitCapture(endless, 2.75, max).height < endless.height)
        assertTrue(pixels(endless, 2.75) <= max * 1.001)
    }
}
