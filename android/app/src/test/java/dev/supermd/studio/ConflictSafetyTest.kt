package dev.supermd.studio

import android.app.Application
import android.net.Uri
import android.os.Looper
import android.view.KeyEvent
import androidx.lifecycle.ViewModel
import androidx.lifecycle.ViewModelProvider
import androidx.lifecycle.ViewModelStore
import java.io.File
import java.nio.file.Files
import java.time.Duration
import java.util.UUID
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment
import org.robolectric.Shadows.shadowOf
import org.robolectric.annotation.Config

/**
 * A note changed on disk while it has unsaved edits: the app never reloads
 * over those edits silently, keeps a copy of whatever it replaces, shows a
 * notice that can be hidden and brought back, and marks the tab.
 */
@RunWith(RobolectricTestRunner::class)
@Config(sdk = [35])
class ConflictSafetyTest {
    private fun await(timeoutMs: Long = 5_000, condition: () -> Boolean) {
        val deadline = System.currentTimeMillis() + timeoutMs
        val looper = shadowOf(Looper.getMainLooper())
        while (System.currentTimeMillis() < deadline && !condition()) {
            looper.idleFor(Duration.ofMillis(40)); Thread.sleep(10)
        }
        looper.idleFor(Duration.ofMillis(40)); assertTrue("Timed out waiting for condition", condition())
    }

    /** Lets the main looper and IO run for [millis] with nothing expected to change. */
    private fun settle(millis: Long) {
        val looper = shadowOf(Looper.getMainLooper())
        val deadline = System.currentTimeMillis() + millis
        while (System.currentTimeMillis() < deadline) { looper.idleFor(Duration.ofMillis(100)); Thread.sleep(20) }
    }

    private fun withModel(autosave: Boolean = false, block: (Application, File, StudioViewModel) -> Unit) {
        val app = RuntimeEnvironment.getApplication()
        val temp = Files.createTempDirectory("conflict-safety-test").toFile()
        val key = "conflict-safety-${UUID.randomUUID()}"
        val store = ViewModelStore()
        val factory = object : ViewModelProvider.Factory {
            @Suppress("UNCHECKED_CAST")
            override fun <T : ViewModel> create(modelClass: Class<T>): T = StudioViewModel(app, workspaceKey = key) as T
        }
        val model = ViewModelProvider(store, factory)[StudioViewModel::class.java].apply { reading(autosave = autosave) }
        try {
            block(app, temp, model)
        } finally {
            store.clear()
            File(app.filesDir, "workspaces/$key.json").deleteRecursively()
            File(app.filesDir, "workspaces/$key").deleteRecursively()
            temp.deleteRecursively()
        }
    }

    private fun open(model: StudioViewModel, file: File): String {
        model.open(Uri.fromFile(file))
        await { model.state.value.active.uri == Uri.fromFile(file).toString() }
        return model.state.value.active.id
    }

    @Test fun dirtyTabChangedOnDiskIsNeverReloadedAndAutosaveStaysPaused() = withModel(autosave = true) { _, temp, model ->
        val file = File(temp, "Essay.md").apply { writeText("# Disk v1\n") }
        val id = open(model, file)
        model.edit(id, "# My unsaved paragraph\n")
        // Another app saves first, before autosave writes the edit.
        file.writeText("# Someone else's v2\n")
        model.refreshExternal(immediate = true)
        await { id in model.state.value.conflictedTabIds }

        val state = model.state.value
        assertEquals("# My unsaved paragraph\n", state.active.content)
        assertTrue(state.active.dirty)
        assertTrue(state.activeConflictBannerVisible)

        // Repeated refreshes and further typing still never touch either side.
        model.edit(id, "# My unsaved paragraph\n\nMore.\n")
        repeat(3) { model.refreshExternal(immediate = true) }
        settle(1_500)
        assertEquals("# My unsaved paragraph\n\nMore.\n", model.state.value.active.content)
        assertEquals("# Someone else's v2\n", file.readText())
        assertTrue(id in model.state.value.conflictedTabIds)
    }

    @Test fun cleanTabStillReloadsSilently() = withModel { _, temp, model ->
        val file = File(temp, "Clean.md").apply { writeText("# v1\n") }
        val id = open(model, file)
        file.writeText("# v2\n")
        model.refreshExternal(immediate = true)
        await { model.state.value.active.content == "# v2\n" }
        assertFalse(id in model.state.value.conflictedTabIds)
        assertNull(model.state.value.recoveryNotice)
        assertTrue(model.state.value.closedTabs.isEmpty())
    }

    @Test fun conflictNoticeHidesWithoutResolvingAndReturnsForANewConflict() = withModel { _, temp, model ->
        val file = File(temp, "Notes.md").apply { writeText("# v1\n") }
        val id = open(model, file)
        model.edit(id, "# mine\n")
        file.writeText("# theirs\n")
        model.refreshExternal(immediate = true)
        await { model.state.value.activeConflicted }

        model.hideConflictBanner(id)
        assertFalse(model.state.value.activeConflictBannerVisible)
        assertTrue("hiding keeps the conflict (autosave paused)", model.state.value.activeConflicted)
        model.showConflictBanner(id)
        assertTrue(model.state.value.activeConflictBannerVisible)

        // Hidden, then resolved: a later conflict on the same tab shows the notice again.
        model.hideConflictBanner(id)
        model.saveManual(noteId = id, forceOverwrite = true)
        await { !model.state.value.activeConflicted && file.readText() == "# mine\n" }
        assertTrue(model.state.value.hiddenConflictBannerIds.isEmpty())
        model.edit(id, "# mine again\n")
        file.writeText("# theirs again\n")
        model.refreshExternal(immediate = true)
        await { model.state.value.activeConflicted }
        assertTrue(model.state.value.activeConflictBannerVisible)
    }

    @Test fun reloadFromDiskKeepsTheDraftAndRestoreBringsItBack() = withModel { _, temp, model ->
        val file = File(temp, "Plan.md").apply { writeText("# v1\n") }
        val id = open(model, file)
        model.edit(id, "# Hours of unsaved work\n")
        file.writeText("# Disk v2\n")
        model.refreshExternal(immediate = true)
        await { model.state.value.activeConflicted }

        val job = model.reloadFromDisk(id)
        await { job.isCompleted && model.state.value.active.content == "# Disk v2\n" }
        val notice = model.state.value.recoveryNotice
        assertNotNull("a replaced draft is announced", notice)
        assertTrue(notice!!.message.contains("Recovered Plan.md"))

        model.reopen(notice.closedId)
        await { model.state.value.active.name == "Recovered Plan.md" }
        assertEquals("# Hours of unsaved work\n", model.state.value.active.content)
        assertTrue(model.state.value.active.dirty)
        model.dismissRecoveryNotice(notice.token)
        assertNull(model.state.value.recoveryNotice)
    }

    @Test fun keepMineKeepsTheDiskVersionBeforeOverwriting() = withModel { _, temp, model ->
        val file = File(temp, "Report.md").apply { writeText("# v1\n") }
        val id = open(model, file)
        model.edit(id, "# My version\n")
        file.writeText("# Colleague's version\n")
        model.refreshExternal(immediate = true)
        await { model.state.value.activeConflicted }

        model.saveManual(noteId = id, forceOverwrite = true)
        await { !model.state.value.activeConflicted && file.readText() == "# My version\n" }
        val notice = model.state.value.recoveryNotice
        assertNotNull("an overwritten disk version is announced", notice)
        val kept = model.state.value.closedTabs.first { it.id == notice!!.closedId }
        assertEquals("Disk version of Report.md", kept.name)
        assertTrue(notice!!.message.contains("Disk version of Report.md"))

        model.reopen(notice.closedId)
        await { model.state.value.active.name == "Disk version of Report.md" }
        assertEquals("# Colleague's version\n", model.state.value.active.content)
        assertNull("the kept copy is a draft, never tied to the file", model.state.value.active.uri)
    }

    @Test fun keepMineSkipsTheCopyWhenTheDiskAlreadyMatches() = withModel { _, temp, model ->
        val file = File(temp, "Same.md").apply { writeText("# v1\n") }
        val id = open(model, file)
        model.edit(id, "# same\n")
        file.writeText("# other\n")
        model.refreshExternal(immediate = true)
        await { model.state.value.activeConflicted }
        file.writeText("# same\n")
        model.saveManual(noteId = id, forceOverwrite = true)
        await { !model.state.value.activeConflicted }
        assertNull(model.state.value.recoveryNotice)
        assertTrue(model.state.value.closedTabs.isEmpty())
    }

    @Test fun tabBadgeMarksConflictsAboveUnsavedEditsWithSpokenState() {
        val app = RuntimeEnvironment.getApplication()
        val saved = Note(id = "a", name = "a.md", content = "x", saved = "x")
        val unsaved = Note(id = "b", name = "b.md", content = "y", saved = "x")
        val conflicted = Note(id = "c", name = "c.md", content = "z", saved = "x")
        val conflicts = setOf("c")
        assertEquals(TabBadge.NONE, tabBadge(saved, conflicts))
        assertEquals(TabBadge.UNSAVED, tabBadge(unsaved, conflicts))
        assertEquals(TabBadge.CONFLICT, tabBadge(conflicted, conflicts))
        assertEquals(TabBadge.CONFLICT, tabBadge(saved.copy(id = "c"), conflicts))
        assertNull(tabBadgeDescription(app, TabBadge.NONE))
        assertEquals("Unsaved changes", tabBadgeDescription(app, TabBadge.UNSAVED))
        assertEquals("Changed on disk, unresolved", tabBadgeDescription(app, TabBadge.CONFLICT))

        val tabs = listOf(saved, unsaved, conflicted)
        assertEquals(1, backgroundConflictCount(tabs, activeId = "a", conflictedTabIds = conflicts))
        assertEquals("the active tab's conflict is the notice, not a background badge", 0, backgroundConflictCount(tabs, activeId = "c", conflictedTabIds = conflicts))
    }

    @Test fun hardwareUndoAndRedoKeysMapToTheEditorHistory() {
        fun map(key: Int, ctrl: Boolean = true, shift: Boolean = false, alt: Boolean = false, meta: Boolean = false) =
            editorHistoryShortcut(key, ctrl, shift, alt, meta)
        assertEquals(false, map(KeyEvent.KEYCODE_Z))
        assertEquals(true, map(KeyEvent.KEYCODE_Z, shift = true))
        assertEquals(true, map(KeyEvent.KEYCODE_Y))
        assertEquals(false, map(KeyEvent.KEYCODE_Z, ctrl = false, meta = true))
        assertNull(map(KeyEvent.KEYCODE_Z, ctrl = false))
        assertNull(map(KeyEvent.KEYCODE_Z, alt = true))
        assertNull(map(KeyEvent.KEYCODE_Y, shift = true))
        assertNull(map(KeyEvent.KEYCODE_S))
    }

    @Test fun ctrlZDuringAConflictReachesTheNoteHistoryNotTheNotice() {
        val activity = org.robolectric.Robolectric.buildActivity(MainActivity::class.java)
        // The activity's shortcut router is what the editor's key listener
        // and the window both call; the notice's buttons never see Ctrl+Z.
        val calls = mutableListOf<Boolean>()
        val instance = activity.get()
        instance.editorHistory = { redo -> calls += redo; true }
        fun press(key: Int, meta: Int) = instance.handleShortcut(KeyEvent(0, 0, KeyEvent.ACTION_DOWN, key, 0, meta))
        assertTrue(press(KeyEvent.KEYCODE_Z, KeyEvent.META_CTRL_ON))
        assertTrue(press(KeyEvent.KEYCODE_Z, KeyEvent.META_CTRL_ON or KeyEvent.META_SHIFT_ON))
        assertTrue(press(KeyEvent.KEYCODE_Y, KeyEvent.META_CTRL_ON))
        assertEquals(listOf(false, true, true), calls)
        // No editor to take it (Read mode, a dialog): the key is left alone.
        instance.editorHistory = { false }
        assertFalse(press(KeyEvent.KEYCODE_Z, KeyEvent.META_CTRL_ON))
    }
}
