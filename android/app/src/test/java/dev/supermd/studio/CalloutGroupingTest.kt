package dev.supermd.studio

import org.junit.Assert.assertEquals
import org.junit.Test

class CalloutGroupingTest {
    private fun b(callout: String? = null, end: Boolean = false, quote: Int = 1) =
        NativeReadBlock("paragraph", 0, quote, 0, emptyList(), callout = callout, calloutEnd = end)

    @Test fun adjacentCalloutsAreSeparateBoxes() {
        val items = readItems(listOf(b(quote = 0), b("answer"), b(end = true), b("tip"), b(end = true), b("note", end = true)))
        assertEquals(4, items.size)
        assertEquals(listOf(2, 2, 1), items.drop(1).map { (it as ReadItem.Quote).blocks.size })
        assertEquals(listOf("answer", "tip", "note"), items.drop(1).map { (it as ReadItem.Quote).callout })
    }
}
