package dev.supermd.studio
import androidx.compose.material3.lightColorScheme
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.luminance
import org.junit.Assert.*
import org.junit.Test
class StudyPaletteTest {
    @Test fun manualAccentsReplaceEveryOemRoleInBothModes() {
        for(dark in listOf(false,true)) for(name in listOf("red","blue","green","violet","rose","amber")) {
            val first=accentColors(lightColorScheme(primary=Color.Red,secondary=Color.Green),name,dark)
            val second=accentColors(lightColorScheme(primary=Color.Yellow,secondary=Color.Magenta),name,dark)
            assertEquals(first.toString(),second.toString())
            for(pair in listOf(first.onPrimary to first.primary,first.onSecondary to first.secondary,first.onTertiary to first.tertiary,first.onPrimaryContainer to first.primaryContainer,first.onSecondaryContainer to first.secondaryContainer,first.onTertiaryContainer to first.tertiaryContainer,first.onSurface to first.surface,first.onSurface to first.surfaceContainerHigh)) assertTrue("$name dark=$dark contrast",contrast(pair.first,pair.second)>=4.5f)
        }
    }
    @Test fun lightPagesAreTonalSpotNeutralNotTintedPaper() {
        // As Linux 76af796a: surfaces are TonalSpot's near-neutral tones with the
        // 2025 container lift (low x1.25, container x1.4, high x1.5).
        val seed=Hct(250.0,36.0,40.0)
        val light=seedScheme(seed,false)
        assertEquals(Color(Hct.solve(250.0,6.0,98.0)),light.surface)
        assertEquals(Color(Hct.solve(250.0,7.5,96.0)),light.surfaceContainerLow)
        assertEquals(Color(Hct.solve(250.0,6.0*1.4,94.0)),light.surfaceContainer)
        assertEquals(Color(Hct.solve(250.0,9.0,92.0)),light.surfaceContainerHigh)
        assertEquals(Color(Hct.solve(250.0,6.0,90.0)),light.surfaceContainerHighest)
        assertEquals(Color(Hct.solve(250.0,36.0,90.0)),light.primaryContainer)
        assertEquals(Color(Hct.solve(268.0,20.0,90.0)),light.secondaryContainer)
        assertEquals(Color(Hct.solve(310.0,28.0,40.0)),light.tertiary)
        val dark=seedScheme(seed,true)
        assertEquals(Color(Hct.solve(250.0,6.0,6.0)),dark.surface)
        assertEquals(Color(Hct.solve(250.0,9.0,17.0)),dark.surfaceContainerHigh)
        for(name in NAMED_SEEDS.keys) {
            val s=accentColors(lightColorScheme(),name,false)
            assertTrue("$name page stays near white",s.surface.luminance()>.9f)
            assertTrue(contrast(s.onSurface,s.surface)>=4.5f)
        }
        assertEquals(15f,StudioState().size)
        assertEquals("Manrope",StudioState().font)
        assertTrue(StudioState().pdf.contains("Manrope"))
    }
    @Test fun secondaryTurnFollowsVibrantBands() {
        assertEquals(18.0,secondaryTurn(0.0),0.0); assertEquals(18.0,secondaryTurn(250.0),0.0); assertEquals(15.0,secondaryTurn(251.0),0.0)
        assertEquals(12.0,secondaryTurn(359.9),0.0); assertEquals(18.0,secondaryTurn(360.0),0.0)
    }
    @Test fun presetColorsAndOutlineHierarchyAreDeterministic() {
        val base=lightColorScheme()
        assertEquals(base,accentColors(base,"system",false))
        assertNotEquals(accentColors(base,"blue",false).primary,accentColors(base,"rose",false).primary)
        val entries=listOf(OutlineHeading("a","Root",2,0),OutlineHeading("b","Child",3,10),OutlineHeading("c","Nested",4,20),OutlineHeading("d","Root2",2,30))
        assertEquals(listOf("a","d"),outlineRows(entries,emptySet()).map{it.heading.id})
        assertEquals(listOf("a","b","d"),outlineRows(entries,setOf("a")).map{it.heading.id})
        assertEquals(listOf(0,1,2,0),outlineRows(entries,setOf("a","b")).map{it.depth})
    }
}
