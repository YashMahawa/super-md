package dev.supermd.studio

import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test

class TaskBoxGeometryTest {
    private val g = TaskBoxGeometry
    @Test fun sizesFollowTheBodySize() {
        assertEquals(16.56f, g.size(18f), 1e-4f)
        assertEquals(0.22f * 16.56f, g.radius(18f), 1e-4f)
        assertEquals(16.56f + 9f, g.column(18f), 1e-4f)
        assertEquals(0.13f * 16.56f, g.checkStroke(18f), 1e-4f)
    }
    @Test fun borderNeverThinnerThanTheMinimum() {
        assertEquals(1.5f, g.border(10f), 1e-4f)
        assertEquals(0.09f * g.size(40f), g.border(40f), 1e-4f)
    }
    @Test fun centredOnTheCapitalsMiddle() {
        val em = 20f
        assertEquals(g.CENTRE * em, g.baselineFromTop(em) - g.size(em) / 2f, 1e-4f)
        // It overhangs the baseline by no more than a tenth of an em.
        assertTrue(g.baselineFromTop(em) <= g.size(em) && g.size(em) - g.baselineFromTop(em) <= 0.1f * em + 1e-4f)
    }
    @Test fun checkStaysInsideTheBox() {
        assertTrue(g.CHECK.all { it in 0.2f..0.8f })
        assertEquals(6, g.CHECK.size)
    }
}
