package dev.supermd.studio

import android.os.SystemClock

/** One replacement: [length] characters at [at] become [text]. */
internal class TextChange(val at: Int, val length: Int, val text: String)

/**
 * Undo history for one note, shared by Live and Source so switching modes
 * keeps it. Edits are kept as the replaced span (common prefix and suffix
 * removed), not snapshots, so a long note costs only what changed; typing
 * or a run of Backspace or Delete within a second on one line joins into
 * one step. Held by the view model, so it outlives Activity recreation.
 */
internal class EditHistory(private var current: String) {
    private class Step(val at: Int, val before: String, val after: String, val time: Long)
    private val undo = ArrayDeque<Step>()
    private val redo = ArrayDeque<Step>()

    /** Records the note's new text; a no-op when it is what undo or redo just made. */
    fun record(next: String) {
        if (next == current) return
        val limit = minOf(current.length, next.length)
        var start = 0
        while (start < limit && current[start] == next[start]) start++
        var tail = 0
        while (tail < limit - start && current[current.length - 1 - tail] == next[next.length - 1 - tail]) tail++
        val step = Step(start, current.substring(start, current.length - tail), next.substring(start, next.length - tail), SystemClock.uptimeMillis())
        current = next
        redo.clear()
        val last = undo.lastOrNull()
        val recent = last != null && step.time - last.time < 1_000
        val merged = when {
            last == null || !recent -> null
            // Typing on: one more insertion right after the last.
            step.before.isEmpty() && last.at + last.after.length == step.at && '\n' !in step.after ->
                Step(last.at, last.before, last.after + step.after, step.time)
            // A Backspace burst: one more deletion just before the last.
            step.after.isEmpty() && last.after.isEmpty() && step.at + step.before.length == last.at && '\n' !in step.before ->
                Step(step.at, step.before + last.before, "", step.time)
            // A Delete burst: one more deletion at the same place.
            step.after.isEmpty() && last.after.isEmpty() && step.at == last.at && '\n' !in step.before ->
                Step(last.at, last.before + step.before, "", step.time)
            else -> null
        }
        if (merged != null) {
            undo.removeLast()
            undo.addLast(merged)
        } else undo.addLast(step)
        while (undo.size > 300) undo.removeFirst()
    }

    /** Whether there is a step to undo (or text not yet recorded, which undo records first). */
    fun canUndo(now: String? = null): Boolean = undo.isNotEmpty() || (now != null && now != current)

    /** Whether there is a step to redo for the text [now] shows. */
    fun canRedo(now: String? = null): Boolean = redo.isNotEmpty() && (now == null || now == current)

    /** The change that undoes the last step of [now] (the editor's text). */
    fun undo(now: String): TextChange? {
        record(now)
        val step = undo.removeLastOrNull() ?: return null
        redo.addLast(step)
        current = current.replaceRange(step.at, step.at + step.after.length, step.before)
        return TextChange(step.at, step.after.length, step.before)
    }

    fun redo(now: String): TextChange? {
        if (now != current) return null
        val step = redo.removeLastOrNull() ?: return null
        undo.addLast(step)
        current = current.replaceRange(step.at, step.at + step.before.length, step.after)
        return TextChange(step.at, step.before.length, step.after)
    }
}
