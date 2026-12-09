package dev.supermd.studio

import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.toArgb
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import kotlin.math.abs

/** Expected values come from Google's Material Color Utilities (materialyoucolor 3.0.4). */
class SeedColorTest {
    @Test fun hctOfMatchesMaterialColorUtilities() {
        listOf(
            0xff386aaf.toInt() to Triple(261.3541, 46.1648, 44.5808),
            0xffffeb3b.toInt() to Triple(104.008, 62.2655, 92.1283),
            0xff00ff00.toInt() to Triple(142.1399, 108.4101, 87.737),
            0xffb3261e.toInt() to Triple(25.9819, 76.3276, 39.6875),
        ).forEach { (argb, expected) ->
            val hct = Hct.of(argb)
            assertEquals(expected.first, hct.hue, 0.01); assertEquals(expected.second, hct.chroma, 0.01); assertEquals(expected.third, hct.tone, 0.01)
        }
        assertEquals(0.0, Hct.of(0xff000000.toInt()).tone, 0.001)
        assertEquals(100.0, Hct.of(0xffffffff.toInt()).tone, 0.001)
    }

    @Test fun solverMatchesMaterialColorUtilitiesInAndOutOfGamut() {
        listOf(
            Triple(261.354, 36.0, 40.0) to 0xff3f5f90, Triple(100.0, 120.0, 50.0) to 0xff897700, Triple(140.0, 90.0, 90.0) to 0xff7bff50,
            Triple(25.0, 84.0, 40.0) to 0xffba1a1a, Triple(300.0, 200.0, 10.0) to 0xff23005c, Triple(60.0, 30.0, 97.0) to 0xfffff4ef,
        ).forEach { (hct, expected) -> assertEquals("$hct", "%08x".format(expected.toInt()), "%08x".format(Hct.solve(hct.first, hct.second, hct.third))) }
    }

    @Test fun tonalSpotSeedReproducesBuiltInAccentTables() {
        // Blue's seed at TonalSpot's primary chroma and tone gives the shipped table, role for role.
        val seed = Hct(261.3540605949303, 36.0, 40.0)
        for (dark in listOf(false, true)) {
            // Secondary and tertiary follow Linux b57cb50f (Vibrant turn, chroma 20/28) and three
            // surface containers carry the 2025 chroma lift, so those roles differ from the old table.
            val changed = (5..12).toSet() + setOf(31, 32, 34) + (40..47)
            rolesOf(seedScheme(seed, dark)).zip(rolesOf(manualAccent("blue", dark))).forEachIndexed { index, (got, want) ->
                if (index in changed) return@forEachIndexed
                val a = got.toArgb(); val b = want.toArgb()
                val off = listOf(16, 8, 0).maxOf { abs((a shr it and 255) - (b shr it and 255)) }
                assertTrue("dark=$dark role $index ${"%08x".format(a)} != ${"%08x".format(b)}", off <= 1)
            }
        }
    }

    @Test fun everySeedKeepsTextAtFourAndAHalfToOne() {
        val problems = ArrayList<String>()
        for (hue in 0 until 360 step 30) for (chroma in listOf(0.0, 20.0, 60.0, 120.0)) for (tone in listOf(0.0, 5.0, 40.0, 70.0, 95.0, 100.0)) for (dark in listOf(false, true)) {
            val seed = Hct.solve(hue.toDouble(), chroma, tone)
            val s = seedColors(seed, dark)
            fun check(name: String, fg: Color, bg: Color) { if (contrast(fg, bg) < 4.5f) problems += "${seedHex(seed)} dark=$dark $name ${contrast(fg, bg)}" }
            listOf(s.surface, s.surfaceContainerLow, s.surfaceContainerHigh, s.surfaceContainerHighest).forEach { bg ->
                check("primary", s.primary, bg); check("onSurface", s.onSurface, bg); check("onSurfaceVariant", s.onSurfaceVariant, bg)
            }
            check("onPrimary", s.onPrimary, s.primary)
            check("onPrimaryContainer", s.onPrimaryContainer, s.primaryContainer)
            check("onSecondaryContainer", s.onSecondaryContainer, s.secondaryContainer)
        }
        assertTrue(problems.take(20).joinToString("\n"), problems.isEmpty())
    }

    @Test fun seedAccentsAreSixDigitHexOnly() {
        assertEquals(0xff386aaf.toInt(), seedOf("#386aaf"))
        assertEquals("#386aaf", seedHex(0xff386aaf.toInt()))
        assertNull(seedOf("blue")); assertNull(seedOf("#386aa")); assertNull(seedOf("#38zaaf")); assertNull(seedOf("system"))
        SUGGESTED_SEEDS.forEach { assertEquals(it, seedHex(seedOf(it)!!)) }
    }
}
