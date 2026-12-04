package dev.supermd.studio

import androidx.compose.material3.ColorScheme
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.runtime.snapshots.Snapshot
import androidx.compose.ui.test.junit4.v2.createComposeRule
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNotEquals
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [35])
class SchemeFadeTest {
    @get:Rule val composeRule = createComposeRule()

    private fun run(motion: Boolean): List<ColorScheme> {
        var accent by mutableStateOf("#386aaf")
        var seen: ColorScheme? = null
        composeRule.setContent {
            val target = remember(accent) { seedColors(seedOf(accent)!!, false) }
            seen = fadedScheme(target, accent, dark = false, motion = motion)
        }
        composeRule.waitForIdle()
        composeRule.mainClock.autoAdvance = false
        val frames = mutableListOf(seen!!)
        accent = "#a34569"
        Snapshot.sendApplyNotifications()
        repeat(40) { composeRule.mainClock.advanceTimeBy(16); frames += seen!! }
        return frames
    }

    @Test fun accentChangeBlendsFromTheOldColoursWithoutAFlash() {
        val blue = seedColors(seedOf("#386aaf")!!, false).primary
        val rose = seedColors(seedOf("#a34569")!!, false).primary
        val frames = run(motion = true).map { it.primary }
        assertEquals(blue, frames.first())
        // The first frames after the change are still near blue, never already rose.
        assertNotEquals(rose, frames[1])
        val between = frames.filter { it != blue && it != rose }
        assertTrue("expected in-between colours, got ${frames.distinct().size} distinct", between.size >= 5)
        assertEquals(rose, frames.last())
    }

    @Test fun reducedMotionSwitchesInOneStep() {
        val frames = run(motion = false).map { it.primary }
        val rose = seedColors(seedOf("#a34569")!!, false).primary
        assertEquals(rose, frames[1])
        assertTrue(frames.drop(1).all { it == rose })
    }
}
