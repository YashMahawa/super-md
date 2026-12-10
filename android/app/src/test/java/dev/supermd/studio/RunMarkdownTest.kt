package dev.supermd.studio

import org.junit.Assert.assertEquals
import org.junit.Test

class RunMarkdownTest {
    @Test
    fun tableCellsCopyAsTheirMarkdownSource() {
        val cell = listOf(
            NativeReadRun("Power ", "text", 1, null),
            NativeReadRun("P_c(1+m^2/2)", "math", 0, null),
            NativeReadRun(" via ", "text", 0, null),
            NativeReadRun("rms()", "code", 0, null),
            NativeReadRun("docs", "text", 2, "https://example.org"),
        )
        assertEquals(
            "**Power **\$P_c(1+m^2/2)\$ via `rms()`[*docs*](https://example.org)",
            cell.joinToString("") { runMarkdown(it) },
        )
    }
}
