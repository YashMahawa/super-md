package dev.supermd.studio

import androidx.compose.ui.graphics.Color
import org.json.JSONObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import java.io.File

@RunWith(RobolectricTestRunner::class)
class ThemeSwatchesTest {
    private val repo = generateSequence(File("").absoluteFile) { it.parentFile }.first { File(it, "public/palettes").isDirectory }

    @Test fun everyPaletteSwatchHasADocumentWithASeedAndBothVariants() {
        val palettes = SWATCHES.filter { it.kind == SwatchKind.Multi }
        assertTrue(palettes.isNotEmpty())
        for (swatch in palettes) {
            val doc = JSONObject(File(repo, "public/palettes/${swatch.id}.json").readText())
            assertNotNull(swatch.id, seedOf(doc.getString("seed")))
            for (mode in listOf("light", "dark")) {
                val colors = doc.getJSONObject("variants").getJSONObject(mode).getJSONObject("colors")
                listOf("primary", "heading", "surface-high").forEach { assertTrue("${swatch.id} $mode $it", colors.has(it)) }
            }
            assertEquals(seedOf(doc.getString("seed")), namedSeed(themeAccent(doc, "system")))
        }
        assertTrue(isPalette("lazy-sunday")); assertTrue(!isPalette("blue")); assertTrue(!isPalette("#386aaf"))
    }

    @Test fun patternsFollowTheWebEditionsBounds() {
        val dots = patternOf(JSONObject("""{"pattern":"dots","color":"#7255a5","opacity":0.9,"spacing":4}"""))!!
        assertEquals("dots", dots.kind); assertEquals(0.25f, dots.opacity); assertEquals(12f, dots.spacing)
        assertEquals(Color(0xff7255a5), dots.color)
        val paws = patternOf(JSONObject("""{"pattern":"paws","color":"#123456","spacing":20,"size":64}"""))!!
        assertEquals(16f, paws.size)
        assertNull(patternOf(JSONObject("""{"pattern":"none","color":"#123456"}""")))
        assertNull(patternOf(JSONObject("""{"pattern":"grid","color":"url(x)"}""")))
        assertNull(patternOf(null))
    }

    @Test fun aThemeDocumentsAccentWinsOverTheSetting() {
        assertEquals("violet", themeAccent(JSONObject("""{"accent":"violet"}"""), "blue"))
        assertEquals("#1d5f94", themeAccent(JSONObject("""{"seed":"#1d5f94"}"""), "blue"))
        assertEquals("blue", themeAccent(JSONObject("{}"), "blue"))
        assertEquals("blue", themeAccent(null, "blue"))
    }
}
