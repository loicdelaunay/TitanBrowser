package io.github.loicdelaunay.titanfox

import androidx.compose.ui.unit.dp
import io.github.loicdelaunay.titanfox.ui.CameraHole
import io.github.loicdelaunay.titanfox.ui.EdgeTop
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class EdgeTopTest {
    @Test
    fun camera_in_the_middle_splits_the_bar() {
        val top = EdgeTop(411.dp, CameraHole(190.dp, 221.dp, 44.dp))
        assertTrue(top.split && top.usable)
        assertEquals(190.dp to 190.dp, top.left to top.right)
    }

    @Test
    fun camera_in_a_corner_pushes_the_bar() {
        val right = EdgeTop(840.dp, CameraHole(790.dp, 820.dp, 40.dp))
        assertFalse(right.split)
        assertEquals(12.dp to 56.dp, right.start to right.end)
        val left = EdgeTop(411.dp, CameraHole(20.dp, 50.dp, 40.dp))
        assertEquals(56.dp to 12.dp, left.start to left.end)
    }

    @Test
    fun without_a_camera_the_bar_is_whole() {
        val top = EdgeTop(411.dp, null)
        assertTrue(top.usable && !top.split)
        assertEquals(12.dp to 12.dp, top.start to top.end)
    }

    @Test
    fun a_wide_notch_keeps_the_status_bar() {
        assertFalse(EdgeTop(360.dp, CameraHole(80.dp, 280.dp, 30.dp)).usable)
    }
}
