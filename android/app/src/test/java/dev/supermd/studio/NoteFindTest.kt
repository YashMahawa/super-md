package dev.supermd.studio

import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test

class NoteFindTest {
    private fun starts(text: String, query: String, case: Boolean = false, word: Boolean = false, regex: Boolean = false) =
        findMatches(text, findPattern(query, case, word, regex)).map { it.first }

    @Test fun ignoresCaseByDefault() = assertEquals(listOf(0, 9), starts("Fourier, fourier", "fourier"))
    @Test fun matchCase() = assertEquals(listOf(9), starts("Fourier, fourier", "fourier", case = true))
    @Test fun wholeWord() = assertEquals(listOf(5), starts("sine sin sinh", "sin", word = true))
    @Test fun literalByDefault() = assertEquals(listOf(4), starts("a.b a+b", "a+b"))
    @Test fun regexAndGroups() {
        val pattern = findPattern("x_(\\d)", false, false, true)!!
        assertEquals(listOf(0, 4), findMatches("x_1 x_2", pattern).map { it.first })
        assertEquals("x^{1}", replacementFor("x_1", pattern, "x^{$1}", regex = true))
    }
    @Test fun unfinishedRegexMatchesNothing() = assertNull(findPattern("(", false, false, true))
}
