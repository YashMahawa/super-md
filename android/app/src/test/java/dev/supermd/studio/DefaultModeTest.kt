package dev.supermd.studio

import org.junit.Assert.assertEquals
import org.junit.Test

class DefaultModeTest {
    @Test fun notesOpenInReadUntilAModeIsChosen() {
        // As Linux: Read is the mode for newly opened notes on a first run.
        assertEquals("reader", StudioState().mode)
    }

    @Test fun firstRunFollowsTheSystemThemeInRezeRed() {
        assertEquals("system", StudioState().theme)
        assertEquals("system", StudioState().fullscreenTheme)
        assertEquals("red", StudioState().accent)
    }
}
