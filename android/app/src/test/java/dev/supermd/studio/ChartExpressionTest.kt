package dev.supermd.studio

import org.junit.Assert.assertEquals
import org.junit.Assert.assertThrows
import org.junit.Assert.assertTrue
import org.junit.Test

class ChartExpressionTest {
    private fun eval(source: String, vararg scope: Pair<String, Double>) = compileChartExpression(source)(scope.toMap())

    @Test
    fun matchesTheDesktopGrammar() {
        assertEquals(2.0, eval("a * Math.sin(x)", "a" to 2.0, "x" to Math.PI / 2), 1e-12)
        assertEquals(512.0, eval("2^3^2"), 0.0)
        assertEquals(-4.0, eval("-2**2"), 0.0)
        assertEquals(7.0, eval("1 + 2 * 3"), 0.0)
        assertEquals(3.0, eval("max(1, min(5, 3), -2)"), 0.0)
        assertEquals(Math.PI, eval("Math.PI"), 0.0)
        assertTrue(eval("y").isNaN())
    }

    @Test
    fun rejectsAnythingButMaths() {
        assertThrows(IllegalArgumentException::class.java) { compileChartExpression("alert(1)") }
        assertThrows(IllegalArgumentException::class.java) { compileChartExpression("x; y") }
        assertThrows(IllegalArgumentException::class.java) { compileChartExpression("(1 + 2") }
    }
}
