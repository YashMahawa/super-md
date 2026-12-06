package dev.supermd.studio

import org.junit.Assert.assertArrayEquals
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test

class ReadParityTest {
    @Test fun frontMatterBecomesFields() {
        val note = "---\ntitle: \"Steps showcase\"\ntags: [dsa, steps]\naliases:\n  - QS\n  - Quick sort\ncourse: EEL2010\n---\n\n# Body"
        assertEquals(listOf(
            NoteProperty("title", listOf("Steps showcase"), false),
            NoteProperty("tags", listOf("dsa", "steps"), true),
            NoteProperty("aliases", listOf("QS", "Quick sort"), true),
            NoteProperty("course", listOf("EEL2010"), false),
        ), noteProperties(note))
        assertNull(noteProperties("# No front matter\n---\n"))
        assertNull(noteProperties("---\nunterminated: yes\n"))
    }

    @Test fun tableColumnsFitBeforeScrolling() {
        // Fits on one line: the last column takes the rest.
        assertArrayEquals(intArrayOf(100, 200), tableColumnWidths(intArrayOf(100, 150), intArrayOf(50, 60), 300))
        // Too wide: wide columns give up room down to their narrowest.
        val squeezed = tableColumnWidths(intArrayOf(200, 400, 600), intArrayOf(150, 100, 150), 700)
        assertEquals(700, squeezed.sum())
        assert(squeezed.indices.all { squeezed[it] in intArrayOf(150, 100, 150)[it]..intArrayOf(200, 400, 600)[it] })
        // Even the narrowest is too wide: it scrolls at the narrowest widths.
        assertArrayEquals(intArrayOf(150, 100, 150), tableColumnWidths(intArrayOf(200, 400, 600), intArrayOf(150, 100, 150), 300))
    }
}
