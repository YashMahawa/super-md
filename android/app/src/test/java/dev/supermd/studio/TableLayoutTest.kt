package dev.supermd.studio

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class TableLayoutTest {
    private fun column(word: Float, line: Float) = ColumnMeasure(word, 0f, line)

    @Test
    fun aTableThatFitsSharesTheSpareRoomByWidth() {
        val (w, scroll) = tableColumnWidths(listOf(column(40f, 100f), column(40f, 300f)), 800f, 16f)
        assertFalse(scroll)
        assertEquals(200f, w[0], 0.01f); assertEquals(600f, w[1], 0.01f)
    }

    @Test
    fun portraitPhoneWrapsEveryColumnInsteadOfSqueezingTheLast() {
        val (w, scroll) = tableColumnWidths(listOf(column(90f, 520f), column(70f, 300f), column(60f, 700f)), 360f, 16f)
        assertFalse(scroll)
        assertEquals(360f, w.sum(), 0.5f)
        assertTrue(w.joinToString(), w.all { it in 64f..200f })
    }

    @Test
    fun formulasNeverShrinkAndForceScrollingWhenTooWide() {
        val (w, scroll) = tableColumnWidths(listOf(ColumnMeasure(20f, 500f, 500f), column(30f, 200f)), 400f, 16f)
        assertTrue(scroll); assertEquals(500f, w[0], 0f)
    }

    @Test
    fun codeBreaksAfterSeparators() {
        assertEquals("arr[​lo.​hi]", breakableCode("arr[lo.hi]"))
    }
}
