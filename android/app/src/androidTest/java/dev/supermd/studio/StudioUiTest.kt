package dev.supermd.studio

import android.view.View
import android.view.ViewGroup
import androidx.activity.compose.setContent
import androidx.compose.runtime.mutableStateOf
import androidx.compose.ui.test.*
import androidx.compose.ui.test.junit4.createAndroidComposeRule
import androidx.compose.ui.graphics.asAndroidBitmap
import androidx.compose.ui.graphics.toArgb
import org.junit.Assert.*
import org.junit.After
import org.junit.Rule
import org.junit.Test
import java.util.concurrent.atomic.AtomicReference
import kotlin.math.abs

class StudioUiTest {
    @get:Rule val compose = createAndroidComposeRule<MainActivity>()
    private var temporaryNoteState: StudioState? = null
    private var temporaryRestorePosition: Boolean? = null
    private var temporaryImeSetting: Int? = null
    private fun setShowImeWithHardware(enabled: Boolean) {
        if (temporaryImeSetting == null) {
            temporaryImeSetting = android.provider.Settings.Secure.getInt(compose.activity.contentResolver, "show_ime_with_hard_keyboard", 0)
        }
        shellOutput("settings put secure show_ime_with_hard_keyboard ${if (enabled) 1 else 0}")
        compose.waitUntil(3_000) {
            android.provider.Settings.Secure.getInt(compose.activity.contentResolver, "show_ime_with_hard_keyboard", 0) == if (enabled) 1 else 0
        }
    }
    @After fun restoreTemporaryNoteAndRecovery() {
        try {
            val before = temporaryNoteState ?: return
            val model = androidx.lifecycle.ViewModelProvider(compose.activity)[StudioViewModel::class.java]
            // The real app persists recovery between instrumentation methods. A
            // temporary gesture/repair fixture must not replace the welcome note
            // used by the existing end-to-end rendering/Python/PDF checks.
            compose.runOnIdle {
                model.edit(before.active.id, before.active.content)
                model.mode(before.mode)
                model.zoom(before.normalZoom)
                model.centerLock(before.centerLock)
                model.typewriterScroll(before.typewriterScroll)
                model.flush()
                assertEquals(before.active.content, model.state.value.active.content)
            }
            val snapshot = java.io.File(compose.activity.filesDir,
                if (model.workspaceKey == "main") "workspace.json" else "workspaces/${model.workspaceKey}.json")
            compose.waitUntil(5000) {
                runCatching {
                    val notes = org.json.JSONObject(snapshot.readText()).getJSONArray("tabs")
                    (0 until notes.length()).any { index ->
                        val note = notes.getJSONObject(index)
                        note.getString("id") == before.active.id && note.getString("content") == before.active.content
                    }
                }.getOrDefault(false)
            }
        } finally {
            val hadImeOverride = temporaryImeSetting != null
            temporaryImeSetting?.let { previous ->
                runCatching { shellOutput("settings put secure show_ime_with_hard_keyboard $previous") }
                temporaryImeSetting = null
            }
            runCatching {
                val decor = compose.activity.window.decorView
                compose.activity.runOnUiThread {
                    val imm = compose.activity.getSystemService(android.content.Context.INPUT_METHOD_SERVICE) as android.view.inputmethod.InputMethodManager
                    imm.hideSoftInputFromWindow(decor.windowToken, 0)
                }
                if (hadImeOverride || imeVisible()) {
                    compose.waitUntil(5_000) { !imeVisible() }
                }
            }
            temporaryRestorePosition?.let { previous ->
                val model = androidx.lifecycle.ViewModelProvider(compose.activity)[StudioViewModel::class.java]
                compose.runOnIdle { model.restorePosition(previous) }
            }
            temporaryRestorePosition = null
            temporaryNoteState = null
        }
    }
    private fun imeVisible(): Boolean {
        val decor = compose.activity.window.decorView
        val platformInsets = decor.rootWindowInsets ?: return false
        return androidx.core.view.WindowInsetsCompat.toWindowInsetsCompat(platformInsets)
            .isVisible(androidx.core.view.WindowInsetsCompat.Type.ime())
    }
    private fun awaitActivityPresenterReady(requireNoIme: Boolean = false) {
        compose.waitForIdle()
        val instrument = androidx.test.platform.app.InstrumentationRegistry.getInstrumentation()
        compose.waitUntil(10_000) {
            val ready = java.util.concurrent.atomic.AtomicBoolean(false)
            instrument.runOnMainSync {
                val activity = compose.activity
                val decor = activity.window.decorView
                val resumed = androidx.test.runner.lifecycle.ActivityLifecycleMonitorRegistry.getInstance()
                    .getActivitiesInStage(androidx.test.runner.lifecycle.Stage.RESUMED).any { it === activity }
                ready.set(
                    resumed &&
                        activity.hasWindowFocus() &&
                        decor.isAttachedToWindow &&
                        decor.isShown &&
                        decor.width > 0 &&
                        decor.height > 0 &&
                        (!requireNoIme || !imeVisible()),
                )
            }
            ready.get()
        }
        val committed = java.util.concurrent.CountDownLatch(1)
        instrument.runOnMainSync {
            val decor = compose.activity.window.decorView
            decor.viewTreeObserver.registerFrameCommitCallback { committed.countDown() }
            decor.postInvalidateOnAnimation()
        }
        committed.await(3, java.util.concurrent.TimeUnit.SECONDS)
    }
    private fun shellOutput(command: String): String {
        val descriptor = androidx.test.platform.app.InstrumentationRegistry.getInstrumentation().uiAutomation.executeShellCommand(command)
        return android.os.ParcelFileDescriptor.AutoCloseInputStream(descriptor).use { String(it.readBytes()) }
    }
    private fun welcome() {
        repeat(2) { if (compose.onAllNodesWithText("Continue").fetchSemanticsNodes().isNotEmpty()) compose.onNodeWithText("Continue").performClick() }
        compose.onAllNodesWithText("Explore the sample").fetchSemanticsNodes().firstOrNull()?.let { compose.onNodeWithText("Explore the sample").performClick() }
        // First-use-only Welcome is product behavior. Tests that exercise the
        // sample must provide their own fixture on subsequent Activity starts.
        val model=androidx.lifecycle.ViewModelProvider(compose.activity)[StudioViewModel::class.java]
        compose.runOnIdle {if(model.state.value.active.content.isBlank())model.edit(model.state.value.active.id,sample)}
        // Native controls intentionally stay disabled until reader_ready; test
        // setup must await that bridge handshake rather than race first render.
        compose.waitUntil(15_000) {
            compose.onAllNodes(hasContentDescription("Export") and isEnabled()).fetchSemanticsNodes().isNotEmpty()
        }
    }
    @Test fun settingsUseDistinctCategoryPagesAndBackReturnsToSectionHome() {
        welcome()
        val model=androidx.lifecycle.ViewModelProvider(compose.activity)[StudioViewModel::class.java]
        val originalTheme=model.state.value.theme
        val originalStartup=model.state.value.startup
        try {
            compose.onNodeWithContentDescription("More actions").performClick()
            compose.onNodeWithText("Settings").performClick()
            compose.onNodeWithText("Appearance").performClick()
            compose.onNodeWithText("Workspace theme").assertExists()
            compose.onAllNodesWithText("On startup").assertCountEquals(0)
            compose.onAllNodesWithText("Dark").onFirst().performClick()
            compose.runOnIdle { assertEquals("dark",model.state.value.theme) }
            compose.onNodeWithContentDescription("Back").performClick()
            compose.onNodeWithText("Settings").assertExists()
            compose.onAllNodesWithText("Workspace theme").assertCountEquals(0)
            compose.onNodeWithText("Files & startup").performClick()
            compose.onNodeWithText("On startup").assertExists()
            compose.onAllNodesWithText("Workspace theme").assertCountEquals(0)
            compose.onNodeWithText("New blank note").performClick()
            compose.runOnIdle { assertEquals("new",model.state.value.startup) }
            compose.onNodeWithContentDescription("Back").performClick()
            compose.onNodeWithText("Appearance").assertExists()
            compose.onAllNodesWithText("On startup").assertCountEquals(0)
            compose.onNodeWithContentDescription("Back").performClick()
        } finally {
            compose.runOnIdle { model.appearance(theme=originalTheme);model.readingPreference("startup",originalStartup) }
        }
    }
    @Test fun longPressReordersNativeTabsAndKeepsTheActiveDraft() {
        val first = Note(name = "First.md", content = "First unsaved draft")
        val second = Note(name = "Second.smd", content = "Second unsaved draft", assetDirectory = "images")
        val notes = mutableStateOf(listOf(first, second))
        compose.runOnIdle {
            compose.activity.setContent { androidx.compose.material3.MaterialTheme {
                NoteTabs(notes.value, second.id, true, {}, {}, { id, index -> notes.value = reorderedNotes(notes.value, id, index) }, {})
            } }
        }
        compose.waitForIdle()
        val start = compose.onNodeWithText("• Second.smd").fetchSemanticsNode().boundsInRoot.center
        val end = compose.onNodeWithText("• First.md").fetchSemanticsNode().boundsInRoot.center
        compose.onRoot().performTouchInput {
            down(start); advanceEventTime(650); moveTo(start); moveTo(end, delayMillis = 350); up()
        }
        compose.waitUntil(5000) { notes.value.first().id == second.id }
        assertSame(second, notes.value.first())
        assertEquals("Second unsaved draft", notes.value.first().content)
        assertEquals("images", notes.value.first().assetDirectory)
    }
    @Test fun newWindowHasIndependentTaskAndDraftRecovery() {
        welcome()
        val first = androidx.lifecycle.ViewModelProvider(compose.activity)[StudioViewModel::class.java]
        val initial = first.state.value.active.id
        val original = first.state.value.active.content
        compose.runOnIdle { first.edit(initial, "First window remains intact"); compose.activity.newWindow() }
        var other: MainActivity? = null
        try {
            compose.waitUntil(10_000) {
                androidx.test.platform.app.InstrumentationRegistry.getInstrumentation().runOnMainSync {
                    other = androidx.test.runner.lifecycle.ActivityLifecycleMonitorRegistry.getInstance().getActivitiesInStage(androidx.test.runner.lifecycle.Stage.RESUMED).filterIsInstance<MainActivity>().firstOrNull { it !== compose.activity }
                }
                other != null
            }
            val second = androidx.lifecycle.ViewModelProvider(other!!)[StudioViewModel::class.java]
            assertNotEquals(compose.activity.taskId, other!!.taskId)
            assertNotEquals(first.workspaceKey, second.workspaceKey)
            androidx.test.platform.app.InstrumentationRegistry.getInstrumentation().runOnMainSync {
                second.edit(second.state.value.active.id, "Second window draft")
                first.flush(); second.flush()
            }
            val files = compose.activity.filesDir
            val recovery = java.io.File(files, "workspaces/${second.workspaceKey}.json")
            compose.waitUntil(5000) { recovery.isFile && recovery.readText().contains("Second window draft") && java.io.File(files, "workspace.json").readText().contains("First window remains intact") }
            assertEquals("First window remains intact", first.state.value.active.content)
            assertEquals("Second window draft", second.state.value.active.content)
        } finally {
            androidx.test.platform.app.InstrumentationRegistry.getInstrumentation().runOnMainSync {
                first.edit(initial, original)
                first.flush()
                other?.let { if (!it.isFinishing && !it.isDestroyed) it.finishAndRemoveTask() }
            }
            val mainRecovery = java.io.File(compose.activity.filesDir, "workspace.json")
            compose.waitUntil(5000) {
                runCatching {
                    val notes = org.json.JSONObject(mainRecovery.readText()).getJSONArray("tabs")
                    (0 until notes.length()).any { index ->
                        val note = notes.getJSONObject(index)
                        note.getString("id") == initial && note.getString("content") == original
                    }
                }.getOrDefault(false)
            }
            awaitActivityPresenterReady()
        }
    }
    @Test fun nativeShareSwitchingKeepsUnicodeNamesMimesAndFileHeaders() {
        welcome()
        val model=androidx.lifecycle.ViewModelProvider(compose.activity)[StudioViewModel::class.java]
        temporaryNoteState=model.state.value
        val id=model.state.value.active.id
        val originalName=model.state.value.active.name
        val noteName="Révision 📚 — [draft] + 50%.md"
        val content="# Unicode share\n\nRésumé λ, emoji 📚, punctuation [x] + 50%.\n"
        val intents=mutableListOf<android.content.Intent>()
        val previousShareReady=model.shareReady
        try {
            compose.runOnIdle { model.rename(id,noteName) }
            compose.waitUntil(5_000) { model.state.value.tabs.find { it.id==id }?.name==noteName }
            compose.runOnIdle { model.edit(id,content);model.shareReady={intents.add(it)} }
            compose.waitUntil(5_000) { model.state.value.tabs.find { it.id==id }?.content==content }
            val formats=listOf("md","smd","pdf","md")
            for(format in formats) {
                compose.runOnIdle { assertTrue("Could not prepare $format share",model.prepareShare(format)) }
                when(format) {
                    "md" -> kotlinx.coroutines.runBlocking { model.shareMarkdown(model.state.value.active.id, content, org.json.JSONObject(), false) }
                    "smd" -> kotlinx.coroutines.runBlocking { model.writePortable(id,content,org.json.JSONObject(),save=false,originalContent=content) }
                    "pdf" -> kotlinx.coroutines.runBlocking { model.export(content,model.state.value.pdf,org.json.JSONObject()) }
                }
                val intent=intents.last()
                val expected=ExportFilename.suggestedName(noteName,NativeExportFormat.fromShareFormat(format))
                assertEquals(expected,intent.clipData?.description?.label?.toString())
                assertEquals(NativeExportFormat.fromShareFormat(format).mimeType,intent.type)
                assertTrue(intent.flags and android.content.Intent.FLAG_GRANT_READ_URI_PERMISSION!=0)
                val uri=intent.getParcelableExtra<android.net.Uri>(android.content.Intent.EXTRA_STREAM)!!
                val bytes=compose.activity.contentResolver.openInputStream(uri)!!.use { it.readBytes() }
                when(format) {
                    "md" -> assertEquals(content,String(bytes,Charsets.UTF_8))
                    "smd" -> {
                        assertTrue("Portable SMD must use the gzip wire header", bytes.size >= 2 &&
                            bytes[0] == 0x1f.toByte() && bytes[1] == 0x8b.toByte())
                        assertEquals(content, MediaStorage(compose.activity).portableMarkdown(
                            java.io.ByteArrayInputStream(bytes)))
                    }
                    "pdf" -> assertTrue(bytes.copyOfRange(0,5).contentEquals("%PDF-".toByteArray(Charsets.US_ASCII)))
                }
            }
            assertEquals(formats.size,intents.size)
        } finally {
            compose.runOnIdle { model.rename(id,originalName);model.shareReady=previousShareReady }
            compose.waitUntil(5_000) { model.state.value.tabs.find { it.id==id }?.name==originalName }
        }
    }
    @Test fun openWithRegistrationCoversOpaqueProvidersAndAllNoteExtensions() {
        val manager=compose.activity.packageManager
        fun registered(uri:String,mime:String?) {
            val intent=android.content.Intent(android.content.Intent.ACTION_VIEW).apply {
                setDataAndType(android.net.Uri.parse(uri),mime)
                addCategory(android.content.Intent.CATEGORY_DEFAULT)
            }
            assertTrue("Super MD must resolve $uri ($mime)",manager.queryIntentActivities(intent,android.content.pm.PackageManager.MATCH_DEFAULT_ONLY).any {it.activityInfo.packageName==compose.activity.packageName})
        }
        for(mime in listOf("text/plain","text/markdown","text/x-markdown","application/vnd.supermd.smd","application/vnd.supermd.fmd","application/octet-stream"))registered("content://com.android.providers.downloads.documents/document/123",mime)
        for(extension in listOf("md","txt","smd","fmd"))registered("file:///storage/emulated/0/Download/Study.$extension",null)
    }
}
