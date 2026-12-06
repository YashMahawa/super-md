package dev.supermd.studio

import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test

class LinkPeekTest {
    @Test fun findsTheLinkUnderTheCaretColumn() {
        val line = "See [[Waves#Phase|phase]] and [notes](physics/optics.md) or https://example.com/a."
        assertEquals("Waves#Phase", linkTargetAt(line, 6))
        assertEquals("physics/optics.md", linkTargetAt(line, line.indexOf("notes") + 2))
        assertEquals("https://example.com/a.", linkTargetAt(line, line.indexOf("example")))
        assertNull(linkTargetAt(line, 0))
        assertNull(linkTargetAt(line, line.indexOf(" and ") + 2))
    }

    @Test fun picturesAreNotLinks() {
        assertNull(linkTargetAt("![[diagram.png]]", 4))
        assertNull(linkTargetAt("![plot](plot.png)", 4))
        assertEquals("a.md", linkTargetAt("[x](<a.md>)", 1))
        assertEquals("b.md", linkTargetAt("[x](b.md \"Title\")", 2))
    }

    @Test fun excerptSkipsFrontMatterAndStopsAtLimits() {
        val note = "---\ntitle: X\n---\n\n# Title\n\nFirst paragraph.\n" + (1..40).joinToString("\n") { "line $it" }
        val excerpt = linkPeekExcerpt(note, "", maxLines = 5)
        assertEquals("# Title\n\nFirst paragraph.\nline 1\nline 2", excerpt)
    }

    @Test fun excerptOfAHeadingEndsAtTheNextSiblingHeading() {
        val note = "# A\n\nintro\n\n## Phase\n\nphase text\n\n### Detail\n\ndetail\n\n## Next\n\nother"
        val anchor = { markdown: String, fragment: String -> markdown.indexOf("## " + fragment.replaceFirstChar { it.uppercase() }).takeIf { it >= 0 } }
        assertEquals("## Phase\n\nphase text\n\n### Detail\n\ndetail", linkPeekExcerpt(note, "phase", anchor = anchor))
    }

    @Test fun headingsInsideCodeFencesDoNotEndTheSection() {
        val note = "## Run\n\n```sh\n## not a heading\n```\nafter\n## Next"
        assertEquals("## Run\n\n```sh\n## not a heading\n```\nafter", linkPeekExcerpt(note, "run", anchor = { _, _ -> 0 }))
    }
}
