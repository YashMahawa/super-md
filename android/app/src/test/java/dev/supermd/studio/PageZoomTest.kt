package dev.supermd.studio

import org.junit.Assert.assertEquals
import org.junit.Test

class PageZoomTest {
    @Test fun theLineUnderTheFingersStaysPut() {
        val width = 1000f
        // Zooming 1x -> 2x about x = 300: page point 300 must stay at screen 300.
        val pan = PageZoom.panAfter(1f, 2f, 0f, 300f, width)
        assertEquals(300f, 300f * 2f + PageZoom.translation(2f, pan, width), 0.01f)
        // Vertically, focus 400 px down at 2x scrolls 200 page px.
        assertEquals(200f, PageZoom.scrollAfter(1f, 2f, 400f), 0.01f)
    }

    @Test fun panStaysOnThePageAndZoomedOutCentres() {
        assertEquals(1000f, PageZoom.maxPan(2f, 1000f), 0.01f)
        assertEquals(0f, PageZoom.maxPan(0.5f, 1000f), 0.01f)
        assertEquals(1000f, PageZoom.panAfter(1f, 2f, 0f, 2000f, 1000f), 0.01f)
        assertEquals(250f, PageZoom.translation(0.5f, 0f, 1000f), 0.01f)
    }
}
