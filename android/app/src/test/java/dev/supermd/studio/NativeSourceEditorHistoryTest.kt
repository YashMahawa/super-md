package dev.supermd.studio

import org.robolectric.RuntimeEnvironment
import org.junit.Assert.assertEquals
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner

@RunWith(RobolectricTestRunner::class)
class NativeSourceEditorHistoryTest {
    @Test
    fun undoReplayIsReportedOnceAndKeepsRedo() {
        val edits = mutableListOf<String>()
        val editor = NativeSourceEditor(RuntimeEnvironment.getApplication()) { edits += it }
        val history = EditHistory("")
        editor.setText("(")
        history.record(edits.last())
        editor.text!!.insert(1, ")")
        history.record(edits.last())
        assertEquals("()", edits.last())
        edits.clear()
        // Typing "(" then ")" is one step: undoing it and redoing it replay
        // exactly that step, reported once each, and redo survives the undo.
        editor.apply(history.undo(editor.text.toString())!!)
        assertEquals(listOf(""), edits)
        history.record(edits.last())
        editor.apply(history.redo(editor.text.toString())!!)
        assertEquals(listOf("", "()"), edits)
        assertEquals("()", editor.text.toString())
        assertEquals(2, editor.selectionStart)
    }
}
