package dev.supermd.studio

import org.junit.Assert.assertEquals
import org.junit.Test

class SourceOutlineTest {
    @Test fun listsAtxAndSetextHeadingsOutsideCodeAndFrontMatter() {
        val markdown = "---\ntitle: x\n# not a heading\n---\n# Intro **bold**\n\ntext\n```\n# code\n```\nSetext\n===\n\n## [Link](a.md) ##\nSub\n---\n> # quoted\n### مرحبا بالعالم\n#### 日本語の見出し\n"
        val headings = sourceHeadings(markdown)
        assertEquals(listOf("Intro bold", "Setext", "Link", "Sub", "مرحبا بالعالم", "日本語の見出し"), headings.map { it.title })
        assertEquals(listOf(1, 1, 2, 2, 3, 4), headings.map { it.level })
        headings.forEach { heading ->
            val line = markdown.substring(heading.offset).substringBefore('\n')
            assert(line.contains(heading.title.take(3)) || line.contains("Link")) { "offset of ${heading.title} points at '$line'" }
        }
    }

    @Test fun emptyAndUnterminatedFencesAreSafe() {
        assertEquals(emptyList<SourceHeading>(), sourceHeadings(""))
        assertEquals(emptyList<SourceHeading>(), sourceHeadings("```\n# inside\n"))
        assertEquals(listOf("A"), sourceHeadings("# A\r\n#\r\n").map { it.title })
    }
}
