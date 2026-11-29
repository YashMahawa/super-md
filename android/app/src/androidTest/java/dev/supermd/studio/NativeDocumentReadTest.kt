package dev.supermd.studio

import android.content.Intent
import android.os.SystemClock
import android.view.View
import android.view.ViewGroup
import android.view.accessibility.AccessibilityNodeInfo
import android.webkit.WebView
import androidx.lifecycle.ViewModelProvider
import androidx.test.core.app.ActivityScenario
import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.platform.app.InstrumentationRegistry
import org.junit.Assert.assertTrue
import org.junit.Assert.assertEquals
import org.junit.Test
import org.junit.runner.RunWith
import java.util.UUID

@RunWith(AndroidJUnit4::class)
class NativeDocumentReadTest {
    @Test
    fun readAndSourceShareTheNoteWithoutTheCompatibilityView() {
        val instrumentation = InstrumentationRegistry.getInstrumentation()
        val context = instrumentation.targetContext
        val preferences = context.getSharedPreferences("studio", 0)
        val previousWelcome = preferences.all["welcomed"] as? Boolean
        val workspace = UUID.randomUUID().toString()
        val intent = Intent(context, MainActivity::class.java).putExtra("workspace", workspace)
        preferences.edit().putBoolean("welcomed", true).commit()
        try {
            ActivityScenario.launch<MainActivity>(intent).use { scenario ->
                val heading = "Native reader 🧪"
                val body = "This paragraph has bold text."
                val accessibility = instrumentation.uiAutomation

                await("The compatibility reader never mounted") {
                    var hasWeb = false
                    scenario.onActivity { hasWeb = hasWebView(it.window.decorView) }
                    hasWeb
                }
                scenario.onActivity { activity ->
                    val model = ViewModelProvider(activity)[StudioViewModel::class.java]
                    activity.intent.putExtra("supermd.nativeRead", true)
                    model.mode("reader")
                }
                await("Switching to Compose retained the compatibility reader") {
                    var native = false
                    scenario.onActivity {
                        val model = ViewModelProvider(it)[StudioViewModel::class.java]
                        native = model.state.value.mode == "reader" && !hasWebView(it.window.decorView)
                    }
                    native
                }
                scenario.onActivity { activity ->
                    val model = ViewModelProvider(activity)[StudioViewModel::class.java]
                    model.edit(model.state.value.active.id, "# $heading\n\nThis paragraph has **bold** text.\n")
                }
                try {
                    await("The rendered heading and paragraph were not visible") {
                        val visible = visibleText(accessibility.rootInActiveWindow)
                        heading in visible && body in visible
                    }
                } catch (failure: AssertionError) {
                    throw AssertionError("Visible Android text: ${visibleText(accessibility.rootInActiveWindow)}", failure)
                }
                scenario.onActivity { assertTrue(!hasWebView(it.window.decorView)) }
                scenario.onActivity { activity ->
                    val model = ViewModelProvider(activity)[StudioViewModel::class.java]
                    activity.intent.putExtra("supermd.nativeSource", true)
                    model.mode("editor")
                }
                val editedBody = "This document has bold text."
                await("The native Source editor did not mount") {
                    var mounted = false
                    scenario.onActivity { mounted = sourceEditor(it.window.decorView) != null }
                    mounted
                }
                scenario.onActivity { activity ->
                    val model = ViewModelProvider(activity)[StudioViewModel::class.java]
                    val source = checkNotNull(sourceEditor(activity.window.decorView))
                    assertTrue(!hasWebView(activity.window.decorView))
                    assertTrue(source.find("paragraph", 1))
                    assertTrue(source.replaceMatch("paragraph", "document"))
                    assertTrue(model.state.value.active.content.contains("This document has **bold** text."))
                    assertTrue(source.onTextContextMenuItem(android.R.id.undo))
                    assertTrue(model.state.value.active.content.contains("This paragraph has **bold** text."))
                    assertTrue(source.onTextContextMenuItem(android.R.id.redo))
                    assertEquals(source.text.toString(), model.state.value.active.content)
                    model.mode("reader")
                }
                await("Read did not display the edit from Source") {
                    editedBody in visibleText(accessibility.rootInActiveWindow)
                }
            }
        } finally {
            val editor = preferences.edit()
            if (previousWelcome == null) editor.remove("welcomed") else editor.putBoolean("welcomed", previousWelcome)
            editor.commit()
        }
    }

    private fun await(message: String, ready: () -> Boolean) {
        val deadline = SystemClock.uptimeMillis() + 25_000
        while (SystemClock.uptimeMillis() < deadline) {
            if (ready()) return
            SystemClock.sleep(100)
        }
        assertTrue(message, ready())
    }

    private fun hasWebView(view: View): Boolean =
        view is WebView || view is ViewGroup && (0 until view.childCount).any { hasWebView(view.getChildAt(it)) }

    private fun sourceEditor(view: View): NativeSourceEditor? = when (view) {
        is NativeSourceEditor -> view
        is ViewGroup -> (0 until view.childCount).firstNotNullOfOrNull { sourceEditor(view.getChildAt(it)) }
        else -> null
    }

    private fun visibleText(root: AccessibilityNodeInfo?): Set<String> = buildSet {
        fun visit(node: AccessibilityNodeInfo) {
            if (node.isVisibleToUser) node.text?.let { add(it.toString()) }
            for (index in 0 until node.childCount) node.getChild(index)?.let(::visit)
        }
        root?.let(::visit)
    }
}
