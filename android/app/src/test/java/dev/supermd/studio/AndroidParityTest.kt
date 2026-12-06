package dev.supermd.studio

import org.json.JSONObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner

@RunWith(RobolectricTestRunner::class)
class AndroidParityTest {
    @Test fun wordCountsMatchGtkWhitespaceAndUnicodeRules() {
        assertEquals(NoteStatistics(4, 15), noteStatistics("漢字\u00a0X Ⅳ\r\n😀 -- abc-"))
        assertEquals(0, noteStatistics("🌕 ---").minutes)
        assertEquals(2, noteStatistics("word ".repeat(201)).minutes)
    }

    @Test fun paletteMatchesPrefixesAndSubsequences() {
        val prefix = requireNotNull(paletteMatch("note", "Notebook", null))
        val subsequence = requireNotNull(paletteMatch("note", "North terminal", null))
        assertTrue(prefix > subsequence)
        assertTrue(paletteMatch("book other", "Notebook", "Other") != null)
        assertNull(paletteMatch("apple", "Notebook", null))
    }

    @Test fun pdfAccentKeepsDarkColorsAndDeepensLightColors() {
        val unchanged = JSONObject(themedPdfOptions("""{"themed":true,"fontSize":11}""", 0xff204060.toInt()))
        assertEquals("#204060", unchanged.getString("themeAccent"))
        assertEquals(11, unchanged.getInt("fontSize"))
        val adjusted = JSONObject(themedPdfOptions("{}", 0xffffffff.toInt()))
        assertEquals("#737373", adjusted.getString("themeAccent"))
    }

    @Test fun stepCardsDecodeSharedMarkdownWithoutFlattening() {
        val json = JSONObject("""{"title":"Deck","intro":"Intro","steps":[{"label":"A","body":"![GIF](a.gif)"}]}""")
        assertEquals(StepDeck("Deck", "Intro", listOf(DeckStep("A", "![GIF](a.gif)"))), decodeStepDeck(json))
        assertNull(decodeStepDeck(JSONObject("""{"title":"","intro":"","steps":[]}""")))
    }

    @Test fun splitReaderFollowsTheBlockContainingTheSourceOffset() {
        val items = listOf(0, 18, 46).map { offset ->
            ReadItem.Single(NativeReadBlock("paragraph", 0, 0, 0, emptyList(), source = offset))
        }
        assertEquals(0, itemIndexForOffset(items, 17))
        assertEquals(1, itemIndexForOffset(items, 18))
        assertEquals(1, itemIndexForOffset(items, 45))
        assertEquals(2, itemIndexForOffset(items, 71))
    }

    @Test fun obsidianAcceptsAWellFormedNamespacedSvg() {
        requireSafeSvg("""<svg:svg xmlns:svg="http://www.w3.org/2000/svg"><svg:rect width="4" height="4"/></svg:svg>""".toByteArray())
    }
}
