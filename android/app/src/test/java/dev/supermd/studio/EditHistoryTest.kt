package dev.supermd.studio

import org.junit.Assert.assertEquals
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
}
