package dev.supermd.studio

import org.junit.Assert.assertEquals
import org.junit.Test

class HangingPrefixTest {
    private fun prefix(line: String) = MarkdownEditing.hangingPrefix(line, 0, line.length)
    @Test fun bullets() { assertEquals(2, prefix("- item text")); assertEquals(4, prefix("  * nested")) }
    @Test fun numbered() = assertEquals(4, prefix("12. step"))
    @Test fun tasks() = assertEquals(6, prefix("- [x] done"))
    @Test fun quotesAndNesting() = assertEquals(4, prefix("> - quoted item"))
    @Test fun indentedProse() = assertEquals(4, prefix("    indented"))
    @Test fun plainAndBare() { assertEquals(0, prefix("plain text")); assertEquals(0, prefix("- ")); assertEquals(0, prefix("")) }
    @Test fun notEmphasis() = assertEquals(0, prefix("*bold* start"))
}
