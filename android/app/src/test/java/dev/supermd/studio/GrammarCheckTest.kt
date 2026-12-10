package dev.supermd.studio

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class GrammarCheckTest {
    private fun flagged(text: String) = GrammarCheck.issues(text).map { text.substring(it.start, it.end) to it.fix }

    @Test fun repeatedWordsAndArticlesAreFlagged() {
        assertEquals(listOf("the the" to "the", "a" to "an", "An" to "A"), flagged("Read the the note. Take a apple. An useful hint."))
    }

    @Test fun soundNotSpellingDecidesTheArticle() {
        assertEquals(emptyList<Pair<String, String>>(), flagged("an hour, a one-off, a user, an idea, a house"))
    }

    @Test fun codeMathsLinksAndFrontMatterAreSkipped() {
        val text = "---\ntitle: the the\n---\n`a apple` \$a apple\$ [x](a/apple) and and\n```\nthe the\n```\n"
        assertEquals(listOf("and and" to "and"), flagged(text))
    }

    @Test fun lineBreaksAndPunctuationEndARepeat() {
        assertEquals(emptyList<Pair<String, String>>(), flagged("that, that\nthat"))
    }

    @Test fun frontMatterLanguageDecides() {
        assertFalse(GrammarCheck.english("---\nlang: hi\n---\nbody", "en"))
        assertTrue(GrammarCheck.english("---\nlang: [hi, en]\n---\nbody", "fr"))
        assertTrue(GrammarCheck.english("no front matter", "en"))
    }
}
