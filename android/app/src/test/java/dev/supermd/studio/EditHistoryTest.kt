package dev.supermd.studio

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Assert.assertNull
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner

@RunWith(RobolectricTestRunner::class)
class EditHistoryTest {
    private fun TextChange.applyTo(text: String) = text.replaceRange(at, at + length, this.text)

    @Test
    fun typingJoinsIntoOneStepAndRedoRestoresIt() {
        val history = EditHistory("ab")
        history.record("aXb")
        history.record("aXYb")
        val undone = history.undo("aXYb")!!.applyTo("aXYb")
        assertEquals("ab", undone)
        assertEquals("aXYb", history.redo(undone)!!.applyTo(undone))
    }

    @Test
    fun anEditMadeElsewhereIsUndoneFirst() {
        val history = EditHistory("one")
        history.record("one two")
        // The note changed without passing through the editor (a reload).
        val change = history.undo("zero one two")!!
        assertEquals("one two", change.applyTo("zero one two"))
    }

    @Test
    fun newEditsDropRedoAndEmptyHistoryIsSafe() {
        val history = EditHistory("x")
        assertNull(history.undo("x"))
        history.record("x\ny")
        history.undo("x\ny")
        history.record("xz")
        assertNull(history.redo("xz"))
    }

    @Test
    fun aBackspaceBurstIsOneStep() {
        val history = EditHistory("hello world")
        listOf("hello worl", "hello wor", "hello wo", "hello w").forEach(history::record)
        val undone = history.undo("hello w")!!.applyTo("hello w")
        assertEquals("hello world", undone)
        assertFalse(history.canUndo(undone))
    }

    @Test
    fun aDeleteBurstIsOneStepButALineJoinIsItsOwn() {
        val history = EditHistory("ab\ncdef")
        listOf("ab\ndef", "ab\nef", "abef").forEach(history::record)
        val joined = history.undo("abef")!!.applyTo("abef")
        assertEquals("ab\nef", joined)
        assertEquals("ab\ncdef", history.undo(joined)!!.applyTo(joined))
    }

    @Test
    fun undoAndRedoAvailabilityFollowTheStacks() {
        val history = EditHistory("x")
        assertFalse(history.canUndo("x"))
        assertFalse(history.canRedo("x"))
        // Text not yet recorded can still be undone.
        assertTrue(history.canUndo("xy"))
        history.record("xy")
        assertTrue(history.canUndo("xy"))
        val undone = history.undo("xy")!!.applyTo("xy")
        assertTrue(history.canRedo(undone))
        assertFalse(history.canRedo("other"))
        // Replaying the step reports the same text again: a no-op that keeps redo.
        history.record(undone)
        assertTrue(history.canRedo(undone))
    }
}
