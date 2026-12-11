package dev.supermd.studio

import android.content.Context
import android.view.KeyEvent
import dev.agichaos.reze.R

/**
 * What a tab's entry in the tab row (wide) or the open-notes menu (phone)
 * marks beside its name. An unresolved change on disk outranks unsaved
 * edits: it is the one that needs a decision before autosave resumes.
 */
internal enum class TabBadge { NONE, UNSAVED, CONFLICT }

internal fun tabBadge(note: Note, conflictedTabIds: Set<String>): TabBadge = when {
    note.id in conflictedTabIds -> TabBadge.CONFLICT
    note.dirty -> TabBadge.UNSAVED
    else -> TabBadge.NONE
}

/** The state TalkBack reads for a tab, or null for a saved one. */
internal fun tabBadgeDescription(context: Context, badge: TabBadge): String? = when (badge) {
    TabBadge.CONFLICT -> context.getString(R.string.tab_conflict)
    TabBadge.UNSAVED -> context.getString(R.string.unsaved_changes)
    TabBadge.NONE -> null
}

/** Open tabs other than the active one whose file changed on disk and is not resolved yet. */
internal fun backgroundConflictCount(tabs: List<Note>, activeId: String, conflictedTabIds: Set<String>): Int =
    tabs.count { it.id != activeId && it.id in conflictedTabIds }

/**
 * Ctrl+Z undoes, Ctrl+Shift+Z and Ctrl+Y redo (Cmd on a Mac keyboard), in
 * the editor's own history. Returns null for any other key. The platform's
 * TextView undo is not used: the editor's text is replaced from the model
 * (loading, restyling, reloads) and that history does not survive it.
 */
internal fun editorHistoryShortcut(keyCode: Int, isCtrlPressed: Boolean, isShiftPressed: Boolean, isAltPressed: Boolean, isMetaPressed: Boolean): Boolean? {
    if (!(isCtrlPressed || isMetaPressed) || isAltPressed) return null
    return when (keyCode) {
        KeyEvent.KEYCODE_Z -> isShiftPressed
        KeyEvent.KEYCODE_Y -> if (isShiftPressed) null else true
        else -> null
    }
}
