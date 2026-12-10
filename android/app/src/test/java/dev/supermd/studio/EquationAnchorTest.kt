package dev.supermd.studio

import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test

class EquationAnchorTest {
    private fun block(vararg runs: NativeReadRun) =
        NativeReadBlock("paragraph", 0, 0, 0, runs.toList())

    @Test
    fun refLinksFindTheLabelledEquation() {
        val items = listOf(
            ReadItem.Single(block(NativeReadRun("See ", "text", 0, null), NativeReadRun("(1)", "text", 0, "#eq-euler"))),
            ReadItem.Single(block(NativeReadRun("e^{i\\pi}+1=0", "displayMath", 0, null, tag = "(1)", anchors = listOf("eq-euler")))),
        )
        assertEquals(1, equationItem("eq-euler", items))
        assertNull(equationItem("eq-missing", items))
    }
}
