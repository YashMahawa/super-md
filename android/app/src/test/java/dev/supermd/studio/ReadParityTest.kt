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
}
