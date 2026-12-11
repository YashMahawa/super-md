package dev.supermd.studio

import androidx.compose.ui.text.style.TextAlign
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner

/** Raw HTML in Read: the JSON fields from `rich_presentation_html` and `<details>` folding. */
@RunWith(RobolectricTestRunner::class)
class HtmlReadTest {
    private fun b(text: String, details: NativeDetails? = null) =
        NativeReadBlock("paragraph", 0, 0, 0, listOf(NativeReadRun(text, "text", 0, null)), details = details)

    private fun texts(blocks: List<NativeReadBlock>) = blocks.map { it.plainText }

    @Test fun closedSectionsHideTheirBodyUntilToggled() {
        val blocks = listOf(b("More", NativeDetails(false, 1)), b("Hidden"), b("Shown", NativeDetails(true, 1)), b("Visible"), b("After"))
        val folded = foldDetails(blocks, emptySet())
        assertEquals(listOf("More", "Shown", "Visible", "After"), texts(folded))
        assertEquals(listOf(0 to false, 1 to true), folded.filter { it.summary >= 0 }.map { it.summary to it.summaryOpen })
        val toggled = foldDetails(blocks, setOf(0, 1))
        assertEquals(listOf("More", "Hidden", "Shown", "After"), texts(toggled))
    }

    @Test fun nestedSectionsHideWithTheirParentAndKeepTheirNumbers() {
        val blocks = listOf(b("Outer", NativeDetails(false, 4)), b("A"), b("Inner", NativeDetails(true, 1)), b("B"), b("C"),
            b("Last", NativeDetails(false, 1)), b("D"))
        assertEquals(listOf("Outer", "Last"), texts(foldDetails(blocks, emptySet())))
        // The third section is still number 2 though the second was hidden.
        assertEquals(2, foldDetails(blocks, emptySet()).last().summary)
        assertEquals(listOf("Outer", "A", "Inner", "B", "C", "Last"), texts(foldDetails(blocks, setOf(0))))
        assertEquals(listOf("Outer", "A", "Inner", "C", "Last", "D"), texts(foldDetails(blocks, setOf(0, 1, 2))))
    }

    @Test fun plainNotesPassThroughUnchanged() {
        val blocks = listOf(b("One"), b("Two"))
        assertEquals(blocks, foldDetails(blocks, setOf(0)))
    }

    @Test fun alignmentMapsToComposeTextAlign() {
        assertEquals(TextAlign.Center, textAlignFor("center"))
        assertEquals(TextAlign.End, textAlignFor("end"))
        assertEquals(TextAlign.Unspecified, textAlignFor("start"))
    }

    @Test fun htmlFieldsDecodeFromTheCoreJson() {
        val json = """[
            {"kind":"paragraph","level":0,"quoteDepth":0,"listDepth":0,"language":"","align":"center",
             "imageSizes":[{"run":0,"width":120},{"run":2,"height":40}],
             "runs":[{"text":"Logo","kind":"image","marks":0,"target":"logo.png","link":"https://x.org"},
                     {"text":"2","kind":"text","marks":16},{"text":"","kind":"image","marks":0,"target":"b.svg"}]},
            {"kind":"paragraph","level":0,"quoteDepth":0,"listDepth":0,"language":"","details":{"open":true,"body":2},
             "runs":[{"text":"More","kind":"text","marks":0}]},
            {"kind":"paragraph","level":0,"quoteDepth":0,"listDepth":0,"language":"","runs":[]}
        ]"""
        val blocks = decodeNativeDocument(json)
        assertEquals("center", blocks[0].align)
        assertEquals(NativeImageSize(120, null), blocks[0].imageSizes[0])
        assertEquals(80f, blocks[0].imageSizes[2]!!.widthFor(2f))
        assertEquals("https://x.org", blocks[0].runs[0].link)
        assertEquals(16, blocks[0].runs[1].marks)
        assertEquals(NativeDetails(true, 2), blocks[1].details)
        assertEquals("start", blocks[2].align)
        assertNull(blocks[2].details)
        assertEquals(emptyMap<Int, NativeImageSize>(), blocks[2].imageSizes)
    }
}
