@file:OptIn(androidx.compose.material3.ExperimentalMaterial3Api::class, androidx.compose.material3.ExperimentalMaterial3ExpressiveApi::class)
package dev.supermd.studio

import dev.agichaos.reze.R
import dev.agichaos.reze.BuildConfig

import android.os.Build
import android.os.Bundle
import android.content.Intent
import android.view.WindowManager
import androidx.activity.ComponentActivity
import androidx.activity.viewModels
import androidx.activity.compose.BackHandler
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.enableEdgeToEdge
import androidx.activity.result.contract.ActivityResultContracts
import androidx.activity.compose.setContent
import androidx.compose.animation.AnimatedVisibility
import androidx.compose.animation.fadeIn
import androidx.compose.animation.fadeOut
import androidx.compose.animation.scaleIn
import androidx.compose.animation.scaleOut
import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.animation.core.tween
import androidx.compose.animation.core.FiniteAnimationSpec
import androidx.compose.animation.core.snap
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.selection.selectable
import androidx.compose.foundation.selection.selectableGroup
import androidx.compose.foundation.selection.toggleable
import androidx.compose.foundation.gestures.scrollBy
import androidx.compose.foundation.gestures.awaitEachGesture
import androidx.compose.foundation.gestures.awaitFirstDown
import androidx.compose.ui.input.pointer.PointerEventPass
import androidx.compose.ui.input.pointer.PointerInputChange
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.LazyListState
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.rounded.ArrowBack
import androidx.compose.material.icons.automirrored.rounded.MenuBook
import androidx.compose.material.icons.automirrored.rounded.Redo
import androidx.compose.material.icons.automirrored.rounded.Undo
import androidx.compose.material.icons.rounded.*
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.role
import androidx.compose.material3.ToggleButton
import androidx.compose.material3.ButtonGroupDefaults
import androidx.compose.material3.*
import androidx.compose.ui.graphics.compositeOver
import androidx.compose.ui.graphics.luminance
import androidx.compose.runtime.*
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.clipToBounds
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.layout.onSizeChanged
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.selected
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.zIndex
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.toArgb
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.res.pluralStringResource
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.stateDescription
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.input.key.Key
import androidx.compose.ui.input.key.KeyEventType
import androidx.compose.ui.input.key.key
import androidx.compose.ui.input.key.onPreviewKeyEvent
import androidx.compose.ui.input.key.type
import androidx.compose.ui.text.AnnotatedString
import androidx.compose.ui.text.SpanStyle
import androidx.compose.ui.text.buildAnnotatedString
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.text.withStyle
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.compose.ui.viewinterop.AndroidView
import androidx.compose.ui.window.Dialog
import androidx.compose.ui.window.DialogProperties
import androidx.compose.ui.layout.boundsInWindow
import androidx.compose.ui.layout.onGloballyPositioned
import androidx.core.view.WindowCompat
import androidx.core.view.WindowInsetsCompat
import androidx.core.view.WindowInsetsControllerCompat
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import kotlinx.coroutines.launch
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext
import kotlinx.coroutines.flow.first
import org.json.JSONArray
import org.json.JSONObject


internal fun isSystemMotionEnabled(context: android.content.Context): Boolean =
    android.provider.Settings.Global.getFloat(context.contentResolver, android.provider.Settings.Global.ANIMATOR_DURATION_SCALE, 1f) != 0f

class MainActivity : ComponentActivity() {
    override fun attachBaseContext(newBase: android.content.Context) = super.attachBaseContext(AppLanguage.wrap(newBase))
    var openCommandPalette: (() -> Unit)? = null
    var openReaderFind: ((Boolean) -> Unit)? = null
    var stepReaderFind: ((Int) -> Unit)? = null
    var formatDocument: ((String) -> Unit)? = null
    var canFormatEditor: (() -> Boolean)? = null
    /** Undo (false) or redo (true) in the open editor; false when no editor can take it. */
    var editorHistory: ((Boolean) -> Boolean)? = null
    val agentAccessState: AgentAccessState by lazy { AgentAccessState(this) }
    var agentRelayState by mutableStateOf(AgentRelayClient.State.DISCONNECTED)
        private set
    @Volatile private var agentBridgeHandler: ((JSONObject, (Any?, String?) -> Unit) -> Unit)? = null
    @Volatile private var agentUiHandler: ((JSONObject, (Any?, String?) -> Unit) -> Boolean)? = null
    @Volatile private var agentExportHandler: ((JSONObject) -> Unit)? = null
    @androidx.annotation.VisibleForTesting
    internal val agentController = AgentWindowController(this) { agentRelayState = it }
    private var workspaceKey = "main"
    internal val agentWorkspaceKey: String get() = workspaceKey
    @androidx.annotation.VisibleForTesting
    internal var activityResultRegistryOverride by mutableStateOf(defaultActivityResultRegistryOwnerForTest)
    private val model: StudioViewModel by viewModels { object : androidx.lifecycle.ViewModelProvider.Factory {
        @Suppress("UNCHECKED_CAST")
        override fun <T : androidx.lifecycle.ViewModel> create(modelClass: Class<T>): T = StudioViewModel(application, workspaceKey) as T
    } }
    override fun onCreate(savedInstanceState: Bundle?) {
        GuardedIo.bind(this)
        super.onCreate(savedInstanceState)
        workspaceKey = (savedInstanceState?.getString("workspace") ?: intent.getStringExtra("workspace") ?: "main").takeIf { it == "main" || runCatching { java.util.UUID.fromString(it) }.isSuccess } ?: "main"
        enableEdgeToEdge()
        if (Build.VERSION.SDK_INT >= 28) window.attributes = window.attributes.apply { layoutInDisplayCutoutMode = if (Build.VERSION.SDK_INT >= 30) WindowManager.LayoutParams.LAYOUT_IN_DISPLAY_CUTOUT_MODE_ALWAYS else WindowManager.LayoutParams.LAYOUT_IN_DISPLAY_CUTOUT_MODE_SHORT_EDGES }
        // Create this task's workspace before RESUMED/lifecycle consumers can
        // request it. Compose's first frame may otherwise run after onResume.
        val windowModel = model
        setContent {
            val registryOverride = activityResultRegistryOverride
            if (registryOverride != null) {
                CompositionLocalProvider(androidx.activity.compose.LocalActivityResultRegistryOwner provides registryOverride) {
                    Studio(windowModel, this)
                }
            } else {
                Studio(windowModel, this)
            }
        }
        val savedDispatcherSession = savedInstanceState?.getString(OPEN_DISPATCHER_SESSION)
        if (savedInstanceState == null && takePictureIntent(intent)) return
        if (savedDispatcherSession != windowModel.openDispatcherSessionId) {
            handleExternalDocumentIntent(intent, savedInstanceState, initial = true, targetModel = windowModel)
        }
    }
    override fun onTrimMemory(level: Int) {
        super.onTrimMemory(level)
        Pictures.trim(level)
    }
    override fun onNewIntent(intent: Intent) {
        super.onNewIntent(intent)
        setIntent(intent)
        if (takePictureIntent(intent)) return
        handleExternalDocumentIntent(intent, savedInstanceState = null, initial = false, targetModel = model)
    }
    /** A standalone picture to show in the viewer, or pictures shared in to insert at the caret. */
    internal var incomingPicture by mutableStateOf<IncomingPicture?>(null)
    private fun takePictureIntent(incoming: Intent?): Boolean {
        val picture = incomingPictureOf(incoming, contentResolver) ?: return false
        incomingPicture = picture
        return true
    }
    private fun handleExternalDocumentIntent(
        incoming: Intent?,
        savedInstanceState: Bundle?,
        initial: Boolean,
        targetModel: StudioViewModel,
    ) {
        val caller = resolveExternalIntentCaller(incoming, initial)
        ExternalDocumentEntryGuard.dispatchIncomingIntent(this, incoming, savedInstanceState, initial, targetModel, caller)
    }
    private fun resolveExternalIntentCaller(incoming: Intent?, initial: Boolean): ExternalIntentCaller {
        val uri = incoming?.data
        val isOwnShareUri = uri != null &&
            uri.scheme.equals("content", ignoreCase = true) &&
            uri.authority == "${packageName}.share"
        if (Build.VERSION.SDK_INT >= 35) {
            val caller = runCatching { currentCaller }.getOrNull()?.takeIf { it.uid > 0 }
                ?: if (initial) runCatching { initialCaller }.getOrNull()?.takeIf { it.uid > 0 } else null
            if (caller != null) {
                val grantedShare = isOwnShareUri && runCatching {
                    caller.checkContentUriPermission(uri!!, Intent.FLAG_GRANT_READ_URI_PERMISSION) ==
                        android.content.pm.PackageManager.PERMISSION_GRANTED
                }.getOrDefault(false)
                return ExternalIntentCaller(uid = caller.uid, callerGrantedOwnShareUri = grantedShare)
            }
        }
        if (initial && Build.VERSION.SDK_INT >= 34) {
            val launchedUid = runCatching { launchedFromUid }.getOrDefault(-1)
            if (launchedUid > 0) {
                val grantedShare = isOwnShareUri && (
                    launchedUid == android.os.Process.myUid() ||
                        checkUriPermission(uri!!, -1, launchedUid, Intent.FLAG_GRANT_READ_URI_PERMISSION) ==
                            android.content.pm.PackageManager.PERMISSION_GRANTED
                    )
                return ExternalIntentCaller(uid = launchedUid, callerGrantedOwnShareUri = grantedShare)
            }
        }
        return ExternalIntentCaller()
    }
    fun requestOpen(uri: android.net.Uri, relative: String? = null) {
        model.retainDocumentAccess(uri)
        model.requestOpen(uri, relative)
    }
    override fun onStop() { model.flush(); agentController.onStop(); super.onStop() }
    override fun onResume() { super.onResume(); model.refreshMetadata(); model.refreshExternal(); model.reloadCustomTheme(); refreshAgentRelay() }
    internal fun agentConfigForThisWindow(): AgentAccessConfig? = agentController.agentConfigForThisWindow()
    internal fun localAgentTabId(value: String): String? = agentController.localAgentTabId(value)
    internal fun setAgentRequestHandlers(bridge: ((JSONObject, (Any?, String?) -> Unit) -> Unit)?, ui: ((JSONObject, (Any?, String?) -> Unit) -> Boolean)?) { agentBridgeHandler = bridge; agentUiHandler = ui }
    internal fun setAgentUiHandler(handler: ((JSONObject, (Any?, String?) -> Unit) -> Boolean)?) { agentUiHandler = handler }
    internal fun setAgentExportHandler(handler: ((JSONObject) -> Unit)?) { agentExportHandler = handler }
    internal fun requestAgentExport(args: JSONObject) = agentController.requestAgentExport(args, agentExportHandler)
    internal fun updateAgentExportJob(jobId: String, phase: String, error: String? = null) = agentController.updateAgentExportJob(jobId, phase, error)
    internal fun agentExportJob(jobId: String): JSONObject? = agentController.agentExportJob(jobId)
    internal suspend fun completeAgentExport(jobId: String, uri: android.net.Uri, fallbackName: String, format: String) = agentController.completeAgentExport(jobId, uri, fallbackName, format)
    internal suspend fun readAgentExportChunk(jobId: String, offset: Long, limit: Int): JSONObject = agentController.readAgentExportChunk(jobId, offset, limit)
    internal fun revokeAgentAccess(completion: (serverRevoked: Boolean) -> Unit) = agentController.revokeAgentAccess(completion)
    internal fun agentRevision(value: String): String = agentController.agentRevision(value)
    internal fun agentSourceLength(value: String): Int = agentController.agentSourceLength(value)
    internal suspend fun nativeAgent(request: JSONObject, content: String): JSONObject = agentController.nativeAgent(request, content)
    internal suspend fun captureAgentViewport(source: android.graphics.Rect, context: JSONObject, requestedWidth: Int, imageFormat: String = "png"): JSONObject = agentController.captureAgentViewport(source, context, requestedWidth, imageFormat, model)
    internal fun refreshAgentRelay() = agentController.refreshAgentRelay(agentRelayState, { agentUiHandler }, { agentBridgeHandler })
    fun handleShortcut(event: android.view.KeyEvent): Boolean {
        if (event.action == android.view.KeyEvent.ACTION_DOWN) {
            // Undo and redo go to the note's own history wherever focus is
            // (the editor, or a button of the conflict notice), so a notice
            // never swallows them.
            val redo = editorHistoryShortcut(event.keyCode, event.isCtrlPressed, event.isShiftPressed, event.isAltPressed, event.isMetaPressed)
            if (redo != null && editorHistory?.invoke(redo) == true) return true
            if (canFormatEditor?.invoke() == true) {
                val formatAction = markdownFormatActionForKey(
                    keyCode = event.keyCode,
                    isCtrlPressed = event.isCtrlPressed,
                    isShiftPressed = event.isShiftPressed,
                    isAltPressed = event.isAltPressed,
                    isMetaPressed = event.isMetaPressed,
                )
                if (formatAction != null) {
                    if (event.repeatCount == 0) formatDocument?.invoke(formatAction)
                    return true
                }
            }
        }
        if (event.action == android.view.KeyEvent.ACTION_DOWN && event.repeatCount == 0) {
            if (event.keyCode == android.view.KeyEvent.KEYCODE_F11) { model.fullscreen(!model.state.value.fullscreen); return true }
            if (event.keyCode == android.view.KeyEvent.KEYCODE_F3 && !event.isCtrlPressed && !event.isAltPressed && !event.isMetaPressed) {
                if (!model.folderSearch.value.visible) stepReaderFind?.invoke(if (event.isShiftPressed) -1 else 1)
                return true
            }
            if (event.keyCode == android.view.KeyEvent.KEYCODE_ESCAPE) {
                if (model.folderSearch.value.visible) {
                    model.cancelWorkspaceSearch()
                    return true
                }
                if (model.state.value.fullscreen || model.state.value.readerOverlay) {
                    model.fullscreen(false)
                    return true
                }
            }
            val primaryMod = event.isCtrlPressed || event.isMetaPressed
            if (primaryMod && !event.isAltPressed) {
                if (event.keyCode == android.view.KeyEvent.KEYCODE_P && !event.isShiftPressed) {
                    openCommandPalette?.invoke()
                    return true
                }
                if (event.keyCode == android.view.KeyEvent.KEYCODE_F) {
                    if (event.isShiftPressed) model.openFolderSearch() else openReaderFind?.invoke(false)
                    return true
                }
                if (event.keyCode == android.view.KeyEvent.KEYCODE_H && !event.isShiftPressed) {
                    openReaderFind?.invoke(true)
                    return true
                }
                if (event.keyCode == android.view.KeyEvent.KEYCODE_S) {
                    if (event.isShiftPressed) model.beginSaveAs() else model.saveManual()
                    return true
                }
            }
            if (event.isCtrlPressed && event.keyCode == android.view.KeyEvent.KEYCODE_N) { newWindow(); return true }
            if (event.isCtrlPressed) {
                when(event.keyCode) {
                    android.view.KeyEvent.KEYCODE_T -> { if(event.isShiftPressed)model.reopen() else model.newNote();return true }
                    android.view.KeyEvent.KEYCODE_W -> { if(event.isShiftPressed)finish() else if(model.state.value.tabs.isNotEmpty())model.requestClose(model.state.value.active.id);return true }
                    android.view.KeyEvent.KEYCODE_TAB -> { model.cycle(if(event.isShiftPressed)-1 else 1);return true }
                    android.view.KeyEvent.KEYCODE_PAGE_DOWN -> {model.cycle(1);return true}
                    android.view.KeyEvent.KEYCODE_PAGE_UP -> {model.cycle(-1);return true}
                }
                if(event.keyCode in android.view.KeyEvent.KEYCODE_1..android.view.KeyEvent.KEYCODE_9){model.tabNumber(event.keyCode-android.view.KeyEvent.KEYCODE_1+1);return true}
            }
        }
        return false
    }
    override fun onKeyDown(keyCode: Int, event: android.view.KeyEvent): Boolean = handleShortcut(event) || super.onKeyDown(keyCode, event)
    override fun onSaveInstanceState(outState: Bundle) {
        outState.putString("workspace", workspaceKey)
        outState.putString(OPEN_DISPATCHER_SESSION, model.openDispatcherSessionId)
        super.onSaveInstanceState(outState)
    }
    companion object {
        private const val OPEN_DISPATCHER_SESSION = "open_dispatcher_session"
        private const val MAX_AGENT_EXPORT_BYTES = 128L * 1024 * 1024
        private const val AGENT_EXPORT_LEASE_MILLIS = 10L * 60 * 1000
        @Volatile
        @androidx.annotation.VisibleForTesting
        internal var defaultActivityResultRegistryOwnerForTest: androidx.activity.result.ActivityResultRegistryOwner? = null
    }
    fun newWindow() {
        model.flush()
        startActivity(Intent(this, MainActivity::class.java).putExtra("workspace", java.util.UUID.randomUUID().toString()).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK or Intent.FLAG_ACTIVITY_MULTIPLE_TASK or Intent.FLAG_ACTIVITY_LAUNCH_ADJACENT))
    }
}

internal data class AgentSavePrecheckFailure(val message: String, val revisionConflict: Boolean = false)

internal fun buildAgentTabJson(
    note: Note, tabId: String, revision: String, id: String? = null,
    nameOverride: String? = null, pathOverride: String? = null, uriOverride: String? = null,
    active: Boolean? = null, saved: Boolean? = null, mode: String? = null, format: String? = null,
    savedAs: Boolean? = null, closed: Boolean? = null, activeTabId: String? = null,
): JSONObject = JSONObject().apply {
    if (id != null) put("id", id)
    if (closed != null) put("closed", closed)
    if (activeTabId != null) put("activeTabId", activeTabId)
    put("tabId", tabId).put("name", nameOverride ?: note.name)
    put("path", pathOverride ?: (note.uri ?: note.id)).put("uri", uriOverride ?: (note.uri ?: JSONObject.NULL))
    if (active != null) put("active", active)
    if (saved != null) put("saved", saved)
    if (mode != null) put("mode", mode)
    if (format != null) put("format", format)
    if (savedAs != null) put("savedAs", savedAs)
    put("revision", revision)
}

internal fun validateAgentSavePrecheck(
    note: Note?, requestedFormat: String?, expectedRevision: String,
    currentRevision: String = note?.let { agentContentRevision(it.content) }.orEmpty(), saveAs: Boolean,
): AgentSavePrecheckFailure? {
    if (note == null) return AgentSavePrecheckFailure("The requested tab is not open on this device")
    val actualFormat = if (note.portable) "smd" else "md"
    if (requestedFormat != null && requestedFormat != actualFormat)
        return AgentSavePrecheckFailure("Android ${if (saveAs) "Save As" else "save"} preserves this note's $actualFormat format; converting formats is not supported")
    if (!currentRevision.equals(expectedRevision, ignoreCase = true))
        return AgentSavePrecheckFailure("Revision conflict: the note changed; read it again before saving", revisionConflict = true)
    return null
}

@Composable private fun Studio(model: StudioViewModel, activity: MainActivity) {
    val state by model.state.collectAsStateWithLifecycle()
    val systemDark = androidx.compose.foundation.isSystemInDarkTheme()
    val theme = if (state.fullscreen) state.fullscreenTheme else state.theme
    val dark = theme == "dark" || theme == "black" || (theme == "system" && systemDark)
    val context = LocalContext.current
    // The custom theme when one is chosen, else the chosen multicolour palette's (as Linux).
    val custom=remember(state.customTheme,state.accent){activeThemeDocument(state.customTheme,state.accent,context.assets)}
    val colors = remember(context,dark,theme,state.accent,custom) {
        var base = when { Build.VERSION.SDK_INT >= 31 -> if (dark) dynamicDarkColorScheme(context) else dynamicLightColorScheme(context); else -> seedScheme(Hct.of(seedOf(DEFAULT_SEED)!!), dark) }
        val accent=themeAccent(custom,state.accent)
        base=accentColors(base,accent,dark)
        // Material 3 TonalSpot as on Linux: calm near-neutral pages, the hue in the primary roles.
        if (namedSeed(accent) != null) base = keepSeedReadable(base, dark)
        if (theme == "black") base = manualAccent("neutral",true).copy(primary=Color(0xffdedede),onPrimary=Color(0xff1a1a1a),primaryContainer=Color(0xff343434),onPrimaryContainer=Color(0xfff0f0f0),background=Color.Black,surface=Color.Black,surfaceContainer=Color(0xff171717),surfaceContainerLow=Color(0xff101010),surfaceContainerHigh=Color(0xff242424))
        customThemeColors(base,custom,theme,dark)
    }
    val systemMotion = isSystemMotionEnabled(context)
    val shown = fadedScheme(colors, themeAccent(custom, state.accent), dark, state.motion && systemMotion)
    // Menus and tooltips (extraSmall) get the same soft corners as the desktop's frosted overlays.
    val shapes=remember(custom){val radius=custom?.optJSONObject("metrics")?.optDouble("controlRadius",Double.NaN);if(radius!=null&&radius.isFinite())Shapes().copy(extraSmall=RoundedCornerShape(radius.toFloat().coerceIn(0f,16f).dp),small=RoundedCornerShape(radius.toFloat().coerceIn(0f,28f).dp),medium=RoundedCornerShape(radius.toFloat().coerceIn(0f,28f).dp),large=RoundedCornerShape(radius.toFloat().coerceIn(0f,28f).dp))else Shapes().copy(extraSmall=RoundedCornerShape(14.dp))}
    // The window behind Compose takes the theme's surface, so no light frame
    // flashes on a dark theme during launch, rotation, the keyboard or a mode switch.
    // Tell the system the app's own light/dark choice, so the launch splash
    // and window (values-night) match it instead of flashing the other one.
    LaunchedEffect(state.theme) {
        if (Build.VERSION.SDK_INT >= 31) runCatching {
            activity.getSystemService(android.app.UiModeManager::class.java)?.setApplicationNightMode(when (state.theme) {
                "system" -> android.app.UiModeManager.MODE_NIGHT_AUTO
                "dark", "black" -> android.app.UiModeManager.MODE_NIGHT_YES
                else -> android.app.UiModeManager.MODE_NIGHT_NO
            })
        }
    }
    LaunchedEffect(colors.surface) { activity.window.setBackgroundDrawable(android.graphics.drawable.ColorDrawable(colors.surface.toArgb())) }
    MaterialExpressiveTheme(colorScheme = shown, shapes=shapes, motionScheme = if (state.motion && systemMotion) MotionScheme.expressive() else NoMotionScheme) {
        Surface(Modifier.fillMaxSize(), color = shown.surface, contentColor = shown.onSurface) {
            StudioContent(model, state, activity, dark, state.motion && systemMotion)
        }
    }
}

private object NoMotionScheme : MotionScheme {
    override fun <T> defaultSpatialSpec(): FiniteAnimationSpec<T> = snap()
    override fun <T> fastSpatialSpec(): FiniteAnimationSpec<T> = snap()
    override fun <T> slowSpatialSpec(): FiniteAnimationSpec<T> = snap()
    override fun <T> defaultEffectsSpec(): FiniteAnimationSpec<T> = snap()
    override fun <T> fastEffectsSpec(): FiniteAnimationSpec<T> = snap()
    override fun <T> slowEffectsSpec(): FiniteAnimationSpec<T> = snap()
}

internal fun shouldAcceptExternalDrag(localState: Any?, description: android.content.ClipDescription?): Boolean {
    if (localState != null || description == null) return false
    val count = description.mimeTypeCount
    if (count <= 0) return false
    var hasExternalPayload = false
    for (index in 0 until count) {
        val mime = description.getMimeType(index)?.substringBefore(';')?.trim()?.lowercase().orEmpty()
        if (mime.startsWith("chromium/")) return false
        if (mime.isNotEmpty() && mime != "text/plain" && mime != "text/html") {
            hasExternalPayload = true
        }
    }
    return hasExternalPayload
}

internal class ExternalDropDragController(
    private val onExternalDrop: (android.view.DragEvent) -> Unit,
) : android.view.View.OnDragListener {
    private var acceptingExternalDrag = false

    override fun onDrag(view: android.view.View?, event: android.view.DragEvent): Boolean =
        onDragAction(
            action = event.action,
            localState = event.localState,
            description = event.clipDescription,
            event = event,
        )

    internal fun onDragAction(
        action: Int,
        localState: Any?,
        description: android.content.ClipDescription?,
        event: android.view.DragEvent? = null,
    ): Boolean {
        return when (action) {
            android.view.DragEvent.ACTION_DRAG_STARTED -> {
                acceptingExternalDrag = shouldAcceptExternalDrag(localState, description)
                acceptingExternalDrag
            }
            android.view.DragEvent.ACTION_DROP -> {
                if (!acceptingExternalDrag) return false
                if (event != null) onExternalDrop(event)
                true
            }
            android.view.DragEvent.ACTION_DRAG_ENDED -> {
                val handled = acceptingExternalDrag
                acceptingExternalDrag = false
                handled
            }
            else -> acceptingExternalDrag
        }
    }
}

internal fun shouldBlockNativeDrop(
    state: StudioState,
    folderSearchVisible: Boolean = false,
    accessRequestOpen: Boolean = false,
    settingsOpen: Boolean = false,
    exporting: Boolean = false,
    renaming: Boolean = false,
    contentsShown: Boolean = false,
    drawerOpen: Boolean = false,
): Boolean =
    !state.welcomed ||
        state.busy ||
        state.readerOverlay ||
        folderSearchVisible ||
        accessRequestOpen ||
        state.folderAccessPrompt != null ||
        state.pendingCloseNoteId != null ||
        state.pendingSaveConflictNoteId != null ||
        settingsOpen ||
        exporting ||
        renaming ||
        contentsShown ||
        drawerOpen

internal fun extractDroppedFileUris(clip: android.content.ClipData?): List<android.net.Uri> {
    if (clip == null) return emptyList()
    return (0 until clip.itemCount).mapNotNull { index ->
        clip.getItemAt(index)?.uri?.takeIf { uri ->
            uri.scheme?.lowercase() in setOf("content", "file")
        }
    }
}

internal fun noteOpenMimeTypes(): Array<String> = arrayOf("text/*", "application/octet-stream", "application/vnd.reze", "application/vnd.supermd.smd", "application/vnd.supermd.fmd", "application/gzip", "application/x-gzip")

@Composable private fun StudioContent(model: StudioViewModel, state: StudioState, activity: MainActivity, dark: Boolean, motion: Boolean) {
    val scope = rememberCoroutineScope()
    val drawer = rememberDrawerState(DrawerValue.Closed)
    val snackbar = remember { SnackbarHostState() }
    var settings by remember { mutableStateOf(activity.intent.getBooleanExtra("showUpdates",false)) }
    var settingsSection by rememberSaveable { mutableStateOf<String?>(null) }
    val update by model.updates.state.collectAsStateWithLifecycle()
    val notificationPermission=rememberLauncherForActivityResult(ActivityResultContracts.RequestPermission()){granted->if(granted)model.updates.notifyAvailable()}
    LaunchedEffect(update.version) {
        if(update.version!=null) {
            scope.launch{snackbar.showSnackbar(activity.getString(R.string.update_available, update.version))}
            val permissionPrefs=activity.getSharedPreferences("studio-updates",0)
            if(Build.VERSION.SDK_INT>=33 && !permissionPrefs.getBoolean("notificationAsked",false)) {
                permissionPrefs.edit().putBoolean("notificationAsked",true).apply()
                notificationPermission.launch(android.Manifest.permission.POST_NOTIFICATIONS)
            }
        }
    }
    var exporting by remember { mutableStateOf(false) }
    var sharing by remember { mutableStateOf(false) }
    var menu by remember { mutableStateOf(false) }
    var commandPalette by remember { mutableStateOf(false) }
    DisposableEffect(activity) {
        activity.openCommandPalette = { menu = false; commandPalette = true }
        onDispose { activity.openCommandPalette = null }
    }
    var renaming by rememberSaveable {mutableStateOf(false)}
    var pendingRenameKey by rememberSaveable { mutableStateOf<String?>(null) }
    var pendingRenameInput by rememberSaveable { mutableStateOf<String?>(null) }
    var contentsShown by remember {mutableStateOf(false)}
    // Outside fullscreen the toolbar slides away while reading down and
    // returns on the first scroll up (as a collapsing app bar does).
    var scrollHidden by remember { mutableStateOf(false) }
    var drawerTab by rememberSaveable { mutableIntStateOf(0) }
    // The immersive picture/diagram viewer, over everything else.
    var viewer by remember { mutableStateOf<ViewerRequest?>(null) }
    var stepPresentation by remember { mutableStateOf<StepPresentation?>(null) }
    var readingChromeVisible by remember {mutableStateOf(true)}
    LaunchedEffect(state.active.id, state.mode, settings) { if (!state.fullscreen) readingChromeVisible = true; scrollHidden = false }
    LaunchedEffect(state.fullscreen) { readingChromeVisible = !state.fullscreen }
    // Fullscreen reveals the toolbar over the page on a tap or a swipe down from the
    // top edge and hides it 2.2 s later (as the Linux study bar), or on scroll.
    var chromeRevealTick by remember { mutableStateOf(0) }
    LaunchedEffect(chromeRevealTick, state.fullscreen) {
        if (state.fullscreen && readingChromeVisible && chromeRevealTick > 0) { kotlinx.coroutines.delay(2200); if (!menu) readingChromeVisible = false }
    }
    var chromeHeight by remember { mutableIntStateOf(0) }
    // Every mode is native: Read is Compose over the shared Rust model, Live
    // and Source are Android text editors styled by the same model.
    // The model always keeps one tab; a lone blank, never-saved one is a
    // placeholder, shown as the empty state until the user starts writing in it.
    var revealedBlank by rememberSaveable { mutableStateOf<String?>(null) }
    val placeholder = state.tabs.singleOrNull()?.takeIf { it.uri == null && !it.portable && it.content.isEmpty() && it.id != revealedBlank }
    val hasNote = state.active.id.isNotEmpty() && placeholder == null
    val nativeRead = hasNote && state.mode == "reader"
    val nativeSource = hasNote && state.mode == "editor"
    val nativeLive = hasNote && (state.mode == "live" || state.mode == "split")
    // Prepare Live's layout while Read or Source is open (after a quiet second),
    // so switching to Live on a long note is immediate.
    LaunchedEffect(state.active.content, nativeLive) {
        if (!nativeLive && hasNote) { kotlinx.coroutines.delay(1_000); NativeLiveEditor.prefetch(state.active.content) }
    }
    val nativeEditor = nativeSource || nativeLive
    val nativeSurface = nativeRead || nativeEditor
    var sourceEditor by remember { mutableStateOf<NativeSourceEditor?>(null) }
    val readingOffsets = rememberSaveable { android.os.Bundle() }
    val initialReadingOffset = if (state.restorePosition) readingOffsets.getInt(state.active.id) else 0
    LaunchedEffect(state.tabs) {
        val openIds = state.tabs.mapTo(HashSet()) { it.id }
        readingOffsets.keySet().toList().filter { it !in openIds }.forEach(readingOffsets::remove)
    }
    // Undo history per open note, shared by Live and Source (kept by the
    // view model, so a density, font scale or locale change keeps it).
    val histories = model.editHistories
    // Bumped on every edit, undo and redo, so the toolbar's Undo and Redo re-check their stacks.
    var historyVersion by remember { mutableIntStateOf(0) }
    LaunchedEffect(state.tabs) { histories.keys.retainAll(state.tabs.mapTo(HashSet()) { it.id }) }
    val edit = { id: String, text: String ->
        histories.getOrPut(id) { EditHistory(model.state.value.tabs.firstOrNull { it.id == id }?.content ?: text) }.record(text)
        historyVersion++
        model.readerEdit(id, text)
    }
    val history: (Boolean) -> Boolean = { redo: Boolean ->
        val editor = sourceEditor
        val now = editor?.text?.toString()
        // Only while the editor shows the note's current text (Live may still be laying it out).
        if (editor != null && now == state.active.content) {
            val past = histories.getOrPut(state.active.id) { EditHistory(now) }
            (if (redo) past.redo(now) else past.undo(now))?.let(editor::apply)
            historyVersion++
            true
        } else false
    }
    val activeHistory = historyVersion.let { histories[state.active.id] }
    val canUndo = activeHistory?.canUndo(state.active.content) == true
    val canRedo = activeHistory?.canRedo(state.active.content) == true
    var nativeFindOpen by remember { mutableStateOf(false) }
    var nativeReplaceOpen by remember { mutableStateOf(false) }
    var nativeQuery by remember(state.active.id) { mutableStateOf("") }
    var findMatches by remember(state.active.id) { mutableStateOf(0 to 0) }
    var nativeSearchRequest by remember(state.active.id) { mutableIntStateOf(0) }
    var nativeSearchDirection by remember(state.active.id) { mutableIntStateOf(1) }
    var nativeHeadingIndex by remember(state.active.id) { mutableStateOf<Int?>(null) }
    var nativeAnchor by remember(state.active.id) { mutableStateOf<String?>(null) }
    DisposableEffect(activity, nativeRead, nativeEditor) {
        activity.openReaderFind = { replace ->
            menu = false
            if (nativeSurface) {
                nativeReplaceOpen = replace && nativeEditor
                nativeFindOpen = true
            }
        }
        activity.stepReaderFind = { direction ->
            menu = false
            if (nativeEditor) {
                sourceEditor?.find(nativeQuery, direction)
            } else if (nativeRead) {
                nativeSearchDirection = if (direction < 0) -1 else 1
                nativeSearchRequest++
            }
        }
        onDispose { activity.openReaderFind = null; activity.stepReaderFind = null }
    }
    DisposableEffect(activity, model) {
        val handler = OpenIntentDispatcher.Handler<OpenDocumentTarget> { target, relative ->
            model.openDocument(
                target.uri,
                relative,
                externalIntentFlags = target.externalIntentFlags,
                externalCaller = target.externalCaller,
            )
        }
        model.attachReaderOpenHandler(handler)
        onDispose { model.detachReaderOpenHandler(handler) }
    }
    // The window region the reading pane covers, for agent viewport captures.
    val agentPane = remember { android.graphics.Rect() }
    // Read mode's visible span as fractions of the note, for agent context.
    val readSpan = remember { floatArrayOf(0f, 0f) }
    DisposableEffect(activity, model) {
        val bridge: (JSONObject, (Any?, String?) -> Unit) -> Unit = bridge@{ incoming, reply ->
            val request = JSONObject(incoming.toString())
            val globallyQualified = request.optString("tabId")
            val rawTabId = if (globallyQualified.isNotBlank()) activity.localAgentTabId(globallyQualified) else null
            if (globallyQualified.isNotBlank() && rawTabId == null) { reply(null, "This tab belongs to a different device or workspace"); return@bridge }
            if (rawTabId != null) request.put("tabId", rawTabId)
            request.optString("expectedRevision").takeIf { it.isNotBlank() }?.let { request.put("expectedRevision", it.lowercase()) }
            fun canonicalTabId(note: Note): String = "tab:${activity.agentConfigForThisWindow()?.deviceId ?: "local"}:${activity.agentWorkspaceKey}:${note.id}"
            fun sendAgentReply(targetId: String, result: Any?, error: String?) {
                val current = model.state.value.tabs.firstOrNull { it.id == targetId }
                val knownConflict = error?.takeIf { message ->
                    message.contains("revision conflict", ignoreCase = true) ||
                        message.contains("changed since the supplied revision", ignoreCase = true) ||
                        message.contains("changed since the expected revision", ignoreCase = true)
                }
                if (knownConflict != null && current != null) {
                    reply(null, JSONObject().put("error", knownConflict).put("currentRevision", activity.agentRevision(current.content))
                        .put("sourceLength", activity.agentSourceLength(current.content)).toString())
                } else reply(result, error)
            }
            fun JSONObject.with(other: JSONObject) = apply { other.keys().forEach { put(it, other.get(it)) } }
            /**
             * Runs [action] on an open tab's current text, natively and off
             * the main thread, after checking any supplied revision. Every
             * tab works; [visible] actions need it on screen.
             */
            fun withTab(visible: Boolean = false, action: suspend (note: Note, base: JSONObject) -> Any?) {
                val target = request.optString("tabId").ifBlank { model.state.value.activeId }
                val note = model.state.value.tabs.firstOrNull { it.id == target }
                if (note == null) { reply(null, "The requested tab is not open on this device"); return }
                if (visible && model.state.value.activeId != target) { reply(null, "This Android action requires the requested tab to be active"); return }
                scope.launch {
                    try {
                        val revision = withContext(Dispatchers.Default) { activity.agentRevision(note.content) }
                        val supplied = request.optString("expectedRevision")
                        if (supplied.isNotEmpty() && supplied != revision) sendAgentReply(target, null, "Revision conflict: the note changed; read it again before editing")
                        else reply(action(note, JSONObject().put("tabId", canonicalTabId(note)).put("revision", revision)
                            .put("sourceLength", activity.agentSourceLength(note.content))), null)
                    } catch (error: kotlinx.coroutines.CancellationException) {
                        throw error
                    } catch (error: Exception) {
                        sendAgentReply(target, null, error.message ?: "The agent request failed")
                    }
                }
            }
            fun requireRevision() = require(request.optString("expectedRevision").isNotEmpty()) { "A current expectedRevision is required to edit a tab" }
            /** What is on screen: the visible source span, selection and viewport. */
            suspend fun context(note: Note, base: JSONObject): JSONObject {
                val editor = sourceEditor
                val text = note.content
                val (from, to) = editor?.visibleRange()?.takeIf { editor.text?.length == text.length }
                    ?.let { maxOf(0, it.first) to minOf(text.length, it.last + 1) }
                    ?: (text.length * readSpan[0]).toInt() to (text.length * readSpan[1]).toInt().coerceAtLeast(minOf(text.length, 2000))
                val safe = { index: Int -> index.coerceIn(0, text.length).let { if (it in 1 until text.length && Character.isLowSurrogate(text[it])) it - 1 else it } }
                val query = JSONObject().put("action", "get_context").put("visibleStart", text.codePointCount(0, safe(from)))
                    .put("visibleEnd", text.codePointCount(0, safe(maxOf(from, to))))
                if (request.has("limit")) query.put("limit", request.get("limit"))
                val selected = editor?.takeIf { it.hasSelection() }?.let { it.text?.subSequence(it.selectionStart, it.selectionEnd)?.toString() }.orEmpty()
                val density = activity.resources.displayMetrics.density
                val metrics = activity.resources.displayMetrics
                return base.with(activity.nativeAgent(query, text)).put("mode", model.state.value.mode).put("zoom", model.state.value.zoom)
                    .put("selection", JSONObject().put("text", selected.take(2000)))
                    .put("viewport", JSONObject().put("x", agentPane.left / density).put("y", agentPane.top / density)
                        .put("width", agentPane.width() / density).put("height", agentPane.height() / density)
                        .put("viewportWidth", metrics.widthPixels / density).put("viewportHeight", metrics.heightPixels / density)
                        .put("devicePixelRatio", density))
            }
            fun replySavedTab(target: String, nameOverride: String? = null, pathOverride: String? = null, savedAs: Boolean = false) {
                val saved = model.state.value.tabs.firstOrNull { it.id == target }
                if (saved == null) reply(null, "The note closed while it was saving")
                else reply(buildAgentTabJson(saved, canonicalTabId(saved), activity.agentRevision(saved.content),
                    nameOverride = nameOverride, pathOverride = pathOverride, uriOverride = pathOverride,
                    active = saved.id == model.state.value.activeId, saved = !saved.dirty, savedAs = if (savedAs) true else null), null)
            }
            // Other document actions are the tab actions under another name.
            if (request.optString("action") == "document_action" &&
                request.optString("documentAction") !in setOf("create", "activate", "save", "close", "open", "job_status", "export_chunk")) {
                val action = when (request.optString("documentAction")) {
                    "latexfix" -> if (request.optJSONObject("options")?.has("repairIndices") == true) "latex_apply" else "latex_review"
                    "outline" -> "outline_tab"
                    "export" -> "export_document"
                    else -> request.optString("documentAction")
                }
                request.optJSONObject("options")?.let { options ->
                    if (action == "latex_apply" && !request.has("repairIndices")) request.put("repairIndices", options.getJSONArray("repairIndices"))
                    listOf("offset", "limit").forEach { field -> if (!request.has(field) && options.has(field)) request.put(field, options.get(field)) }
                }
                if (action == "export_document") {
                    val options = request.optJSONObject("options")
                    val requestedName = request.optString("filename").takeIf { it.isNotBlank() } ?: options?.optString("filename").orEmpty()
                    val filename = requestedName.takeIf { it.isNotBlank() }?.let { it.substringAfterLast('/').substringAfterLast('\\').replace(Regex("[\\u0000-\\u001f\\u007f]"), "").take(240) }
                        ?.takeIf { it.isNotBlank() }
                    request.put("format", request.optString("format").takeIf { it.isNotBlank() } ?: options?.optString("format", "pdf") ?: "pdf")
                    if (filename != null) request.put("filename", filename)
                    options?.remove("filename")
                    options?.remove("format")
                }
                request.put("action", action)
            }
            when (request.optString("action")) {
                "list_tabs" -> {
                    val tabs = org.json.JSONArray()
                    val liveState = model.state.value
                    liveState.tabs.take(100).forEach { note ->
                        val id = canonicalTabId(note)
                        val isActive = note.id == liveState.activeId
                        tabs.put(buildAgentTabJson(note, id, activity.agentRevision(note.content), id = id,
                            active = isActive, saved = !note.dirty, mode = if (isActive) liveState.mode else "live"))
                    }
                    reply(JSONObject().put("tabs", tabs), null)
                }
                "document_action" -> when (request.optString("documentAction")) {
                    "create" -> {
                        val options = request.optJSONObject("options")
                        val title = request.optString("titleHint").takeIf { it.isNotBlank() }
                            ?: request.optString("filename").takeIf { it.isNotBlank() }
                        val format = request.optString("format").takeIf { it.isNotBlank() }
                            ?: if (title?.endsWith(".smd", ignoreCase = true) == true || title?.endsWith(".reze", ignoreCase = true) == true) "smd" else "md"
                        model.newNote(title, request.optString("content").takeIf { request.has("content") },
                            options?.optBoolean("background", false) == true, format) { created ->
                            if (created == null) reply(null, "Reze could not create a tab")
                            else {
                                val updated = model.state.value.tabs.firstOrNull { it.id == created.id } ?: created
                                reply(buildAgentTabJson(updated, canonicalTabId(updated), activity.agentRevision(updated.content),
                                    active = updated.id == model.state.value.activeId, format = if (updated.portable) "smd" else "md"), null)
                            }
                        }
                    }
                    "activate" -> {
                        val target = request.optString("tabId")
                        if (model.state.value.tabs.none { it.id == target }) reply(null, "The requested tab is not open on this device")
                        else {
                            model.select(target)
                            scope.launch {
                                val selected = kotlinx.coroutines.withTimeoutOrNull(5_000) { model.state.first { it.activeId == target } }
                                val note = model.state.value.tabs.firstOrNull { it.id == target }
                                if (selected == null || note == null) reply(null, "Could not activate the requested open tab")
                                else reply(buildAgentTabJson(note, canonicalTabId(note), activity.agentRevision(note.content), active = true), null)
                            }
                        }
                    }
                    "save" -> {
                        val target = request.optString("tabId")
                        val saveAs = request.optJSONObject("options")?.optBoolean("saveAs", false) == true
                        val requestedFormat = request.optString("format").takeIf { it.isNotBlank() }
                        val note = model.state.value.tabs.firstOrNull { it.id == target }
                        val precheck = validateAgentSavePrecheck(note, requestedFormat, request.optString("expectedRevision"),
                            note?.let { activity.agentRevision(it.content) }.orEmpty(), saveAs)
                        if (precheck != null) {
                            if (precheck.revisionConflict) sendAgentReply(target, null, precheck.message)
                            else reply(null, precheck.message)
                        } else if (saveAs) {
                            model.busy(true)
                            scope.launch {
                                runCatching { model.saveAgentAs(target, request.getString("expectedRevision"), request.getString("filename")) }
                                    .onFailure { error -> model.fail("Could not save as: ${error.message}"); sendAgentReply(target, null, error.message ?: "Could not save as") }
                                    .onSuccess { (path, name) -> replySavedTab(target, nameOverride = name, pathOverride = path, savedAs = true) }
                            }
                        } else if (note!!.portable) {
                            model.busy(true)
                            scope.launch {
                                runCatching { model.saveAgentPortable(target, request.getString("expectedRevision")) }
                                    .onFailure { error -> sendAgentReply(target, null, model.reportDocumentSaveFailure(target, error, "Could not save portable note: ${error.message}")) }
                                    .onSuccess { replySavedTab(target) }
                            }
                        } else model.save(noteId = target, expectedRevision = request.optString("expectedRevision")) { error ->
                            if (error != null) sendAgentReply(target, null, error) else replySavedTab(target)
                        }
                    }
                    "close" -> {
                        val target = request.optString("tabId")
                        val note = model.state.value.tabs.firstOrNull { it.id == target }
                        val discard = request.optJSONObject("options")?.optBoolean("discardChanges", false) == true
                        if (note == null) reply(null, "The requested tab is not open on this device")
                        else if (!activity.agentRevision(note.content).equals(request.optString("expectedRevision"), ignoreCase = true)) sendAgentReply(target, null, "Revision conflict: the note changed since the supplied revision; it remains open")
                        else if (note.dirty && !discard) reply(null, "The note has unsaved changes. Set options.discardChanges=true to close it; Android will retain its recovery copy.")
                        else {
                            model.close(target, request.getString("expectedRevision"), refuseDirty = true, discardChanges = discard) { error ->
                                if (error != null) sendAgentReply(target, null, error)
                                else {
                                    val current = model.state.value
                                    val activeTabId = canonicalTabId(current.active)
                                    reply(buildAgentTabJson(current.active, activeTabId, activity.agentRevision(current.active.content),
                                        closed = true, activeTabId = activeTabId), null)
                                }
                            }
                        }
                    }
                    "open" -> { reply(null, "Use Reze's Open action on Android, then retry the device request.") }
                    "job_status" -> reply(activity.agentExportJob(request.optString("jobId")) ?: JSONObject().put("jobId", request.optString("jobId")).put("phase", "unknown"), null)
                    "export_chunk" -> scope.launch {
                        try { reply(activity.readAgentExportChunk(request.getString("jobId"), request.optLong("offset", 0L), request.optInt("limit", 262_144)), null) }
                        catch (error: Exception) { reply(null, error.message ?: "Could not read this export chunk") }
                    }
                }
                "read_tab", "search_tab", "outline_tab", "list_diagrams", "get_diagram", "latex_review" ->
                    withTab { note, base -> base.with(activity.nativeAgent(request, note.content)) }
                "patch_tab", "latex_apply" -> withTab { note, base ->
                    requireRevision()
                    val result = activity.nativeAgent(request, note.content)
                    val patched = result.remove("patchedContent") as String
                    val revision = withContext(Dispatchers.Default) { activity.agentRevision(patched) }
                    model.commitAgentSnapshotPatch(note.id, base.getString("revision"), patched, revision)
                    base.with(result).put("revision", revision)
                }
                "get_diagram_image" -> withTab { note, base ->
                    val diagram = activity.nativeAgent(JSONObject(request.toString()).put("action", "diagram_source"), note.content)
                    val width = request.optInt("width", 1600).coerceIn(64, 1600)
                    val drawn = when (val kind = diagram.getString("kind")) {
                        "svg", "mermaid" -> Pictures.vector(diagram.getString("source"), kind == "mermaid", false, width)
                        "image" -> model.resolveReaderAsset(note.id, diagram.getString("url")).second.let { Pictures.image(it.fingerprint, width, it.mime.contains("svg"), it.open) }
                        else -> error("Android draws only SVG, Mermaid and image diagrams; read this one's source with get_diagram")
                    } ?: error("Could not draw this diagram")
                    base.with(encodeAgentImage(drawn.bitmap, request.optString("imageFormat"))).put("diagramId", diagram.getString("id"))
                }
                "get_context" -> withTab(visible = true) { note, base -> context(note, base) }
                "snapshot", "render_tab" -> withTab(visible = true) { note, base ->
                    activity.captureAgentViewport(android.graphics.Rect(agentPane), context(note, base), request.optInt("width", 1200),
                        if (request.optString("action") == "snapshot") "png" else request.optString("imageFormat", "png"))
                }
                "export_document" -> withTab { note, base ->
                    requireRevision()
                    val format = request.optString("format")
                    require(format in setOf("pdf", "smd", "md", "mdzip")) { "Export format must be pdf, smd, md or mdzip" }
                    val options = JSONObject((request.optJSONObject("options") ?: JSONObject()).toString())
                    val rawArchive = options.opt("archive") ?: request.opt("archive")
                    require(rawArchive == null || rawArchive is Boolean) { "Export archive option must be a boolean" }
                    require(rawArchive != true || format == "md" || format == "mdzip") { "Archive mode is only supported for Markdown exports" }
                    val archive = format == "mdzip" || rawArchive == true
                    val section = if (options.has("section")) activity.nativeAgent(JSONObject().put("action", "export_section").put("heading", options.get("section")), note.content) else null
                    options.remove("section"); options.remove("archive")
                    val content = section?.getString("text") ?: note.content
                    activity.requestAgentExport(JSONObject().put("requestId", request.optString("requestId")).put("expectedRevision", base.getString("revision"))
                        .put("content", content).put("assets", model.nativeExportAssets(note, content, pdf = format == "pdf"))
                        .put("format", if (archive) "mdzip" else format).put("archive", archive).put("options", options)
                        .put("filename", request.optString("filename").ifBlank { noteStem(note.name).ifBlank { "Untitled" } }))
                    JSONObject().put("accepted", true).put("jobId", request.optString("requestId")).apply {
                        section?.let { put("sectionStart", it.get("sectionStart")).put("sectionEnd", it.get("sectionEnd")).put("documentLength", it.get("documentLength")) }
                    }
                }
                "replace_tab_asset" -> withTab { _, _ ->
                    model.replacePortableAsset(request.getString("tabId"), request.getString("assetName"), request.getString("assetPath"), request.getString("expectedRevision"))
                }
                "asset_action" -> withTab { _, _ -> model.agentAssetAction(request) }
                else -> reply(null, "This action is not supported by Reze on Android.")
            }
        }
        activity.setAgentRequestHandlers(bridge, null)
        onDispose { activity.setAgentRequestHandlers(null, null) }
    }
    var createFolderRequest by remember { mutableStateOf<CreateFolderRequest?>(null) }
    var renameFolderTarget by remember { mutableStateOf<FileEntry?>(null) }
    val recent by model.recent.collectAsStateWithLifecycle()
    val folderTree by model.folderTree.collectAsStateWithLifecycle()
    val folderSearch by model.folderSearch.collectAsStateWithLifecycle()
    val seededFind by model.seededFind.collectAsStateWithLifecycle()
    val accessRequest by model.documentAccessRequests.collectAsStateWithLifecycle()
    var accessPickerShowing by rememberSaveable { mutableStateOf(false) }
    val accessPicker = rememberLauncherForActivityResult(RestoreDocumentAccess()) { uri ->
        accessPickerShowing = false
        val request = model.documentAccessRequests.value
        if (uri != null && request != null) model.restoreDocumentAccess(request, uri) else model.dismissDocumentAccess()
    }
    var imageNote by remember { mutableStateOf("") }
    var statistics by remember { mutableStateOf<NoteStatistics?>(null) }
    var repairReview by remember { mutableStateOf<Pair<Note, JSONObject>?>(null) }
    // Formula repairs come from the shared Rust core, applied as one undoable edit.
    val fixLatex: (Note) -> Unit = { note ->
        scope.launch {
            try {
                val review = activity.nativeAgent(JSONObject().put("action", "latex_review"), note.content)
                if (review.getInt("total") == 0) model.notify(activity.getString(R.string.no_formula_problems))
                else repairReview = note to review
            } catch (error: kotlinx.coroutines.CancellationException) {
                throw error
            } catch (error: Exception) {
                model.fail(activity.getString(R.string.could_not_fix_formulas, error.message.orEmpty()))
            }
        }
    }
    // Pictures land at the caret of the open editor, else after the note.
    val insertImages = rememberUpdatedState<(org.json.JSONArray) -> Unit> { images ->
        val markdown = imageMarkdown(images)
        val editor = sourceEditor
        if (editor != null && editor.text?.toString() == model.state.value.active.content) editor.insertAtCaret(markdown)
        else model.state.value.active.let { note -> edit(note.id, note.content.trimEnd() + "\n\n" + markdown + "\n") }
    }
    // The `/` command and `[[` link menus follow the caret's query as it is typed.
    var editorMenu by remember { mutableStateOf<EditorMenuRequest?>(null) }
    var editorCaretTick by remember { mutableIntStateOf(0) }
    val editorTrigger = rememberUpdatedState<(String, Int) -> Unit> { kind, at -> editorMenu = EditorMenuRequest(kind, at); editorCaretTick++ }
    LaunchedEffect(state.active.id, state.mode) { editorMenu = null }
    // Following a link from Read, a preview card or an editor.
    val followLink = rememberUpdatedState<(String) -> Unit> { target ->
        val uri = android.net.Uri.parse(target)
        when {
            target.startsWith("#") -> nativeAnchor = target.drop(1)
            target.length > 4096 -> Unit
            classifyReaderNavigationUrl(uri, isForMainFrame = true) == ReaderUrlDecision.OPEN_EXTERNAL ->
                launchExternalReaderUri(activity, uri)
            uri.scheme == null -> scope.launch {
                try {
                    // [[Note]] and [[Note#Heading]] name a note without its extension.
                    val path = target.substringBefore('#')
                    val wikilink = path.isNotEmpty() && !path.substringAfterLast('/').contains('.')
                    model.openWorkspaceLink(state.active.uri ?: state.active.id,
                        path, target.substringAfter('#', ""), wikilink = wikilink)
                } catch (error: kotlinx.coroutines.CancellationException) {
                    throw error
                } catch (error: Exception) {
                    model.fail(activity.getString(R.string.could_not_open_note_link, error.message.orEmpty()))
                }
            }
        }
    }
    // A long-pressed link's preview card: the linked note's opening or section.
    var linkPeek by remember { mutableStateOf<LinkPeek?>(null) }
    val peekLink = rememberUpdatedState<(String) -> Unit> { target ->
        val uri = android.net.Uri.parse(target)
        val fragment = target.substringAfter('#', "")
        val path = target.substringBefore('#')
        when {
            target.length > 4096 -> Unit
            target.startsWith("#") -> linkPeek = LinkPeek(target, fragment.removePrefix("^"),
                linkPeekExcerpt(model.state.value.active.content, fragment))
            uri.scheme != null -> linkPeek = LinkPeek(target, uri.host ?: target, "", external = true)
            else -> {
                val title = android.net.Uri.decode(path.substringAfterLast('/')).substringBeforeLast('.').ifEmpty { path } +
                    (if (fragment.isNotEmpty()) " › ${fragment.removePrefix("^")}" else "")
                val request = LinkPeek(target, title, null)
                linkPeek = request
                scope.launch {
                    val wikilink = path.isNotEmpty() && !path.substringAfterLast('/').contains('.')
                    val active = model.state.value.active
                    val found = runCatching { model.openWorkspaceLink(active.uri ?: active.id, path, fragment, wikilink = wikilink, peek = true) }
                        .getOrNull()?.takeIf { it.optBoolean("peek") }
                    if (linkPeek === request) linkPeek = if (found == null) request.copy(excerpt = "", missing = true)
                        else request.copy(excerpt = linkPeekExcerpt(found.optString("text"), fragment))
                }
            }
        }
    }
    val openViewer = rememberUpdatedState<(ViewerRequest) -> Unit> { viewer = it }
    // A picture pasted into an editor is stored with the note, like a shared one.
    val pasteImage = rememberUpdatedState<(android.net.Uri) -> Unit> { uri ->
        imageNote = model.state.value.active.id
        model.importDropped(listOf(uri), imageNote) { images -> images?.let { insertImages.value(it) } }
    }
    DisposableEffect(model, activity) {
        model.shareReady = { activity.startActivity(Intent.createChooser(it, activity.getString(R.string.share_note))) }
        onDispose { model.shareReady = null }
    }
    val imagePicker = rememberLauncherForActivityResult(ActivityResultContracts.OpenMultipleDocuments()) { uris ->
        if (uris.isNotEmpty()) model.importDropped(uris, imageNote) { images -> images?.let { insertImages.value(it) } }
    }
    val open = rememberLauncherForActivityResult(ActivityResultContracts.OpenDocument()) { it?.let { uri -> activity.requestOpen(uri) } }
    val fontPicker = rememberLauncherForActivityResult(ActivityResultContracts.OpenDocument()) {it?.let(model::importFont)}
    val themePicker = rememberLauncherForActivityResult(ActivityResultContracts.OpenDocument()) {it?.let {uri->model.importCustomTheme(uri)}}
    val themeExport = rememberLauncherForActivityResult(ActivityResultContracts.CreateDocument("application/json")) {it?.let {uri->model.exportCustomTheme(uri)}}
    var noteLocation by remember {mutableStateOf(model.noteLocation())}
    val noteFolder = rememberLauncherForActivityResult(ActivityResultContracts.OpenDocumentTree()) {it?.let {uri->runCatching{model.noteLocation(uri);noteLocation=uri.toString()}.onFailure{model.fail(activity.getString(R.string.could_not_remember_folder, it.message.orEmpty()))}}}
    val save = rememberLauncherForActivityResult(NoteDestination("text/markdown", model::noteLocation)) { uri -> if (uri != null) model.save(uri) else model.cancelSaveAs() }
    val portableSaveAs = rememberLauncherForActivityResult(NoteDestination("application/vnd.reze", model::noteLocation)) { uri -> if (uri != null) model.completePortableSaveAs(uri) else model.cancelSaveAs() }
    val folder = rememberLauncherForActivityResult(ActivityResultContracts.OpenDocumentTree()) { it?.let { uri -> model.setFolder(uri) } }
    var workspaceFolderPickerShowing by rememberSaveable { mutableStateOf(false) }
    val workspaceFolderPicker = rememberLauncherForActivityResult(ActivityResultContracts.OpenDocumentTree()) { uri ->
        workspaceFolderPickerShowing = false
        if (uri != null) model.grantWorkspaceFolderForLink(uri)
        else model.dismissWorkspaceFolderPrompt()
    }
    val pdfPrimary = MaterialTheme.colorScheme.primary.toArgb()
    fun renderNativePdf(note: Note, options: String) {
        scope.launch {
            try {
                model.export(note.content, themedPdfOptions(options, pdfPrimary), model.nativeExportAssets(note, pdf = true))
            } catch (error: kotlinx.coroutines.CancellationException) {
                throw error
            } catch (error: Exception) {
                model.fail(activity.getString(R.string.could_not_export_pdf, error.message.orEmpty()))
            }
        }
    }
    val pdf = rememberLauncherForActivityResult(NoteDestination("application/pdf", model::noteLocation)) { uri ->
        if (uri != null) {
            model.setPdfDestination(uri)
            model.busy(true)
            renderNativePdf(state.active, state.pdf)
        }
    }
    val portable = rememberLauncherForActivityResult(NoteDestination("application/vnd.reze", model::noteLocation)) { uri ->
        if (uri != null) { model.setPortableDestination(uri); model.busy(true); model.exportPortable() }
    }
    BindAgentExportHandler(activity = activity, model = model, activeNoteName = state.active.name, pdfOptionsJson = themedPdfOptions(state.pdf, pdfPrimary))
    DisposableEffect(activity, open, save, model) {
        activity.setAgentUiHandler { request, reply ->
            if (request.optString("action") != "document_action") false
            else when (request.optString("documentAction")) {
                "open" -> if (request.optJSONObject("options")?.optBoolean("background", false) == true) {
                    reply(null, "Background file picking is unavailable on Android; open the file in Reze first")
                    true
                } else { open.launch(noteOpenMimeTypes()); reply(JSONObject().put("accepted", true).put("message", "Choose a file in Android's document picker"), null); true }
                "save" -> false
                else -> false
            }
        }
        onDispose { activity.setAgentUiHandler(null) }
    }
    DisposableEffect(portable, state.active.name) { model.requestPortable = { portable.launch(noteStem(state.active.name).ifBlank { "Untitled" } + ".reze") }; onDispose { model.requestPortable = null } }
    DisposableEffect(save, portableSaveAs, model) {
        model.requestSaveAs = { note ->
            val stem = noteStem(note.name).ifBlank { "Untitled" }
            if (note.portable) portableSaveAs.launch("$stem.reze")
            else save.launch("$stem.md")
        }
        onDispose { model.requestSaveAs = null }
    }
    val saveAction: () -> Unit = { model.saveManual() }
    LaunchedEffect(state.message) { state.message?.let { snackbar.showSnackbar(it); model.dismissMessage() } }
    // A copy kept before a reload or Keep mine: say where it is, and offer it back.
    val restoreLabel = stringResource(R.string.restore)
    LaunchedEffect(state.recoveryNotice) {
        val notice = state.recoveryNotice ?: return@LaunchedEffect
        val result = snackbar.showSnackbar(notice.message, actionLabel = restoreLabel, withDismissAction = true, duration = SnackbarDuration.Long)
        model.dismissRecoveryNotice(notice.token)
        if (result == SnackbarResult.ActionPerformed) model.reopen(notice.closedId)
    }
    // After an export: open the file, or show where it went (GTK's "Show in folder").
    state.exported?.let { done -> ExportedDialog(done, onDismiss = model::dismissExported) }
    val immersive = (state.fullscreen || !readingChromeVisible || state.readerOverlay) && !settings
    LaunchedEffect(immersive, dark, viewer == null, stepPresentation == null) {
        if (viewer != null || stepPresentation != null) return@LaunchedEffect
        WindowCompat.getInsetsController(activity.window, activity.window.decorView).apply { isAppearanceLightStatusBars = !dark; isAppearanceLightNavigationBars = !dark; systemBarsBehavior = WindowInsetsControllerCompat.BEHAVIOR_SHOW_TRANSIENT_BARS_BY_SWIPE; if (immersive) hide(WindowInsetsCompat.Type.systemBars()) else show(WindowInsetsCompat.Type.systemBars()) }
    }
    BackHandler(contentsShown || state.fullscreen || drawer.isOpen || state.readerOverlay) {
        if (contentsShown) {
            contentsShown = false
        } else if (state.fullscreen && readingChromeVisible) {
            // Back hides the revealed toolbar first, then leaves fullscreen.
            readingChromeVisible = false
        } else if (drawer.isOpen) {
            if (state.folder != null && state.folderRelative.isNotEmpty() && model.navigateFolderUp()) {
                Unit
            } else {
                scope.launch { drawer.close() }
            }
        } else {
            model.fullscreen(false)
        }
    }
    val palette = MaterialTheme.colorScheme
    val density = LocalDensity.current
    BoxWithConstraints(Modifier.fillMaxSize().background(palette.surface)) {
        // A phone in landscape is wide but still short. Keep its three single
        // pane modes; offer split only when both dimensions have tablet room.
        val displayIsLarge = if (Build.VERSION.SDK_INT >= 30) activity.windowManager.maximumWindowMetrics.bounds.let { minOf(it.width(), it.height()) / density.density >= 600f } else activity.resources.configuration.smallestScreenWidthDp >= 600
        val wide = displayIsLarge && maxWidth >= 720.dp && maxHeight >= 400.dp
        val actualMode = if (!wide && state.mode == "split") "live" else state.mode
        val split = nativeLive && actualMode == "split"
        var readerFollowOffset by remember(state.active.id, split) { mutableIntStateOf(-1) }
        var editorFollowOffset by remember(state.active.id, split) { mutableIntStateOf(-1) }
        LaunchedEffect(split, sourceEditor, editorFollowOffset) {
            if (split && editorFollowOffset >= 0) sourceEditor?.followReadingOffset(editorFollowOffset)
        }
        val imeVisible = WindowInsets.ime.getBottom(density) > 0
        val modalOpen = settings || exporting || renaming || contentsShown || folderSearch.visible || drawer.isOpen || (!accessPickerShowing && accessRequest != null) || state.pendingCloseNote != null || state.pendingSaveConflictNote != null || state.error != null || !state.welcomed
        val showFormattingBar = shouldShowKeyboardFormattingBar(actualMode, imeVisible, state.editorFocused, nativeSurface, state.readerOverlay, modalOpen)
        val triggerFormat = rememberUpdatedState<(String) -> Unit> { action ->
            sourceEditor?.format(action)
        }
        val canFormatNow = rememberUpdatedState {
            canTriggerHardwareFormatShortcut(actualMode, state.editorFocused, nativeSurface, state.readerOverlay, modalOpen)
        }
        val historyNow = rememberUpdatedState<(Boolean) -> Boolean> { redo ->
            // Live and Source only, and never behind a dialog or sheet.
            nativeEditor && !modalOpen && !state.readerOverlay && history(redo)
        }
        DisposableEffect(activity) {
            activity.formatDocument = { action -> triggerFormat.value(action) }
            activity.canFormatEditor = { canFormatNow.value() }
            activity.editorHistory = { redo -> historyNow.value(redo) }
            onDispose {
                activity.formatDocument = null
                activity.canFormatEditor = null
                activity.editorHistory = null
            }
        }
        // A folder search opens its match with the same query ready to step through.
        LaunchedEffect(seededFind, state.active.id, nativeSurface) {
            val seed = seededFind?.takeIf { nativeSurface && model.activeMatchesSeedTarget(state.active, it) } ?: return@LaunchedEffect
            nativeQuery = seed.query
            if (nativeRead) { nativeSearchDirection = 1; nativeSearchRequest = 0 }
            else sourceEditor?.let { editor ->
                val start = seed.sourceStart?.takeIf { it in 0..editor.length() }
                if (start != null) editor.setSelection(start, (seed.sourceEnd ?: start).coerceIn(start, editor.length())) else editor.find(seed.query, 1)
            }
            model.consumeSeededFind(seed.nonce)
        }
        // A link into a heading or ^block of this note lands Live and Source on it too.
        LaunchedEffect(state.pendingHeading, state.active.id, nativeEditor, sourceEditor) {
            val pending = state.pendingHeading?.takeIf { nativeEditor && it.noteId == state.active.id } ?: return@LaunchedEffect
            val editor = sourceEditor ?: return@LaunchedEffect
            kotlinx.coroutines.delay(120)
            val content = state.active.content
            val offset = withContext(Dispatchers.Default) { sourceAnchorOffset(content, pending.heading) }
            if (offset != null) editor.jumpTo(offset, chromeHeight)
            model.consumePendingHeading(pending.token)
        }
        // Live and Source edit the source itself: their outline comes from its
        // headings (Read reports its own), so Contents lists and jumps in every mode.
        LaunchedEffect(state.active.id, state.active.content, nativeEditor) {
            if (!nativeEditor) return@LaunchedEffect
            kotlinx.coroutines.delay(250)
            val outline = withContext(Dispatchers.Default) { sourceOutlineJson(sourceHeadings(state.active.content)) }
            model.outline(state.active.id, outline, autoTitle = false)
        }
        // The keyboard must not stay open over full-screen panels, and closes
        // when the editor gives up focus.
        LaunchedEffect(settings, exporting, contentsShown, drawer.isOpen, folderSearch.visible) {
            if (settings || exporting || contentsShown || drawer.isOpen || folderSearch.visible) {
                sourceEditor?.clearFocus()
                WindowCompat.getInsetsController(activity.window, activity.window.decorView).hide(WindowInsetsCompat.Type.ime())
            }
        }
        val headings by model.headings.collectAsStateWithLifecycle()
        val imageOverlay by model.imageOverlay.collectAsStateWithLifecycle()
        // The conflict notice holds the toolbar open until it is hidden; then
        // the toolbar scrolls away as usual and its warning button brings it back.
        val chromeShown = !state.readerOverlay && !imageOverlay && (state.activeConflictBannerVisible ||
            readingChromeVisible && (state.fullscreen || menu || !scrollHidden))
        val chromeReveal by animateFloatAsState(if(chromeShown) 1f else 0f,
            animationSpec=tween(if(motion) 120 else 0),label="Reading chrome")
        val jumpToHeading: (OutlineHeading) -> Unit = { heading ->
            // The page moves under the toolbar; a scroll up brings it back.
            if (state.fullscreen) readingChromeVisible = false
            else if (actualMode in listOf("live", "reader")) scrollHidden = true
            if (nativeRead) nativeHeadingIndex = heading.offset
            else if (nativeEditor) sourceEditor?.jumpTo(heading.offset)
        }
        if (contentsShown) {
            ContentsBottomSheet(headings = headings, noteId = state.active.id, motion = motion, onDismiss = { contentsShown = false }) { heading ->
                jumpToHeading(heading)
                contentsShown = false
            }
        }
        // Closed-drawer drag recognition steals diagonal scrolls and pinch
        // gestures from the editors. Opening is deliberate (menu button); dragging
        // still dismisses an already-open drawer.
        val expandedFolders by model.expandedFolders.collectAsStateWithLifecycle()
        LaunchedEffect(state.folder) { model.syncExpandedFolders(state.folder) }
        // Opening the drawer refreshes a stale folder walk (empty folders hide).
        LaunchedEffect(drawer.isOpen, state.folder) { if (drawer.isOpen) model.refreshFolderTree() }
        ModalNavigationDrawer(drawerState = drawer, gesturesEnabled = drawer.isOpen && !state.fullscreen, drawerContent = {
            ModalDrawerSheet(modifier = Modifier.widthIn(max = 340.dp)) {
                // Folder and Contents, as in the Linux sidebar.
                PrimaryTabRow(selectedTabIndex = drawerTab, containerColor = Color.Transparent,
                    modifier = Modifier.windowInsetsPadding(WindowInsets.safeDrawing.only(WindowInsetsSides.Top + WindowInsetsSides.Horizontal))) {
                    listOf(R.string.folder, R.string.contents).forEachIndexed { index, label ->
                        Tab(selected = drawerTab == index, onClick = { drawerTab = index }, text = { Text(stringResource(label)) })
                    }
                }
                if (drawerTab == 1) OutlinePanel(headings, state.active.id,
                    Modifier.weight(1f).navigationBarsPadding().padding(horizontal = 12.dp, vertical = 8.dp), motion = motion) { heading ->
                    jumpToHeading(heading)
                    scope.launch { drawer.close() }
                } else FilesDrawerContent(
                    modifier = Modifier.weight(1f).consumeWindowInsets(WindowInsets.safeDrawing.only(WindowInsetsSides.Top)),
                    state = state,
                    recent = recent,
                    folderRelative = state.folderRelative,
                    onOpenNote = { open.launch(noteOpenMimeTypes()); scope.launch { drawer.close() } },
                    onOpenFolder = { folder.launch(state.folder?.let(android.net.Uri::parse)) },
                    onCloseFolder = model::closeFolder,
                    onFolderRoot = { model.navigateFolderUp() },
                    onNavigateFolderRelative = { rel -> state.folder?.let { model.listFolder(android.net.Uri.parse(it), rel) } },
                    onCreateInFolder = { req -> createFolderRequest = req },
                    onRenameEntry = { entry -> renameFolderTarget = entry },
                    onFolderSearch = { scope.launch { drawer.close() }; model.openFolderSearch() },
                    onActivateEntry = { entry ->
                        if (entry.directory) {
                            model.listFolder(android.net.Uri.parse(state.folder ?: entry.uri), entry.relative)
                        } else {
                            activity.requestOpen(android.net.Uri.parse(entry.uri), entry.relative)
                            scope.launch { drawer.close() }
                        }
                    },
                    onClearRecent = model::clearRecent,
                    onOpenRecent = { note -> activity.requestOpen(android.net.Uri.parse(note.uri), note.relative); scope.launch { drawer.close() } },
                    onPinRecent = { note -> model.pinRecent(note.uri) },
                    folderTree = folderTree,
                    expandedFolders = expandedFolders,
                    onToggleFolder = model::toggleFolderExpanded,
                    onCollapseAll = model::collapseAllFolders,
                    onRemoveRecent = { note -> model.removeRecent(note.uri) },
                    onClearAllRecent = model::clearAllRecent,
                )
            }
        }) {
            // Measure chrome even when hidden, but place it in a separate layer.
            // Its visibility must never resize/recreate the editor underneath.
            Box(Modifier.fillMaxSize().imePadding().clipToBounds()) {
                    // With the toolbar slid away the status bar keeps a solid band, so the
                    // page never runs under the clock and icons.
                    if (!state.fullscreen) Box(Modifier.fillMaxWidth().zIndex(1f)
                        .windowInsetsTopHeight(WindowInsets.statusBarsIgnoringVisibility).background(palette.surfaceContainerLow))
                    Column(Modifier.fillMaxWidth().zIndex(2f).onSizeChanged {chromeHeight=it.height}
                        .graphicsLayer {translationY=-size.height*(1f-chromeReveal);alpha=chromeReveal}
                        .then(if(chromeShown) Modifier else Modifier.clearAndSetSemantics {})
                        .background(palette.surfaceContainerLow).themeArtwork(state,"toolbar")) {
                        val activeNeedsAccess = state.writeNeedsAccess(state.active.id) || model.documentWriteNeedsAccess(state.active.id)
                        StudioTopBar(
                            noteName = state.active.name,
                            statusLabel = stringResource(if (activeNeedsAccess) R.string.status_restore_access else if (state.activeConflicted) R.string.status_conflict else if (state.active.dirty) R.string.status_draft_recovered else if (state.active.uri != null) R.string.status_saved else R.string.status_local_draft),
                            onRestoreAccess = if (activeNeedsAccess) ({ model.requestWriteAccessIfBlocked(state.active.id, explicit = true) }) else null,
                            conflictedTabIds = state.conflictedTabIds,
                            onShowConflict = if (state.activeConflicted && !state.activeConflictBannerVisible) ({ model.showConflictBanner(state.active.id) }) else null,
                            fullscreen = state.fullscreen,
                            wide = wide,
                            actualMode = actualMode,
                            centerLock = state.centerLock,
                            readerReady = nativeSurface,
                            exportReady = nativeSurface,
                            rendererActions = nativeEditor,
                            busy = state.busy,
                            menuExpanded = menu,
                            onMenuExpandedChange = { menu = it },
                            onNavigateIcon = {
                                if (state.fullscreen) contentsShown = true
                                else {
                                    scope.launch { drawer.open() }
                                    state.folder?.let { if (state.files.isEmpty()) model.listFolder(android.net.Uri.parse(it), state.folderRelative) }
                                }
                            },
                            onFolderSearch = { model.openFolderSearch() },
                            onCommandPalette = { commandPalette = true },
                            onFind = { activity.openReaderFind?.invoke(false) },
                            onSave = saveAction,
                            onExport = { sharing = false; exporting = true },
                            onToggleFullscreen = { model.fullscreen(!state.fullscreen) },
                            onToggleCenterLock = { model.centerLock(!state.centerLock) },
                            canReopenClosedTab = state.closedTabs.isNotEmpty(),
                            onReopenClosedTab = { model.reopen() },
                            onSaveAs = model::beginSaveAs,
                            onNewWindow = activity::newWindow,
                            onShare = { sharing = true; exporting = true },
                            onInsertMedia = { imageNote = state.active.id; imagePicker.launch(arrayOf("image/*")) },
                            onFixLatex = { fixLatex(state.active) },
                            onNoteStatistics = {
                                val content = state.active.content
                                scope.launch { statistics = withContext(Dispatchers.Default) { noteStatistics(content) } }
                            },
                            onRename = { renaming = true },
                            onSettings = { settingsSection = null; settings = true },
                            tabs = if (wide) emptyList() else state.tabs,
                            activeTab = state.active.id,
                            onSelectTab = model::select,
                            onCloseTab = model::requestClose,
                            onNewTab = model::newNote,
                        )
                        if(!state.fullscreen && wide) NoteTabs(state.tabs, state.active.id, motion, model::select, model::requestClose, model::reorder, model::newNote, conflictedTabIds = state.conflictedTabIds)
                        if(!state.fullscreen) StudioModeBar(
                            wide = wide,
                            actualMode = actualMode,
                            centerLock = state.centerLock,
                            readerReady = nativeSurface,
                            onSelectMode = model::mode,
                            canUndo = canUndo,
                            canRedo = canRedo,
                            onUndo = { history(false) },
                            onRedo = { history(true) },
                            onEnterFullscreen = { model.fullscreen(true) },
                            onToggleCenterLock = { model.centerLock(!state.centerLock) },
                        )
                        if (state.activeConflictBannerVisible) {
                            val conflictId = state.active.id
                            ConflictBanner(
                                busy = state.busy,
                                onSaveAs = { model.beginSaveAs() },
                                onReload = { model.reloadFromDisk(conflictId) },
                                onOverwrite = { model.saveManual(noteId = conflictId, forceOverwrite = true) },
                                onHide = { model.hideConflictBanner(conflictId) },
                            )
                        }
                        HorizontalDivider(color = palette.outlineVariant.copy(alpha = .55f))
                    }
                // The reading surface is edge-to-edge in BOTH chrome states.
                // Only controls receive safe insets, not the document width.
                val handleExternalDrop = rememberUpdatedState<(android.view.DragEvent) -> Unit> { event ->
                    if (shouldBlockNativeDrop(
                            model.state.value,
                            folderSearchVisible = model.folderSearch.value.visible,
                            accessRequestOpen = model.documentAccessRequests.value != null,
                            settingsOpen = settings,
                            exporting = exporting,
                            renaming = renaming,
                            contentsShown = contentsShown,
                            drawerOpen = drawer.isOpen,
                        )) {
                        return@rememberUpdatedState
                    }
                    val permissions = activity.requestDragAndDropPermissions(event)
                    val uris = extractDroppedFileUris(event.clipData)
                    model.importDropped(uris, model.state.value.active.id) { images ->
                        permissions?.release()
                        images?.let { insertImages.value(it) }
                    }
                }
                // The theme's reading background: its artwork, then its pattern (as Linux layers them).
                val pattern = readingPattern(state)
                Column(Modifier.fillMaxSize()) { Box(Modifier.fillMaxWidth().weight(1f).themeArtwork(state, "reader").themePattern(pattern).then(if (state.fullscreen) Modifier.pointerInput(Unit) {
                    val edge = 32.dp.toPx()
                    awaitEachGesture {
                        val down = awaitFirstDown(requireUnconsumed = false, pass = PointerEventPass.Final)
                        var moved = false
                        var up: PointerInputChange? = null
                        while (true) {
                            val event = awaitPointerEvent(PointerEventPass.Final)
                            val change = event.changes.firstOrNull { it.id == down.id } ?: break
                            val travel = change.position - down.position
                            if (!moved && travel.getDistance() > viewConfiguration.touchSlop) {
                                moved = true
                                // A swipe down from the top edge reveals; any other drag scrolls and hides.
                                if (down.position.y < edge && travel.y > 0) { readingChromeVisible = true; chromeRevealTick++ }
                                else if (readingChromeVisible && !menu) readingChromeVisible = false
                            }
                            if (!change.pressed) { up = change; break }
                        }
                        // A plain tap on the page (not a link, formula or picture) reveals the toolbar.
                        if (!moved && up != null && !up.isConsumed && !down.isConsumed) { readingChromeVisible = true; chromeRevealTick++ }
                    }
                } else Modifier.pointerInput(Unit) {
                    // Watches drags without taking them: reading down hides the
                    // toolbar, the first drag back up shows it again.
                    val step = 24.dp.toPx()
                    awaitEachGesture {
                        val down = awaitFirstDown(requireUnconsumed = false, pass = PointerEventPass.Final)
                        var last = down.position
                        var travel = 0f
                        while (true) {
                            val event = awaitPointerEvent(PointerEventPass.Final)
                            if (event.changes.size > 1) break
                            val change = event.changes.firstOrNull { it.id == down.id } ?: break
                            val delta = change.position - last
                            last = change.position
                            if (kotlin.math.abs(delta.y) > kotlin.math.abs(delta.x)) {
                                travel = if (travel * delta.y < 0) delta.y else travel + delta.y
                                // Near the top of an editor the inset cannot be scrolled
                                // away, so hiding the toolbar there would jump the text.
                                val editorTop = sourceEditor?.let { it.isAttachedToWindow && it.scrollY < chromeHeight } == true
                                if (travel < -step && !scrollHidden && !editorTop) scrollHidden = true
                                else if (travel > step && scrollHidden) scrollHidden = false
                            }
                            if (!change.pressed) break
                        }
                    }
                }).onGloballyPositioned { pane ->
                    pane.boundsInWindow().let { agentPane.set(it.left.toInt(), it.top.toInt(), it.right.toInt(), it.bottom.toInt()) }
                }) {
                    val livePane: @Composable () -> Unit = { key(state.active.id) {
                        val id = state.active.id
                        val gutter = with(density) { 20.dp.roundToPx() }
                        val liveSize = with(density) { (maxOf(16f, state.size) * state.zoom / 100f).sp.toPx() }
                        val look = LiveLook(palette.onSurface.toArgb(), palette.onSurfaceVariant.toArgb(), palette.primary.toArgb(),
                            palette.surfaceContainerHigh.toArgb(), palette.primaryContainer.copy(alpha = .45f).toArgb(), dark,
                            palette.surface.toArgb(), state.imageAppearance, state.svgAppearance)
                        val onOffset = rememberUpdatedState<(Int) -> Unit> { offset ->
                            readingOffsets.putInt(id, offset)
                            if (split) readerFollowOffset = offset
                        }
                        val openSteps = rememberUpdatedState<(StepDeck) -> Unit> { deck ->
                            stepPresentation = StepPresentation(deck, 0, ReadContext(
                                maxOf(16f, state.size) * state.zoom / 100f, state.lineHeight, dark, palette.onSurface, palette.primary,
                                { followLink.value(it) }, { asset -> runCatching { model.resolveReaderAsset(id, asset).second }.getOrNull() },
                                { code -> PythonCellRunner.run(activity.application, scope, code) }, { viewer = it }, { peekLink.value(it) },
                                motion = motion,
                            ))
                        }
                        AndroidView(
                            factory = { context ->
                                NativeLiveEditor(context, { edit(id, it) }, { source ->
                                    runCatching { model.resolveReaderAsset(id, source).second }.getOrNull()
                                }, assetScope = id).apply {
                                    setOnKeyListener { _, _, event -> activity.handleShortcut(event) }
                                    setOnDragListener(ExternalDropDragController { handleExternalDrop.value(it) })
                                    setOnFocusChangeListener { view, focused -> model.editorFocus(focused); if (!focused) hideKeyboard(view) }
                                    onPasteImage = { uri, _ -> pasteImage.value(uri) }
                                    onTrigger = { kind, at -> editorTrigger.value(kind, at) }
                                    onPeekLink = { peekLink.value(it) }
                                    onOpenPicture = { openViewer.value(it) }
                                    onOpenSteps = { openSteps.value(it) }
                                    this.initialReadingOffset = if (state.restorePosition) readingOffsets.getInt(id).coerceAtMost(state.active.content.length) else null
                                    onReadingOffsetChanged = { offset -> onOffset.value(offset) }
                                    sourceEditor = this
                                }
                            },
                            modifier = Modifier.fillMaxSize(),
                            update = { editor ->
                                editor.youtubeCards = state.youtubeCards
                                editor.repairPastes = state.latexAutofix
                                // An accent tint that keeps text, maths and code readable under a selection.
                                editor.highlightColor = palette.primary.copy(alpha = if (dark) .34f else .26f).toArgb()
                                editor.look = look
                                editor.useReadingFont(NativeLiveEditor.readingTypeface(editor.context, state.font) { model.importedFontFile(it) })
                                editor.bind(state.active.content, palette.onSurface.toArgb(), liveSize, state.lineHeight, (if (chromeShown) chromeHeight else 0) + gutter, gutter)
                            },
                            onRelease = { editor ->
                                if (sourceEditor === editor) {
                                    sourceEditor = null
                                    model.editorFocus(false)
                                }
                            },
                        )
                    } }
                    val sourcePane: @Composable () -> Unit = { key(state.active.id) {
                        val id = state.active.id
                        val gutter = with(density) { 20.dp.roundToPx() }
                        val sourceSize = with(density) { (maxOf(16f, state.size) * state.zoom / 100f).sp.toPx() }
                        AndroidView(
                            factory = { context ->
                                NativeLiveEditor(context, { edit(id, it) }, { null }, assetScope = id, sourceMode = true).apply {
                                    setOnKeyListener { _, _, event -> activity.handleShortcut(event) }
                                    setOnDragListener(ExternalDropDragController { handleExternalDrop.value(it) })
                                    setOnFocusChangeListener { view, focused -> model.editorFocus(focused); if (!focused) hideKeyboard(view) }
                                    onPasteImage = { uri, _ -> pasteImage.value(uri) }
                                    onTrigger = { kind, at -> editorTrigger.value(kind, at) }
                                    onPeekLink = { peekLink.value(it) }
                                    this.initialReadingOffset = if (state.restorePosition) readingOffsets.getInt(id).coerceAtMost(state.active.content.length) else null
                                    onReadingOffsetChanged = { offset -> readingOffsets.putInt(id, offset) }
                                    sourceEditor = this
                                }
                            },
                            modifier = Modifier.fillMaxSize(),
                            update = { editor ->
                                editor.youtubeCards = state.youtubeCards
                                editor.repairPastes = state.latexAutofix
                                // An accent tint that keeps text, maths and code readable under a selection.
                                editor.highlightColor = palette.primary.copy(alpha = if (dark) .34f else .26f).toArgb()
                                editor.look = LiveLook(palette.onSurface.toArgb(), palette.onSurfaceVariant.copy(alpha = .75f).toArgb(), palette.primary.toArgb(),
                                    palette.surfaceContainerHigh.toArgb(), palette.primaryContainer.copy(alpha = .45f).toArgb(), dark)
                                editor.bind(state.active.content, palette.onSurface.toArgb(),
                                    sourceSize, state.lineHeight, (if (chromeShown) chromeHeight else 0) + gutter, gutter)
                            },
                            onRelease = { editor ->
                                if (sourceEditor === editor) {
                                    sourceEditor = null
                                    model.editorFocus(false)
                                }
                            },
                        )
                    } }
                    val readPane: @Composable () -> Unit = { key(state.active.id) {
                        NativeDocumentRead(
                            note = state.active,
                            chromeHeight = (chromeHeight / density.density).dp,
                            // Zoom magnifies the laid-out page (PDF-like), it never resizes the text.
                            size = maxOf(16f, state.size) * state.zoom / 100f,
                            zoom = state.readerMagnification / 100f,
                            centerLock = state.centerLock,
                            imageAppearance = state.imageAppearance,
                            svgAppearance = state.svgAppearance,
                            onZoom = { model.readerZoom(it * 100f, state.fullscreen) },
                            lineHeight = state.lineHeight,
                            fontFamily = remember(state.font, state.customFonts) { readingFontFamily(state.font) { model.importedFontFile(it) } },
                            widthPercent = state.widthPercent,
                            query = nativeQuery,
                            searchRequest = nativeSearchRequest,
                            searchDirection = nativeSearchDirection,
                            onMatches = { current, total -> findMatches = current to total },
                            jump = nativeHeadingIndex,
                            anchor = state.pendingHeading?.heading ?: nativeAnchor,
                            onJumped = {
                                nativeHeadingIndex = null
                                nativeAnchor = null
                                state.pendingHeading?.let { model.consumePendingHeading(it.token) }
                            },
                            onOutline = { if (!split) model.outline(state.active.id, it) },
                            dark = dark,
                            openAsset = { source -> runCatching { model.resolveReaderAsset(state.active.id, source).second }.getOrNull() },
                            runPython = { code -> PythonCellRunner.run(activity.application, scope, code) },
                            span = readSpan,
                            openViewer = { viewer = it },
                            onLink = { followLink.value(it) },
                            peekLink = { peekLink.value(it) },
                            presentSteps = { stepPresentation = it },
                            motion = motion && viewer == null && stepPresentation == null && !modalOpen && !commandPalette,
                            initialReadingOffset = initialReadingOffset,
                            linkedReadingOffset = readerFollowOffset.takeIf { split && it >= 0 },
                            onReadingOffsetChanged = { offset ->
                                readingOffsets.putInt(state.active.id, offset)
                                if (split) editorFollowOffset = offset
                            },
                        )
                    } }
                    if (split) {
                        Row(Modifier.fillMaxSize()) {
                            Box(Modifier.weight(1f).fillMaxHeight()) { livePane() }
                            VerticalDivider(Modifier.fillMaxHeight(), color = palette.outlineVariant)
                            Box(Modifier.weight(1f).fillMaxHeight()) { readPane() }
                        }
                    } else if (nativeLive) Box(Modifier.fillMaxSize()) { livePane(); EditorScrollbar(sourceEditor, (chromeHeight / density.density).dp) }
                    else if (nativeSource) Box(Modifier.fillMaxSize()) { sourcePane(); EditorScrollbar(sourceEditor, (chromeHeight / density.density).dp) }
                    else if (nativeRead) readPane()
                    else EmptyWorkspace(chromeHeight = (chromeHeight / density.density).dp, motion = motion,
                        onNew = { placeholder?.let { revealedBlank = it.id } ?: model.newNote() }, onOpen = { open.launch(noteOpenMimeTypes()) },
                        onFolder = { scope.launch { drawer.open() } })
                    SnackbarHost(snackbar, Modifier.align(Alignment.BottomCenter).safeDrawingPadding())
                    val menuRequest = editorMenu
                    val menuEditor = sourceEditor
                    val menuQuery = remember(menuRequest, state.active.content, editorCaretTick) {
                        if (menuRequest == null || menuEditor == null) null
                        else menuEditor.text?.let { editorMenuQuery(it, menuRequest, menuEditor.selectionEnd) }
                    }
                    LaunchedEffect(menuRequest, menuQuery) { if (menuRequest != null && menuQuery == null) editorMenu = null }
                    val labelOf: (SlashCommand) -> String = { command ->
                        if (command.level > 0) activity.getString(command.label, command.level) else activity.getString(command.label)
                    }
                    val suggestions = remember(menuRequest?.kind, menuQuery, folderTree, state.tabs.size) {
                        when {
                            menuRequest == null || menuQuery == null -> emptyList()
                            menuRequest.kind == "slash" -> slashMatches(menuQuery, labelOf).map { EditorSuggestion("slash:${it.id}", labelOf(it), null, it.icon) }
                            else -> {
                                val notes = (folderTree?.notes.orEmpty().map { noteStem(it.name) to it.relative } +
                                    state.tabs.map { noteStem(it.name) to (it.relative ?: it.name) }).filter { it.first.isNotBlank() }
                                val found = wikilinkSuggestions(menuQuery, notes, MarkdownEditing::fuzzy)
                                    .map { (name, path) -> EditorSuggestion("note:$path", name, path.takeIf { it != name && it.substringBeforeLast('.') != name }, WIKILINK_NOTE_ICON) }
                                val exact = found.any { it.title.equals(menuQuery.trim(), ignoreCase = true) }
                                if (menuQuery.isBlank() || exact) found
                                else found + EditorSuggestion("create:${menuQuery.trim()}", activity.getString(R.string.wikilink_create, menuQuery.trim()), null, WIKILINK_CREATE_ICON)
                            }
                        }
                    }
                    EditorSuggestionMenu(menuRequest != null && nativeEditor, suggestions, motion, modifier = Modifier.align(Alignment.BottomCenter), onPick = { picked ->
                        val editor = sourceEditor
                        val request = editorMenu
                        val editable = editor?.text
                        editorMenu = null
                        if (editor == null || request == null || editable == null) return@EditorSuggestionMenu
                        val caret = editor.selectionEnd.coerceIn(request.anchor, editable.length)
                        when {
                            picked.key.startsWith("slash:") -> {
                                val command = SLASH_COMMANDS.first { it.id == picked.key.removePrefix("slash:") }
                                editable.replace(request.anchor - 1, caret, command.insert)
                                editor.setSelection((request.anchor - 1 + command.insert.length - command.caretBack).coerceIn(0, editable.length))
                                if (command.id == "picture") { imageNote = state.active.id; imagePicker.launch(arrayOf("image/*")) }
                                if (command.id == "wikilink") editorTrigger.value("wikilink", editor.selectionStart)
                            }
                            else -> {
                                val name = if (picked.key.startsWith("create:")) picked.key.removePrefix("create:") else picked.title
                                val closed = editable.length >= caret + 2 && editable.substring(caret, caret + 2) == "]]"
                                editable.replace(request.anchor, caret, if (closed) name else "$name]]")
                                editor.setSelection((request.anchor + name.length + 2).coerceAtMost(editable.length))
                                if (picked.key.startsWith("create:") && state.folder != null) model.createFolderNote(state.folderRelative, name)
                            }
                        }
                    })
                    if (state.busy) Surface(color = palette.surface.copy(alpha = .96f), modifier = Modifier.fillMaxSize()) { Column(Modifier.fillMaxSize(), verticalArrangement = Arrangement.Center, horizontalAlignment = Alignment.CenterHorizontally) { if(motion) LoadingIndicator() else Icon(Icons.Rounded.Description,null,Modifier.size(48.dp),tint=palette.primary); Spacer(Modifier.height(16.dp)); Text(stringResource(R.string.preparing_document)) } }
                }
                if (showFormattingBar) KeyboardFormattingBar(onFormat = { triggerFormat.value(it) }) }
            }
        }
    }
    if (nativeEditor && nativeFindOpen && !nativeReplaceOpen) {
        // Live and Source share Read's find bar; replace keeps its dialog.
        LaunchedEffect(nativeQuery, FindOptions.matchCase, FindOptions.wholeWord, FindOptions.regex) { findMatches = sourceEditor?.findInBar(nativeQuery, 0) ?: (0 to 0) }
        NativeReadFindBar(nativeQuery, { nativeQuery = it }, findMatches.first, findMatches.second,
            { direction -> findMatches = sourceEditor?.findInBar(nativeQuery, direction) ?: (0 to 0) },
            { sourceEditor?.endFind(nativeQuery); nativeFindOpen = false; nativeQuery = "" })
    } else if (nativeEditor && nativeFindOpen) {
        NativeSourceFindDialog(nativeQuery, { nativeQuery = it }, nativeReplaceOpen,
            onFind = { sourceEditor?.find(nativeQuery, 1) == true },
            onReplace = { sourceEditor?.replaceMatch(nativeQuery, it) == true },
            onReplaceAll = { sourceEditor?.replaceAll(nativeQuery, it) ?: 0 },
            onDismiss = { nativeFindOpen = false })
    } else if (nativeRead && nativeFindOpen) {
        NativeReadFindBar(nativeQuery, { nativeQuery = it; nativeSearchRequest = 0 }, findMatches.first, findMatches.second,
            { direction -> nativeSearchDirection = direction; nativeSearchRequest++ }, { nativeFindOpen = false; nativeQuery = "" })
    }
    // A GIF opened from another app plays in the viewer; shared pictures
    // are stored with the open note and inserted at its caret.
    LaunchedEffect(activity.incomingPicture) {
        val incoming = activity.incomingPicture ?: return@LaunchedEffect
        activity.incomingPicture = null
        when (incoming) {
            is IncomingPicture.View -> viewer = ViewerRequest(incoming.name) { maxSide ->
                decodeViewerContent({ activity.contentResolver.openGuardedInputStream(incoming.uri) ?: error("unreadable") }, incoming.mime, maxSide)
            }
            is IncomingPicture.Share -> {
                imageNote = state.active.id
                model.importDropped(incoming.uris, imageNote) { images -> images?.let { insertImages.value(it) } }
            }
        }
    }
    // Closing a note frees its formulas, figures and pictures at once rather
    // than leaving them in the shared cache until it fills.
    var tabIds by remember { mutableStateOf(state.tabs.map { it.id }.toSet()) }
    LaunchedEffect(state.tabs) {
        val now = state.tabs.map { it.id }.toSet()
        if ((tabIds - now).isNotEmpty()) Pictures.evictAll()
        tabIds = now
    }
    stepPresentation?.let { request -> StepPresenter(request, motion && viewer == null) { stepPresentation = null } }
    // The viewer fades in over the note; its last picture stays while it fades out.
    var shownViewer by remember { mutableStateOf<ViewerRequest?>(null) }
    if (viewer != null) shownViewer = viewer
    AnimatedVisibility(viewer != null, enter = fadeIn(tween(if (motion) 180 else 0)) + scaleIn(tween(if (motion) 220 else 0), initialScale = 0.94f),
        exit = fadeOut(tween(if (motion) 160 else 0)) + scaleOut(tween(if (motion) 160 else 0), targetScale = 0.96f)) {
        shownViewer?.let { request -> ImmersiveViewer(request, motion) { viewer = null } }
    }
    LaunchedEffect(viewer) { if (viewer == null) { kotlinx.coroutines.delay(400); if (viewer == null) shownViewer = null } }
    linkPeek?.let { peek ->
        LinkPeekCard(peek, onOpen = { linkPeek = null; followLink.value(peek.target) }, onDismiss = { linkPeek = null })
    }
    if (settings) {
        BackHandler { if (settingsSection != null) settingsSection = null else { settings = false; settingsSection = null } }
        Surface(Modifier.fillMaxSize(), color = palette.surface) { Column(Modifier.fillMaxSize().safeDrawingPadding()) {
            TopAppBar(title = { Text(settingsSection?.let { stringResource(settingsSectionTitle(it)) } ?: stringResource(R.string.settings), Modifier.semantics { heading() }) }, navigationIcon = { IconButton(onClick = { if (settingsSection != null) settingsSection = null else { settings = false; settingsSection = null } }) { Icon(Icons.AutoMirrored.Rounded.ArrowBack, stringResource(R.string.back)) } })
            Settings(state, model, activity, noteLocation, settingsSection, { settingsSection = it }, {noteFolder.launch(noteLocation.takeIf{it.isNotBlank()}?.let(android.net.Uri::parse))}, {model.recoverDeletedDraft();settings=false;settingsSection=null}, {themePicker.launch(arrayOf("application/json","text/plain","application/octet-stream"))}, {themeExport.launch("My theme.supermd-theme.json")}, {settings=false;settingsSection=null;scope.launch {
                runCatching { withContext(Dispatchers.IO) { activity.assets.open("bundled/THEMING.md").bufferedReader().use { it.readText() } } }
                    .onSuccess { model.newNote(activity.getString(R.string.theme_guide), it) }.onFailure { model.fail(activity.getString(R.string.theme_guide_missing)) }
            }}) {fontPicker.launch(arrayOf("font/ttf","font/otf","application/x-font-ttf","application/vnd.ms-opentype","application/octet-stream"))}
        } }
    }
    FolderActionDialogs(
        state = state,
        model = model,
        createRequest = createFolderRequest,
        onDismissCreate = { createFolderRequest = null },
        onNoteCreated = { scope.launch { drawer.close() } },
        renameTarget = renameFolderTarget,
        onDismissRename = { renameFolderTarget = null },
    )
    // Long forms must not strand their primary action below a half-open sheet.
    if (renaming) {
        val activeRenameKey = "${state.active.id}\n${state.active.name}"
        val initialStem = remember(state.active.id, state.active.name, pendingRenameKey, pendingRenameInput) {
            if (pendingRenameKey == activeRenameKey && pendingRenameInput != null) {
                pendingRenameInput!!
            } else if (noteExtension(state.active.name).isNotEmpty()) {
                noteStem(state.active.name)
            } else {
                state.active.name
            }
        }
        var name by rememberSaveable(state.active.id, state.active.name, pendingRenameInput) { mutableStateOf(initialStem) }
        var renameError by remember(state.active.id, state.active.name) { mutableStateOf<String?>(null) }
        var renameBusy by remember(state.active.id, state.active.name) { mutableStateOf(false) }
        AlertDialog(
            onDismissRequest = {
                if (!renameBusy) {
                    if (pendingRenameKey == activeRenameKey) {
                        pendingRenameKey = null
                        pendingRenameInput = null
                    }
                    renaming = false
                }
            },
            title = { Text(stringResource(R.string.rename_note)) },
            text = {
                OutlinedTextField(
                    value = name,
                    onValueChange = { name = it; renameError = null },
                    enabled = !renameBusy,
                    singleLine = true,
                    isError = renameError != null,
                    label = { Text(stringResource(R.string.note_name)) },
                    supportingText = renameError?.let { err -> { Text(err, color = MaterialTheme.colorScheme.error) } },
                )
            },
            confirmButton = {
                TextButton(
                    onClick = {
                        val targetId = state.active.id
                        val submittedName = name
                        renameBusy = true
                        renameError = null
                        model.rename(targetId, submittedName, showGlobalError = false) { ok, err ->
                            renameBusy = false
                            if (ok) {
                                if (pendingRenameKey == activeRenameKey) {
                                    pendingRenameKey = null
                                    pendingRenameInput = null
                                }
                                renaming = false
                            } else if (err == DOCUMENT_ACCESS_MESSAGE || model.documentAccessRequests.value?.noteId == targetId) {
                                pendingRenameKey = activeRenameKey
                                pendingRenameInput = submittedName
                                renaming = false
                            } else {
                                renameError = err
                            }
                        }
                    },
                    enabled = !renameBusy && name.isNotBlank(),
                ) { Text(stringResource(R.string.rename)) }
            },
            dismissButton = {
                TextButton(
                    enabled = !renameBusy,
                    onClick = {
                        if (pendingRenameKey == activeRenameKey) {
                            pendingRenameKey = null
                            pendingRenameInput = null
                        }
                        renaming = false
                    },
                ) { Text(stringResource(R.string.cancel)) }
            },
        )
    }
    if (commandPalette) {
        val entries = buildList {
            fun command(id: String, label: Int, run: () -> Unit) {
                add(PaletteEntry(id, activity.getString(label), run = run))
            }
            command("new", R.string.new_tab) { model.newNote() }
            command("open", R.string.open_note) { open.launch(noteOpenMimeTypes()) }
            command("search", R.string.search_across_notes) { model.openFolderSearch() }
            if (nativeSurface) {
                command("find", R.string.find_in_note) { activity.openReaderFind?.invoke(false) }
                command("save", R.string.save_note, saveAction)
                command("export", R.string.export) { sharing = false; exporting = true }
                command("repair", R.string.fix_latex) { fixLatex(state.active) }
                command("contents", R.string.show_contents) { contentsShown = true }
            }
            command("settings", R.string.settings) { settingsSection = null; settings = true }
            state.tabs.forEach { note -> add(PaletteEntry("tab:${note.id}", note.name) { model.select(note.id) }) }
            val openUris = state.tabs.mapNotNullTo(HashSet()) { it.uri }
            val recentNotes = recent.distinctBy { it.uri }.take(30)
            recentNotes.forEach { note ->
                if (openUris.add(note.uri)) {
                    add(PaletteEntry("note:${note.uri}", note.name, note.relative?.substringBeforeLast('/', "")?.takeIf(String::isNotBlank)) {
                        activity.requestOpen(android.net.Uri.parse(note.uri), note.relative)
                    })
                }
            }
            folderTree?.notes.orEmpty().forEach { note ->
                if (!note.directory && openUris.add(note.uri)) {
                    add(PaletteEntry("note:${note.uri}", note.name, note.relative.substringBeforeLast('/', "").takeIf(String::isNotBlank)) {
                        activity.requestOpen(android.net.Uri.parse(note.uri), note.relative)
                    })
                }
            }
        }
        CommandPalette(entries) { commandPalette = false }
    }
    statistics?.let { counts ->
        AlertDialog(onDismissRequest = { statistics = null }, title = { Text(stringResource(R.string.note_statistics)) },
            text = { Text(stringResource(R.string.note_statistics_counts, counts.words, counts.characters, counts.minutes)) },
            confirmButton = { TextButton(onClick = { statistics = null }) { Text(stringResource(R.string.close)) } })
    }
    repairReview?.let { (note, review) ->
        FormulaRepairReview(review, onDismiss = { repairReview = null }) { indices ->
            repairReview = null
            scope.launch {
                try {
                    val request = JSONObject().put("action", "latex_apply").put("repairIndices", JSONArray(indices))
                    val fixed = activity.nativeAgent(request, note.content)
                    if (model.state.value.tabs.firstOrNull { it.id == note.id }?.content != note.content) {
                        model.notify(activity.getString(R.string.repair_note_changed))
                        return@launch
                    }
                    edit(note.id, fixed.getString("patchedContent"))
                    val count = indices.size
                    model.notify(activity.resources.getQuantityString(R.plurals.fixed_formulas, count, count))
                } catch (error: kotlinx.coroutines.CancellationException) {
                    throw error
                } catch (error: Exception) {
                    model.fail(activity.getString(R.string.could_not_fix_formulas, error.message.orEmpty()))
                }
            }
        }
    }
    if (exporting) ModalBottomSheet(onDismissRequest = { exporting = false }, sheetState = rememberBottomSheetState(initialValue = SheetValue.Hidden, enabledValues = setOf(SheetValue.Hidden, SheetValue.Expanded))) { ExportSettings(state.pdf, model::pdf, sharing = sharing, fonts = state.customFonts, noteLocation = noteLocation) { format ->
        exporting = false
        if (format == "obsidian") {
            model.exportObsidian(state.active, sharing)
        } else if (format in listOf("md", "mdzip")) {
            val archive = format == "mdzip"
            if (model.prepareMarkdownExport(sharing, archive)) model.exportMarkdown(state.active, archive)
        } else if (sharing) {
            if (model.prepareShare(format)) {
                if (format == "pdf") renderNativePdf(state.active, state.pdf) else model.exportPortable()
            }
        } else {
            val stem = noteStem(state.active.name).ifBlank { "Untitled" }
            if (format == "smd") portable.launch("$stem.reze") else pdf.launch("$stem.pdf")
        }
    } }
    if (!accessPickerShowing) accessRequest?.let { request ->
        AlertDialog(onDismissRequest = model::dismissDocumentAccess,
            title = { Text(stringResource(if (request.assetSource == null) R.string.restore_file_access else R.string.allow_linked_access)) },
            text = { Column(verticalArrangement = Arrangement.spacedBy(12.dp)) {
                Text(request.name, style = MaterialTheme.typography.titleSmall)
                Text(request.detail?.let(::localizedAccessMessage)?.let { stringResource(it) } ?: request.detail ?: stringResource(if(request.assetSource == null) R.string.document_access_message else R.string.linked_access_message))
                if (request.assetSource == null && request.noteId == state.active.id) TextButton(onClick = {
                    model.dismissDocumentAccess()
                    model.beginSaveAs()
                }) { Text(stringResource(R.string.save_copy_instead)) }
            } },
            confirmButton = { TextButton(onClick = { accessPickerShowing = true; accessPicker.launch(android.net.Uri.parse(request.uri)) }) { Text(stringResource(if(request.assetSource == null) R.string.choose_original_file else R.string.choose_linked_file)) } },
            dismissButton = { TextButton(onClick = model::dismissDocumentAccess) { Text(stringResource(R.string.not_now)) } })
    }
    if (!workspaceFolderPickerShowing) state.folderAccessPrompt?.let { prompt ->
        AlertDialog(
            onDismissRequest = model::dismissWorkspaceFolderPrompt,
            title = { Text(stringResource(R.string.folder_access_title)) },
            text = {
                Column(verticalArrangement = Arrangement.spacedBy(12.dp)) {
                    Text(prompt.noteName, style = MaterialTheme.typography.titleSmall)
                    Text(stringResource(R.string.folder_access_body, prompt.target))
                }
            },
            confirmButton = {
                TextButton(onClick = {
                    workspaceFolderPickerShowing = true
                    workspaceFolderPicker.launch(prompt.initialUri)
                }) { Text(stringResource(R.string.choose_folder)) }
            },
            dismissButton = {
                TextButton(onClick = model::dismissWorkspaceFolderPrompt) { Text(stringResource(R.string.not_now)) }
            },
        )
    }
    if (folderSearch.visible) {
        BackHandler { model.cancelWorkspaceSearch() }
        FolderSearchModal(
            state = folderSearch,
            hasFolder = state.folder != null,
            onUpdate = model::updateFolderSearch,
            onSelect = model::openSearchMatch,
            onDismiss = model::cancelWorkspaceSearch,
        )
    }
    state.pendingCloseNote?.let { note ->
        AlertDialog(
            onDismissRequest = model::dismissCloseConfirmation,
            title = { Text(stringResource(R.string.save_changes_title, note.name)) },
            text = { Text(stringResource(R.string.save_changes_body)) },
            confirmButton = {
                Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                    TextButton(onClick = { model.resolveCloseConfirmation("discard") }) { Text(stringResource(R.string.discard)) }
                    Button(onClick = { model.resolveCloseConfirmation("save") }) { Text(stringResource(R.string.save)) }
                }
            },
            dismissButton = {
                TextButton(onClick = { model.resolveCloseConfirmation("cancel") }) { Text(stringResource(R.string.cancel)) }
            },
        )
    }
    state.pendingSaveConflictNote?.let { note ->
        AlertDialog(
            onDismissRequest = model::dismissSaveConflict,
            icon = { Icon(painterResource(R.drawable.symbol_warning), null, tint = MaterialTheme.colorScheme.error) },
            title = { Text(stringResource(R.string.changed_on_disk_title, note.name)) },
            text = { Text(stringResource(R.string.changed_on_disk_body)) },
            confirmButton = {
                Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                    TextButton(onClick = { model.resolveSaveConflict("overwrite") }) { Text(stringResource(R.string.overwrite)) }
                    Button(onClick = { model.resolveSaveConflict("save_as") }) { Text(stringResource(R.string.save_as)) }
                }
            },
            dismissButton = {
                TextButton(onClick = { model.resolveSaveConflict("cancel") }) { Text(stringResource(R.string.cancel)) }
            },
        )
    }
    state.error?.let { AlertDialog(onDismissRequest = model::dismissError, title = { Text(stringResource(R.string.couldnt_finish)) }, text = { Text(it, Modifier.heightIn(max = 360.dp).verticalScroll(rememberScrollState())) }, confirmButton = { TextButton(onClick = model::dismissError) { Text(stringResource(R.string.ok)) } }) }
    if (!state.welcomed) WelcomeSetup(state, model) { model.welcomeDone(); open.launch(noteOpenMimeTypes()) }
}

/**
 * The snippet without Markdown markers (**, __, `, leading >, #, - ), with the
 * match range moved to follow, so results read like the note in Read.
 */
internal fun plainSnippet(snippet: String, start: Int, end: Int): Triple<String, Int, Int> {
    val out = StringBuilder(snippet.length)
    var from = -1; var to = -1
    var i = 0
    // Leading block markers (after an optional ellipsis).
    val lead = Regex("^(…\\s*)?((>\\s*)+(\\[![A-Za-z]+\\][+-]?\\s*)?|#{1,6}\\s+|[-*+]\\s+(\\[[ xX]\\]\\s+)?|\\d+[.)]\\s+)").find(snippet)
    if (lead != null) {
        lead.groups[1]?.let { out.append(it.value) }
        i = lead.range.last + 1
        if (start < i) from = 0
        if (end <= i) to = 0
    }
    while (i <= snippet.length) {
        if (i == start && from < 0) from = out.length
        if (i == end && to < 0) to = out.length
        if (i == snippet.length) break
        val two = if (i + 1 < snippet.length) snippet.substring(i, i + 2) else ""
        val inside = i in start until end
        when {
            !inside && (two == "**" || two == "__") -> i += 2
            !inside && snippet[i] == '`' -> i += 1
            else -> { out.append(snippet[i]); i++ }
        }
    }
    if (from < 0) from = 0
    if (to < from) to = from
    return Triple(out.toString(), from, to.coerceAtMost(out.length))
}

internal fun buildHighlightedSnippet(
    snippet: String,
    matchStart: Int,
    matchEnd: Int,
    highlightColor: Color,
): AnnotatedString {
    val safeStart = clampUtf16Boundary(snippet, matchStart)
    val safeEnd = clampUtf16Boundary(snippet, matchEnd).coerceAtLeast(safeStart)
    if (safeEnd <= safeStart) return AnnotatedString(snippet)
    return buildAnnotatedString {
        append(snippet.substring(0, safeStart))
        withStyle(
            SpanStyle(
                background = Color(0xFFF6C945).copy(alpha = 0.55f),
                fontWeight = FontWeight.SemiBold,
            ),
        ) {
            append(snippet.substring(safeStart, safeEnd))
        }
        append(snippet.substring(safeEnd))
    }
}

internal suspend fun scrollFolderSearchItemIntoView(listState: LazyListState, targetIndex: Int, itemSpacingPx: Int) {
    if (targetIndex < 0) return
    val layoutInfo = listState.layoutInfo
    val visibleItems = layoutInfo.visibleItemsInfo
    if (visibleItems.isEmpty()) {
        listState.scrollToItem(targetIndex)
        return
    }
    val startOffset = layoutInfo.viewportStartOffset
    val endOffset = layoutInfo.viewportEndOffset
    val existing = visibleItems.firstOrNull { it.index == targetIndex }
    if (existing != null) {
        if (existing.offset < startOffset) {
            listState.scrollBy((existing.offset - startOffset).toFloat())
        } else if (existing.offset + existing.size > endOffset) {
            listState.scrollBy(((existing.offset + existing.size) - endOffset).toFloat())
        }
        return
    }
    val firstVisible = visibleItems.first()
    val lastVisible = visibleItems.last()
    if (targetIndex < firstVisible.index) {
        listState.scrollToItem(targetIndex)
        return
    }
    if (targetIndex == lastVisible.index + 1 && endOffset > startOffset) {
        val clipDelta = (lastVisible.offset + lastVisible.size - endOffset).coerceAtLeast(0)
        listState.scrollBy((clipDelta + lastVisible.size + itemSpacingPx).toFloat())
        val after = listState.layoutInfo.visibleItemsInfo.firstOrNull { it.index == targetIndex }
        if (after != null) {
            val afterEnd = listState.layoutInfo.viewportEndOffset
            if (after.offset + after.size > afterEnd) {
                listState.scrollBy(((after.offset + after.size) - afterEnd).toFloat())
            }
            return
        }
    }
    listState.scrollToItem(targetIndex)
}

@Composable internal fun FolderSearchModal(
    state: FolderSearchState,
    hasFolder: Boolean,
    onUpdate: (String, Boolean, Boolean) -> Unit,
    onSelect: (FolderSearchMatch) -> Unit,
    onDismiss: () -> Unit,
) {
    val focusRequester = remember { FocusRequester() }
    val listState = rememberLazyListState()
    val density = LocalDensity.current
    val itemSpacingPx = with(density) { 6.dp.roundToPx() }
    var selectedIndex by remember(state.query, state.caseSensitive, state.includeDiagrams) { mutableIntStateOf(0) }
    var stepNonce by remember { mutableIntStateOf(0) }
    val activeSelectedIndex = if (state.matches.isEmpty()) 0 else selectedIndex.coerceIn(0, state.matches.lastIndex)
    if (state.matches.isNotEmpty() && selectedIndex != activeSelectedIndex) {
        selectedIndex = activeSelectedIndex
    }
    val highlightColor = MaterialTheme.colorScheme.primary
    LaunchedEffect(Unit) { runCatching { focusRequester.requestFocus() } }
    LaunchedEffect(state.query, state.caseSensitive, state.includeDiagrams) {
        if (listState.firstVisibleItemIndex != 0 || listState.firstVisibleItemScrollOffset != 0) {
            listState.scrollToItem(0)
        }
    }
    LaunchedEffect(stepNonce) {
        if (stepNonce > 0 && state.matches.isNotEmpty()) {
            scrollFolderSearchItemIntoView(listState, activeSelectedIndex, itemSpacingPx)
        }
    }
    Dialog(
        onDismissRequest = onDismiss,
        properties = DialogProperties(usePlatformDefaultWidth = false),
    ) {
        Surface(
            shape = RoundedCornerShape(28.dp),
            color = MaterialTheme.colorScheme.surface,
            tonalElevation = 0.dp,
            shadowElevation = 12.dp,
            modifier = Modifier
                // Nearly full screen on a phone, above the keyboard: results get
                // the room GTK's search pane has, instead of a small box.
                .widthIn(max = 720.dp)
                .fillMaxWidth(0.96f)
                .imePadding()
                .fillMaxHeight(0.92f)
                .onPreviewKeyEvent { event ->
                    if (event.type != KeyEventType.KeyDown) return@onPreviewKeyEvent false
                    when (event.key) {
                        Key.Escape -> { onDismiss(); true }
                        Key.DirectionDown -> {
                            if (state.matches.isNotEmpty()) {
                                selectedIndex = (activeSelectedIndex + 1).coerceAtMost(state.matches.lastIndex)
                                stepNonce++
                            }
                            true
                        }
                        Key.DirectionUp -> {
                            if (state.matches.isNotEmpty()) {
                                selectedIndex = (activeSelectedIndex - 1).coerceAtLeast(0)
                                stepNonce++
                            }
                            true
                        }
                        Key.Enter, Key.NumPadEnter -> {
                            state.matches.getOrNull(activeSelectedIndex)?.let(onSelect)
                            true
                        }
                        else -> false
                    }
                },
        ) {
            val ink = MaterialTheme.colorScheme.onSurface
            val page = MaterialTheme.colorScheme.surface
            // Tints made from the theme's own ink and accent, so every theme
            // (custom ones included) gets the same quiet contrast.
            val field = ink.copy(alpha = .07f).compositeOver(page)
            Column(Modifier.padding(horizontal = 16.dp, vertical = 14.dp), verticalArrangement = Arrangement.spacedBy(10.dp)) {
                Row(verticalAlignment = Alignment.CenterVertically) {
                    Column(Modifier.weight(1f).padding(start = 8.dp)) {
                        Text(stringResource(R.string.search_across_notes), Modifier.semantics { heading() }, style = MaterialTheme.typography.titleLarge)
                        Text(
                            stringResource(if (hasFolder) R.string.search_scope_folder else R.string.search_scope_no_folder),
                            style = MaterialTheme.typography.bodySmall,
                            color = MaterialTheme.colorScheme.onSurfaceVariant,
                            maxLines = 1, overflow = TextOverflow.Ellipsis,
                        )
                    }
                    IconButton(onClick = onDismiss) { Icon(Icons.Rounded.Close, stringResource(R.string.close)) }
                }
                Row(
                    Modifier.fillMaxWidth().height(52.dp).clip(RoundedCornerShape(26.dp)).background(field).padding(start = 16.dp, end = 4.dp),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    Icon(Icons.Rounded.Search, null, tint = MaterialTheme.colorScheme.onSurfaceVariant)
                    Box(Modifier.weight(1f).padding(horizontal = 12.dp), contentAlignment = Alignment.CenterStart) {
                        if (state.query.isEmpty()) Text(stringResource(R.string.search_placeholder), color = MaterialTheme.colorScheme.onSurfaceVariant, style = MaterialTheme.typography.bodyLarge)
                        androidx.compose.foundation.text.BasicTextField(
                            value = state.query,
                            onValueChange = { onUpdate(it, state.caseSensitive, state.includeDiagrams) },
                            singleLine = true,
                            textStyle = MaterialTheme.typography.bodyLarge.copy(color = ink),
                            cursorBrush = androidx.compose.ui.graphics.SolidColor(MaterialTheme.colorScheme.primary),
                            modifier = Modifier.fillMaxWidth().focusRequester(focusRequester),
                        )
                    }
                    if (state.query.isNotEmpty()) {
                        IconButton(onClick = { onUpdate("", state.caseSensitive, state.includeDiagrams) }) {
                            Icon(Icons.Rounded.Close, stringResource(R.string.clear_query), tint = MaterialTheme.colorScheme.onSurfaceVariant)
                        }
                    }
                }
                Row(
                    Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.spacedBy(8.dp),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    FilterChip(
                        selected = state.caseSensitive,
                        onClick = { onUpdate(state.query, !state.caseSensitive, state.includeDiagrams) },
                        label = { Text(stringResource(R.string.match_case)) },
                    )
                    FilterChip(
                        selected = state.includeDiagrams,
                        onClick = { onUpdate(state.query, state.caseSensitive, !state.includeDiagrams) },
                        label = { Text(stringResource(R.string.diagrams)) },
                    )
                    Spacer(Modifier.weight(1f))
                    if (state.query.isNotEmpty()) {
                        Text(
                            if (state.scanning) stringResource(R.string.search_scanning, state.matches.size, state.scannedFiles)
                            else stringResource(R.string.search_results, state.matches.size, if (state.truncated) "+" else "", state.scannedFiles),
                            style = MaterialTheme.typography.labelSmall,
                            color = MaterialTheme.colorScheme.onSurfaceVariant,
                        )
                    }
                }
                if (state.scanning) LinearProgressIndicator(Modifier.fillMaxWidth())
                if (state.query.isEmpty()) {
                    Text(
                        stringResource(R.string.search_hint),
                        style = MaterialTheme.typography.bodySmall,
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                        modifier = Modifier.padding(vertical = 12.dp),
                    )
                } else if (!state.scanning && state.matches.isEmpty()) {
                    Text(
                        stringResource(R.string.no_matches_found),
                        style = MaterialTheme.typography.bodyMedium,
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                        modifier = Modifier.padding(vertical = 16.dp),
                    )
                } else {
                    LazyColumn(
                        state = listState,
                        modifier = Modifier.weight(1f, fill = false).testTag("folderSearchResults"),
                        verticalArrangement = Arrangement.spacedBy(2.dp),
                    ) {
                        items(state.matches.size, key = { state.matches[it].key }) { index ->
                            val match = state.matches[index]
                            val isSelected = index == activeSelectedIndex
                            // Grouped by note, as on GTK: the name heads its first match only.
                            val firstOfFile = index == 0 || state.matches[index - 1].relative != match.relative
                            if (firstOfFile) {
                                val count = remember(state.matches, match.relative) { state.matches.count { it.relative == match.relative } }
                                Row(Modifier.fillMaxWidth().padding(start = 8.dp, end = 8.dp, top = if (index == 0) 4.dp else 14.dp, bottom = 4.dp),
                                    verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                                    Icon(Icons.Rounded.Description, null, Modifier.size(18.dp), tint = MaterialTheme.colorScheme.primary)
                                    Text(match.relative, style = MaterialTheme.typography.titleSmall, color = MaterialTheme.colorScheme.primary, maxLines = 1, overflow = TextOverflow.Ellipsis, modifier = Modifier.weight(1f))
                                    if (match.dirty) Text(stringResource(R.string.edited), style = MaterialTheme.typography.labelSmall, color = MaterialTheme.colorScheme.primary)
                                    Text("$count", style = MaterialTheme.typography.labelMedium, color = MaterialTheme.colorScheme.onSurfaceVariant,
                                        modifier = Modifier.clip(RoundedCornerShape(10.dp)).background(field).padding(horizontal = 8.dp, vertical = 2.dp))
                                }
                            }
                            val annotatedSnippet = remember(match.snippet, match.matchStart, match.matchEnd, highlightColor) {
                                val (text, from, to) = plainSnippet(match.snippet, match.matchStart, match.matchEnd)
                                buildHighlightedSnippet(text, from, to, highlightColor)
                            }
                            val lastOfFile = index == state.matches.lastIndex || state.matches[index + 1].relative != match.relative
                            val outer = 18.dp; val inner = 4.dp
                            Surface(
                                shape = RoundedCornerShape(if (firstOfFile) outer else inner, if (firstOfFile) outer else inner, if (lastOfFile) outer else inner, if (lastOfFile) outer else inner),
                                color = if (isSelected) MaterialTheme.colorScheme.primary.copy(alpha = .16f).compositeOver(page) else field,
                                modifier = Modifier
                                    .fillMaxWidth()
                                    .testTag("folderSearchMatch:$index")
                                    .semantics { selected = isSelected }
                                    .clickable { onSelect(match) },
                            ) {
                                // Line number beside the snippet, so each hit is one compact row.
                                Row(Modifier.fillMaxWidth().padding(horizontal = 12.dp, vertical = 10.dp), horizontalArrangement = Arrangement.spacedBy(10.dp)) {
                                    val lineDescription = stringResource(R.string.line_number_description, match.line)
                                    Text(
                                        "${match.line}",
                                        modifier = Modifier.widthIn(min = 28.dp).semantics { contentDescription = lineDescription }.padding(top = 2.dp),
                                        style = MaterialTheme.typography.labelMedium.copy(fontFamily = FontFamily.Monospace),
                                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                                        textAlign = androidx.compose.ui.text.style.TextAlign.End,
                                    )
                                    Text(
                                        text = annotatedSnippet,
                                        style = MaterialTheme.typography.bodyMedium,
                                        maxLines = 3,
                                        overflow = TextOverflow.Ellipsis,
                                        modifier = Modifier.weight(1f),
                                    )
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}

@Composable private fun WelcomeSetup(state: StudioState, model: StudioViewModel, open: () -> Unit) {
    var step by rememberSaveable { mutableIntStateOf(0) }
    AlertDialog(onDismissRequest = {}, icon = { Icon(Icons.AutoMirrored.Rounded.MenuBook, null, Modifier.size(40.dp), tint = MaterialTheme.colorScheme.primary) },
        title = { Text(stringResource(listOf(R.string.welcome_title_1, R.string.welcome_title_2, R.string.welcome_title_3)[step]), Modifier.semantics { heading() }) },
        text = { Column(Modifier.heightIn(max = 420.dp).verticalScroll(rememberScrollState())) {
            Text(stringResource(R.string.step_of, step + 1, 3), style = MaterialTheme.typography.labelLarge, color = MaterialTheme.colorScheme.primary)
            Spacer(Modifier.height(16.dp))
            when (step) {
                0 -> { Text(stringResource(R.string.welcome_body_1a)); Spacer(Modifier.height(16.dp)); Text(stringResource(R.string.welcome_body_1b)) }
                1 -> { Choice(stringResource(R.string.appearance), state.theme, listOf("system" to stringResource(R.string.theme_system), "light" to stringResource(R.string.theme_light), "dark" to stringResource(R.string.theme_dark), "black" to stringResource(R.string.theme_black))) { model.appearance(theme = it) }; Choice(stringResource(R.string.reading_font), state.font, listOf("sans" to stringResource(R.string.font_sans), "serif" to stringResource(R.string.font_serif), "mono" to stringResource(R.string.font_mono))) { model.appearance(font = it) }; SwitchRow(stringResource(R.string.expressive_motion), state.motion) { model.appearance(motion = it) } }
                else -> { Text(stringResource(R.string.welcome_body_3a)); Spacer(Modifier.height(16.dp)); Text(stringResource(R.string.welcome_body_3b), fontWeight = FontWeight.Medium); Spacer(Modifier.height(16.dp)); Text(stringResource(R.string.welcome_body_3c)) }
            }
        } },
        confirmButton = { Button(onClick = { if (step < 2) step++ else model.welcomeDone() }) { Text(stringResource(if (step < 2) R.string.continue_action else R.string.explore_sample)) } },
        dismissButton = { if (step > 0) TextButton(onClick = { if (step == 2) open() else step-- }) { Text(stringResource(if (step == 2) R.string.open_a_note else R.string.back)) } })
}

@Composable private fun ConflictBanner(
    busy: Boolean,
    onSaveAs: () -> Unit,
    onReload: () -> Unit,
    onOverwrite: () -> Unit,
    onHide: () -> Unit,
) {
    val palette = MaterialTheme.colorScheme
    Surface(
        color = palette.errorContainer,
        contentColor = palette.onErrorContainer,
        shape = RoundedCornerShape(16.dp),
        modifier = Modifier.fillMaxWidth().padding(horizontal = 12.dp, vertical = 6.dp),
    ) {
        Column(Modifier.fillMaxWidth().padding(horizontal = 14.dp, vertical = 10.dp), verticalArrangement = Arrangement.spacedBy(6.dp)) {
            Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(10.dp)) {
                Icon(painterResource(R.drawable.symbol_warning), null, Modifier.size(20.dp), tint = palette.onErrorContainer)
                Column(Modifier.weight(1f)) {
                    Text(stringResource(R.string.changed_on_disk), Modifier.semantics { heading() }, style = MaterialTheme.typography.titleSmall)
                    Text(stringResource(R.string.conflict_banner_body), style = MaterialTheme.typography.bodySmall)
                }
                // Hiding keeps the conflict (autosave stays paused); the
                // toolbar's warning button shows this notice again.
                IconButton(onClick = onHide, modifier = Modifier.size(48.dp)) {
                    Icon(painterResource(R.drawable.symbol_close), stringResource(R.string.hide_conflict_notice), Modifier.size(20.dp), tint = palette.onErrorContainer)
                }
            }
            FlowRow(horizontalArrangement = Arrangement.spacedBy(8.dp), verticalArrangement = Arrangement.spacedBy(4.dp)) {
                // Nothing here requests focus; Ctrl+Z reaches the note's history
                // even from a focused button (MainActivity.handleShortcut).
                OutlinedButton(onClick = onReload, enabled = !busy) { Text(stringResource(R.string.reload_from_disk)) }
                FilledTonalButton(onClick = onOverwrite, enabled = !busy) { Text(stringResource(R.string.keep_mine_overwrite)) }
                TextButton(onClick = onSaveAs, enabled = !busy) { Text(stringResource(R.string.save_as)) }
            }
        }
    }
}

@Composable internal fun StudioTopBar(
    noteName: String,
    statusLabel: String,
    fullscreen: Boolean,
    wide: Boolean,
    actualMode: String,
    centerLock: Boolean,
    readerReady: Boolean,
    busy: Boolean,
    menuExpanded: Boolean,
    onMenuExpandedChange: (Boolean) -> Unit,
    onNavigateIcon: () -> Unit,
    onFind: () -> Unit,
    onSave: () -> Unit,
    onExport: () -> Unit,
    onToggleFullscreen: () -> Unit,
    onToggleCenterLock: () -> Unit,
    canReopenClosedTab: Boolean = false,
    onReopenClosedTab: () -> Unit = {},
    onSaveAs: () -> Unit = {},
    onNewWindow: () -> Unit,
    onShare: () -> Unit,
    onInsertMedia: () -> Unit,
    onFixLatex: () -> Unit,
    onNoteStatistics: () -> Unit = {},
    onRename: () -> Unit,
    onSettings: () -> Unit,
    onFolderSearch: () -> Unit = {},
    onCommandPalette: () -> Unit = {},
    onRestoreAccess: (() -> Unit)? = null,
    exportReady: Boolean = readerReady,
    rendererActions: Boolean = true,
    tabs: List<Note> = emptyList(),
    activeTab: String = "",
    onSelectTab: (String) -> Unit = {},
    onCloseTab: (String) -> Unit = {},
    onNewTab: () -> Unit = {},
    conflictedTabIds: Set<String> = emptySet(),
    onShowConflict: (() -> Unit)? = null,
) {
    val palette = MaterialTheme.colorScheme
    var tabMenu by remember { mutableStateOf(false) }
    val context = LocalContext.current
    val backgroundConflicts = if (fullscreen) 0 else backgroundConflictCount(tabs, activeTab, conflictedTabIds)
    val otherConflicted = stringResource(R.string.other_tabs_conflicted)
    // A slim bar: on a phone the open notes are a menu on the title, not a row.
    TopAppBar(
        expandedHeight = 52.dp,
        windowInsets = WindowInsets.statusBarsIgnoringVisibility.union(WindowInsets.displayCutout).only(WindowInsetsSides.Top + WindowInsetsSides.Horizontal),
        colors = TopAppBarDefaults.topAppBarColors(containerColor = Color.Transparent),
        title = {
            Column(
                Modifier
                    .fillMaxWidth()
                    .then(
                        if (onRestoreAccess != null) {
                            Modifier.heightIn(min = 48.dp).clickable(onClick = onRestoreAccess)
                        } else if (tabs.isNotEmpty() && !fullscreen) {
                            Modifier.heightIn(min = 48.dp).clip(RoundedCornerShape(12.dp)).clickable { tabMenu = true }
                        } else {
                            Modifier
                        },
                    ),
                verticalArrangement = Arrangement.Center,
            ) {
                Row(verticalAlignment = Alignment.CenterVertically) {
                    Text(noteName, maxLines = 1, overflow = TextOverflow.Ellipsis, style = MaterialTheme.typography.titleMedium, modifier = Modifier.weight(1f, fill = false))
                    if (tabs.size > 1 && !fullscreen) Text("  ${tabs.size}", style = MaterialTheme.typography.labelMedium, color = palette.primary)
                    // Another note changed on disk: its badge waits in the menu.
                    if (backgroundConflicts > 0) Badge(Modifier.padding(start = 4.dp).semantics { contentDescription = otherConflicted },
                        containerColor = palette.error, contentColor = palette.onError)
                    if (tabs.isNotEmpty() && !fullscreen) Icon(Icons.Rounded.ArrowDropDown, null, Modifier.size(20.dp), tint = palette.onSurfaceVariant)
                }
                Text(statusLabel, maxLines = 1, overflow = TextOverflow.Ellipsis, style = MaterialTheme.typography.labelSmall, color = palette.onSurfaceVariant)
                DropdownMenu(expanded = tabMenu, onDismissRequest = { tabMenu = false }) {
                    tabs.forEach { note ->
                        val badge = tabBadge(note, conflictedTabIds)
                        val badgeDescription = tabBadgeDescription(context, badge)
                        DropdownMenuItem(
                            modifier = if (badgeDescription != null) Modifier.semantics { stateDescription = badgeDescription } else Modifier,
                            text = { Row(verticalAlignment = Alignment.CenterVertically) {
                                Text(note.name + if (badge == TabBadge.UNSAVED) " •" else "", maxLines = 1, overflow = TextOverflow.Ellipsis,
                                    fontWeight = if (note.id == activeTab) FontWeight.Bold else FontWeight.Normal, modifier = Modifier.weight(1f, fill = false))
                                if (badge == TabBadge.CONFLICT) Badge(Modifier.padding(start = 8.dp), containerColor = palette.error, contentColor = palette.onError)
                            } },
                            onClick = { tabMenu = false; onSelectTab(note.id) },
                            leadingIcon = { Icon(painterResource(R.drawable.symbol_file), null, tint = if (note.id == activeTab) palette.primary else palette.onSurfaceVariant) },
                            trailingIcon = { IconButton(onClick = { tabMenu = false; onCloseTab(note.id) }) {
                                Icon(painterResource(R.drawable.symbol_close), stringResource(R.string.close_item, note.name)) } },
                        )
                    }
                    HorizontalDivider()
                    DropdownMenuItem(text = { Text(stringResource(R.string.new_tab)) }, onClick = { tabMenu = false; onNewTab() },
                        leadingIcon = { Icon(painterResource(R.drawable.symbol_add), null) })
                }
            }
        },
        navigationIcon = {
            IconButton(onClick = onNavigateIcon, modifier = Modifier.size(48.dp)) {
                Icon(painterResource(if (fullscreen) R.drawable.symbol_contents else R.drawable.symbol_sidebar), stringResource(if (fullscreen) R.string.show_contents else R.string.open_files))
            }
        },
        actions = {
            if (onShowConflict != null) IconButton(onClick = onShowConflict, modifier = Modifier.size(48.dp)) {
                Icon(painterResource(R.drawable.symbol_warning), stringResource(R.string.show_conflict_notice), tint = palette.error)
            }
            StudyIcon(stringResource(R.string.find_in_note), R.drawable.symbol_search, enabled = readerReady, action = onFind)
            IconButton(onClick = onSave, modifier = Modifier.size(48.dp)) { Icon(painterResource(R.drawable.symbol_save), stringResource(R.string.save_note)) }
            IconButton(onClick = onExport, enabled = exportReady && !busy, modifier = Modifier.size(48.dp)) { Icon(painterResource(R.drawable.symbol_export), stringResource(R.string.export)) }
            if (fullscreen || (wide && actualMode != "reader")) {
                FullscreenAndCenterLockActions(fullscreen = fullscreen, centerLock = centerLock, onToggleFullscreen = onToggleFullscreen, onToggleCenterLock = onToggleCenterLock)
            }
            Box {
                IconButton(onClick = { onMenuExpandedChange(true) }, modifier = Modifier.size(48.dp)) { Icon(Icons.Rounded.MoreVert, stringResource(R.string.more_actions)) }
                DropdownMenu(expanded = menuExpanded, onDismissRequest = { onMenuExpandedChange(false) }) {
                    DropdownMenuItem(text = { Text(stringResource(R.string.command_palette)) },
                        onClick = { onMenuExpandedChange(false); onCommandPalette() },
                        leadingIcon = { Icon(painterResource(R.drawable.symbol_command), null) })
                    DropdownMenuItem(text = { Text(stringResource(R.string.reopen_closed_tab)) }, enabled = canReopenClosedTab, onClick = { onMenuExpandedChange(false); onReopenClosedTab() }, leadingIcon = { Icon(painterResource(R.drawable.symbol_tab_recent), null) })
                    DropdownMenuItem(text = { Text(stringResource(R.string.save_as)) }, enabled = !busy, onClick = { onMenuExpandedChange(false); onSaveAs() }, leadingIcon = { Icon(painterResource(R.drawable.symbol_save_as), null) })
                    HorizontalDivider()
                    DropdownMenuItem(text = { Text(stringResource(R.string.new_window)) }, onClick = { onMenuExpandedChange(false); onNewWindow() }, leadingIcon = { Icon(painterResource(R.drawable.symbol_open_window), null) })
                    DropdownMenuItem(text = { Text(stringResource(R.string.share_note)) }, enabled = exportReady && !busy, onClick = { onMenuExpandedChange(false); onShare() }, leadingIcon = { Icon(painterResource(R.drawable.symbol_share), null) })
                    if (rendererActions) {
                        DropdownMenuItem(text = { Text(stringResource(R.string.insert_image_or_link)) }, onClick = { onMenuExpandedChange(false); onInsertMedia() }, leadingIcon = { Icon(painterResource(R.drawable.symbol_image), null) })
                        DropdownMenuItem(text = { Text(stringResource(R.string.fix_latex)) }, onClick = { onMenuExpandedChange(false); onFixLatex() }, leadingIcon = { Icon(painterResource(R.drawable.symbol_bug), null) })
                    }
                    DropdownMenuItem(text = { Text(stringResource(R.string.note_statistics)) }, enabled = readerReady,
                        onClick = { onMenuExpandedChange(false); onNoteStatistics() },
                        leadingIcon = { Icon(painterResource(R.drawable.symbol_text_snippet), null) })
                    DropdownMenuItem(text = { Text(stringResource(R.string.rename_note)) }, onClick = { onMenuExpandedChange(false); onRename() }, leadingIcon = { Icon(painterResource(R.drawable.symbol_rename), null) })
                    DropdownMenuItem(text = { Text(stringResource(R.string.settings)) }, onClick = { onMenuExpandedChange(false); onSettings() }, leadingIcon = { Icon(painterResource(R.drawable.symbol_settings), null) })
                }
            }
        }
    )
}

@Composable internal fun StudioModeBar(
    wide: Boolean,
    actualMode: String,
    centerLock: Boolean,
    readerReady: Boolean,
    onSelectMode: (String) -> Unit,
    canUndo: Boolean = true,
    canRedo: Boolean = true,
    onUndo: () -> Unit,
    onRedo: () -> Unit,
    onEnterFullscreen: () -> Unit,
    onToggleCenterLock: () -> Unit,
) {
    val palette = MaterialTheme.colorScheme
    val modes = if (wide) listOf("live", "editor", "reader", "split") else listOf("live", "editor", "reader")
    // A compact segmented row; Contents lives in the drawer, as on Linux.
    Row(Modifier.fillMaxWidth().padding(start = if (wide) 24.dp else 12.dp, end = if (wide) 24.dp else 4.dp, top = 2.dp, bottom = 10.dp), verticalAlignment = Alignment.CenterVertically) {
        // Material 3 Expressive connected button group: the chosen mode is a filled pill.
        Row(Modifier.weight(1f), horizontalArrangement = Arrangement.spacedBy(ButtonGroupDefaults.ConnectedSpaceBetween)) {
            modes.forEachIndexed { index, mode ->
                ToggleButton(
                    checked = actualMode == mode,
                    onCheckedChange = { onSelectMode(mode) },
                    shapes = connectedShapes(index, modes.lastIndex),
                    colors = connectedColors(),
                    contentPadding = PaddingValues(horizontal = 8.dp),
                    modifier = Modifier.weight(1f).heightIn(min = 48.dp).semantics { role = Role.RadioButton },
                ) {
                    Text(
                        stringResource(when (mode) { "editor" -> R.string.mode_source; "reader" -> R.string.mode_read; "split" -> R.string.mode_split; else -> R.string.mode_live }),
                        maxLines = 1,
                        softWrap = false,
                        overflow = TextOverflow.Ellipsis,
                    )
                }
            }
        }
        Spacer(Modifier.width(4.dp))
        if (actualMode == "reader") {
            FullscreenAndCenterLockActions(fullscreen = false, centerLock = centerLock, onToggleFullscreen = onEnterFullscreen, onToggleCenterLock = onToggleCenterLock)
        } else {
            IconButton(onClick = onUndo, enabled = readerReady && canUndo, modifier = Modifier.size(48.dp)) { Icon(Icons.AutoMirrored.Rounded.Undo, stringResource(R.string.undo)) }
            IconButton(onClick = onRedo, enabled = readerReady && canRedo, modifier = Modifier.size(48.dp)) { Icon(Icons.AutoMirrored.Rounded.Redo, stringResource(R.string.redo)) }
        }
    }
}

@Composable internal fun ContentsBottomSheet(
    headings: List<OutlineHeading>,
    noteId: String,
    motion: Boolean = isSystemMotionEnabled(LocalContext.current),
    onDismiss: () -> Unit,
    onNavigate: (OutlineHeading) -> Unit,
) {
    ModalBottomSheet(onDismissRequest = onDismiss, sheetState = rememberBottomSheetState(initialValue = SheetValue.Hidden, enabledValues = setOf(SheetValue.Hidden, SheetValue.Expanded))) {
        ContentsSheetContent(headings = headings, noteId = noteId, motion = motion, onNavigate = onNavigate)
    }
}

@Composable internal fun ContentsSheetContent(
    headings: List<OutlineHeading>,
    noteId: String,
    motion: Boolean = isSystemMotionEnabled(LocalContext.current),
    onNavigate: (OutlineHeading) -> Unit,
) {
    Box(Modifier.fillMaxWidth(), contentAlignment = Alignment.TopCenter) {
        Column(Modifier.widthIn(max = 640.dp).fillMaxWidth().navigationBarsPadding().padding(horizontal = 16.dp).padding(bottom = 16.dp)) {
            Text(stringResource(R.string.contents), style = MaterialTheme.typography.headlineSmall, modifier = Modifier.padding(horizontal = 8.dp, vertical = 8.dp).semantics { heading() })
            OutlinePanel(headings, noteId, Modifier.weight(1f, fill = false), motion = motion, navigate = onNavigate)
        }
    }
}

@Composable internal fun FilesDrawerContent(
    state: StudioState,
    recent: List<RecentNote>,
    folderRelative: String = state.folderRelative,
    onOpenNote: () -> Unit,
    onOpenFolder: () -> Unit,
    onCloseFolder: () -> Unit,
    onFolderRoot: () -> Unit,
    onActivateEntry: (FileEntry) -> Unit,
    onClearRecent: () -> Unit,
    onOpenRecent: (RecentNote) -> Unit,
    onPinRecent: (RecentNote) -> Unit,
    onNavigateFolderRelative: (String) -> Unit = { onFolderRoot() },
    onCreateInFolder: (CreateFolderRequest) -> Unit = {},
    onRenameEntry: (FileEntry) -> Unit = {},
    modifier: Modifier = Modifier,
    onFolderSearch: () -> Unit = {},
    folderTree: FolderTree? = null,
    expandedFolders: Set<String> = emptySet(),
    onToggleFolder: (String) -> Unit = {},
    onCollapseAll: () -> Unit = {},
    onRemoveRecent: (RecentNote) -> Unit = {},
    onClearAllRecent: () -> Unit = {},
) {
    val palette = MaterialTheme.colorScheme
    val folderRows = remember(state.files, folderTree, expandedFolders) { folderRows(state.files, folderTree?.takeIf { it.folder == state.folder }, expandedFolders) }
    var recentMenu by remember { mutableStateOf(false) }
    LazyColumn(
        modifier = modifier.fillMaxSize().themeArtwork(state, "sidebar").safeDrawingPadding(),
        contentPadding = PaddingValues(horizontal = 16.dp, vertical = 12.dp),
    ) {
        item(key = "header") {
            Text(stringResource(R.string.your_files), style = MaterialTheme.typography.headlineSmall, modifier = Modifier.padding(vertical = 8.dp).semantics { heading() })
        }
        item(key = "file-actions") {
            Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
                Button(onClick = onOpenNote, shapes = ButtonDefaults.shapes(), modifier = Modifier.fillMaxWidth().heightIn(min = 48.dp)) {
                    Icon(Icons.Rounded.Description, null); Spacer(Modifier.width(8.dp)); Text(stringResource(R.string.open_note))
                }
                FilledTonalButton(onClick = onOpenFolder, modifier = Modifier.fillMaxWidth().heightIn(min = 48.dp)) {
                    Icon(Icons.Rounded.FolderOpen, null); Spacer(Modifier.width(8.dp)); Text(stringResource(R.string.open_folder))
                }
                OutlinedButton(onClick = onFolderSearch, modifier = Modifier.fillMaxWidth().heightIn(min = 48.dp)) {
                    Icon(Icons.Rounded.Search, null, Modifier.size(18.dp))
                    Spacer(Modifier.width(8.dp))
                    Text(stringResource(R.string.search_across_notes), maxLines = 1)
                }
                if (state.folder != null) {
                    FolderDrawerHeader(
                        folderUriRaw = state.folder,
                        folderRelative = folderRelative,
                        onNavigateRelative = onNavigateFolderRelative,
                        onRequestCreate = onCreateInFolder,
                        onCloseFolder = onCloseFolder,
                        onCollapseAll = onCollapseAll.takeIf { expandedFolders.isNotEmpty() },
                    )
                }
                Text(stringResource(R.string.no_vault), style = MaterialTheme.typography.bodySmall, color = palette.onSurfaceVariant, modifier = Modifier.padding(vertical = 4.dp))
            }
        }
        folderFileItems(
            rows = folderRows,
            activeUri = state.active.uri,
            onActivate = onActivateEntry,
            onCreateInFolder = onCreateInFolder,
            onRename = onRenameEntry,
            onToggle = { onToggleFolder(it.relative) },
            onOpenFolder = { onNavigateFolderRelative(it.relative) },
        )
        if (recent.isNotEmpty()) {
            item(key = "recent-header") {
                Column {
                    HorizontalDivider(Modifier.padding(vertical = 8.dp))
                    Row(verticalAlignment = Alignment.CenterVertically) {
                        Text(stringResource(R.string.recent_notes), Modifier.weight(1f).semantics { heading() }, style = MaterialTheme.typography.titleSmall)
                        Box {
                            TextButton(onClick = { recentMenu = true }, modifier = Modifier.heightIn(min = 48.dp)) { Text(stringResource(R.string.clear_recent)) }
                            DropdownMenu(expanded = recentMenu, onDismissRequest = { recentMenu = false }) {
                                if (recent.any { !it.pinned }) DropdownMenuItem(text = { Text(stringResource(R.string.clear_unpinned)) }, onClick = { recentMenu = false; onClearRecent() })
                                DropdownMenuItem(text = { Text(stringResource(R.string.clear_all_recent)) }, onClick = { recentMenu = false; onClearAllRecent() })
                            }
                        }
                    }
                }
            }
            items(recent, key = { "recent:${it.uri}" }) { note ->
                Box(Modifier.padding(vertical = 3.dp)) {
                    RecentNoteCard(
                        note = note,
                        selected = state.active.uri == note.uri,
                        onOpen = { onOpenRecent(note) },
                        onPin = { onPinRecent(note) },
                        onRemove = { onRemoveRecent(note) },
                    )
                }
            }
        }
    }
}

@Composable internal fun FullscreenAndCenterLockActions(fullscreen: Boolean, centerLock: Boolean, onToggleFullscreen: () -> Unit, onToggleCenterLock: () -> Unit) {
    StudyIcon(stringResource(if (fullscreen) R.string.exit_fullscreen else R.string.fullscreen_study), if (fullscreen) R.drawable.symbol_fullscreen_exit else R.drawable.symbol_fullscreen, action = onToggleFullscreen)
    StudyIcon(stringResource(if (centerLock) R.string.centre_locked else R.string.lock_to_centre), if (centerLock) R.drawable.symbol_lock else R.drawable.symbol_lock_open, action = onToggleCenterLock)
}

@Composable private fun StudyIcon(label:String, resource:Int, enabled:Boolean=true, action:()->Unit) {
    TooltipBox(positionProvider=TooltipDefaults.rememberTooltipPositionProvider(TooltipAnchorPosition.Above),tooltip={PlainTooltip{Text(label)}},state=rememberTooltipState()) {
        IconButton(onClick=action, enabled=enabled, modifier=Modifier.size(48.dp)) {Icon(painterResource(resource),label,Modifier.size(24.dp))}
    }
}

@Composable private fun Settings(state: StudioState, model: StudioViewModel, activity:MainActivity, noteLocation: String, section: String?, onSection: (String?)->Unit, chooseNoteLocation: ()->Unit, recoverDraft:()->Unit, importTheme:()->Unit, exportTheme:()->Unit, showThemeGuide:()->Unit, importFont: ()->Unit) {
    val update by model.updates.state.collectAsStateWithLifecycle()
    val scope=rememberCoroutineScope()
    var confirmPythonCleanup by remember { mutableStateOf(false) }
    if (confirmPythonCleanup) AlertDialog(
        onDismissRequest = { confirmPythonCleanup = false },
        title = { Text(stringResource(R.string.clear_python_title)) },
        text = { Text(stringResource(R.string.clear_python_body)) },
        confirmButton = { TextButton(onClick = { confirmPythonCleanup = false; model.clearPythonStorage() }) { Text(stringResource(R.string.clear_results)) } },
        dismissButton = { TextButton(onClick = { confirmPythonCleanup = false }) { Text(stringResource(R.string.cancel)) } },
    )
    val downloadPermission=rememberLauncherForActivityResult(ActivityResultContracts.RequestPermission()){granted->
        if(update.ready) { if(granted)scope.launch{model.updates.saveToDownloads()} else model.updates.storagePermissionDenied() }
        else scope.launch{model.updates.download()}
    }
    if (section == null) {
        SettingsHome(onOpen = onSection)
    } else {
    Column(Modifier.fillMaxWidth().verticalScroll(rememberScrollState()), horizontalAlignment = Alignment.CenterHorizontally) {
        Column(Modifier.widthIn(max = 760.dp).fillMaxWidth().padding(16.dp), verticalArrangement = Arrangement.spacedBy(16.dp)) {
            if (section == "Language") SettingsGroup(stringResource(R.string.app_language)) { LanguageSettings(activity) }
            if (section == "Appearance") SettingsGroup(stringResource(R.string.workspace_appearance)) {
                val themes = listOf("system" to stringResource(R.string.theme_system), "light" to stringResource(R.string.theme_light), "dark" to stringResource(R.string.theme_dark), "black" to stringResource(R.string.theme_pure_black))
                Text(stringResource(R.string.appearance_intro), style = MaterialTheme.typography.bodyMedium, color = MaterialTheme.colorScheme.onSurfaceVariant)
                Choice(stringResource(R.string.workspace_theme), state.theme, themes) { model.appearance(theme = it) }
                Choice(stringResource(R.string.fullscreen_theme), state.fullscreenTheme, themes) { model.appearance(fullTheme = it) }
                if(state.customTheme.isBlank()) {
                    val primary = MaterialTheme.colorScheme.primary
                    Text(stringResource(R.string.theme_color), style = MaterialTheme.typography.titleSmall)
                    val dark = MaterialTheme.colorScheme.surface.luminance() < .5f
                    val systemPair = if (Build.VERSION.SDK_INT >= 31) (if (dark) dynamicDarkColorScheme(activity) else dynamicLightColorScheme(activity)).let { it.primary to it.primaryContainer } else null
                    ThemeSwatchRow(state.accent, dark, state.motion, systemPair) { swatch ->
                        if (swatch.kind == SwatchKind.Cat && state.accent != swatch.id) meow(activity)
                        if (swatch.kind == SwatchKind.Custom) { if (seedOf(state.accent) == null) model.appearance(accent = seedNear(primary)) } else model.appearance(accent = swatch.id)
                    }
                    SeedColorPicker(state.accent, state.motion, onApply = { model.appearance(accent = it) }, onReset = { model.appearance(accent = "system") })
                }
                else Text(stringResource(R.string.custom_theme_colors_note),style=MaterialTheme.typography.bodySmall)
                SwitchRow(stringResource(R.string.expressive_motion), state.motion, description = stringResource(R.string.motion_description)) { model.appearance(motion = it) }
            }
            if (section == "Appearance") SettingsGroup(stringResource(R.string.custom_theme)) {
                val builtIn = stringResource(R.string.builtin_appearance)
                val activeThemeName = themeDocument(state.customTheme)?.optString("name") ?: builtIn
                val bundledPresets = remember { bundledThemes(activity.assets) }
                val presetChoices = remember(bundledPresets, builtIn) { listOf("builtin" to builtIn) + bundledPresets.map { it.id to it.name } }
                Text(activeThemeName,style=MaterialTheme.typography.titleMedium)
                Text(stringResource(R.string.custom_theme_intro),style=MaterialTheme.typography.bodySmall)
                ThemePresetChoice(
                    label = stringResource(R.string.theme_preset),
                    activeKind = state.activeThemeKind,
                    activeId = state.activeThemeId,
                    activeName = activeThemeName,
                    choices = presetChoices,
                    change = model::selectBundledTheme,
                )
                if (state.savedThemes.isNotEmpty()) {
                    Text(stringResource(R.string.saved_imported_themes), style = MaterialTheme.typography.titleSmall, modifier = Modifier.padding(top = 8.dp, bottom = 4.dp))
                    Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
                        state.savedThemes.forEach { entry ->
                            val selected = state.activeThemeKind == "saved" && state.activeThemeId == entry.id
                            Surface(
                                shape = RoundedCornerShape(18.dp),
                                color = if (selected) MaterialTheme.colorScheme.primaryContainer else MaterialTheme.colorScheme.surfaceContainerHigh,
                                modifier = Modifier.fillMaxWidth().clickable { model.selectSavedTheme(entry.id) },
                            ) {
                                Row(
                                    modifier = Modifier.fillMaxWidth().padding(start = 14.dp, end = 6.dp, top = 6.dp, bottom = 6.dp),
                                    verticalAlignment = Alignment.CenterVertically,
                                ) {
                                    Icon(
                                        imageVector = if (selected) Icons.Rounded.Check else Icons.Rounded.FolderOpen,
                                        contentDescription = null,
                                        tint = if (selected) MaterialTheme.colorScheme.onPrimaryContainer else MaterialTheme.colorScheme.onSurfaceVariant,
                                        modifier = Modifier.size(20.dp),
                                    )
                                    Column(Modifier.weight(1f).padding(horizontal = 12.dp)) {
                                        Text(
                                            entry.name,
                                            style = MaterialTheme.typography.bodyLarge,
                                            fontWeight = FontWeight.Medium,
                                            color = if (selected) MaterialTheme.colorScheme.onPrimaryContainer else MaterialTheme.colorScheme.onSurface,
                                            maxLines = 1,
                                            overflow = TextOverflow.Ellipsis,
                                        )
                                        if (entry.sourceUri.isNotBlank()) {
                                            Text(
                                                stringResource(R.string.linked_external_file),
                                                style = MaterialTheme.typography.bodySmall,
                                                color = if (selected) MaterialTheme.colorScheme.onPrimaryContainer else MaterialTheme.colorScheme.onSurfaceVariant,
                                                maxLines = 1,
                                                overflow = TextOverflow.Ellipsis,
                                            )
                                        }
                                    }
                                    IconButton(onClick = { model.deleteSavedTheme(entry.id) }) {
                                        Icon(
                                            imageVector = Icons.Rounded.Close,
                                            contentDescription = stringResource(R.string.remove_item, entry.name),
                                            tint = if (selected) MaterialTheme.colorScheme.onPrimaryContainer else MaterialTheme.colorScheme.onSurfaceVariant,
                                        )
                                    }
                                }
                            }
                        }
                    }
                }
                FlowRow(horizontalArrangement=Arrangement.spacedBy(8.dp)){FilledTonalButton(onClick=importTheme){Text(stringResource(R.string.import_theme))};OutlinedButton(onClick=exportTheme){Text(stringResource(if(state.customTheme.isBlank())R.string.export_template else R.string.export_theme))};if(state.customTheme.isNotBlank())OutlinedButton(onClick={model.shareCustomTheme {send->runCatching {activity.startActivity(Intent.createChooser(send,activity.getString(R.string.share_theme_chooser)))}.onFailure {model.fail(activity.getString(R.string.no_app_share_theme, it.message.orEmpty()))}}}){Text(stringResource(R.string.share_theme))}}
                if(state.customTheme.isNotBlank())FlowRow(horizontalArrangement=Arrangement.spacedBy(8.dp)){if(state.customThemeSource.isNotBlank())TextButton(onClick=model::reloadCustomTheme){Text(stringResource(R.string.reload_file))};TextButton(onClick=model::resetCustomTheme){Text(stringResource(R.string.reset_builtin))}}
                if(state.customTheme.isNotBlank()) {
                    val themeAppearance=themeStyle(themeDocument(state.customTheme),state.theme,when(state.theme){"dark","black"->true;"light"->false;else->androidx.compose.foundation.isSystemInDarkTheme()},state.patternKind,state.patternOpacity,state.patternSize,state.patternSpacing)
                    val background=themeAppearance.optJSONObject("background")?:JSONObject()
                    Text(stringResource(R.string.reading_background),Modifier.semantics { heading() },style=MaterialTheme.typography.titleMedium)
                    Choice(stringResource(R.string.pattern),background.optString("pattern","none"),listOf("none" to stringResource(R.string.pattern_none),"paws" to stringResource(R.string.pattern_paws),"dots" to stringResource(R.string.pattern_dots),"grid" to stringResource(R.string.pattern_grid),"diagonal" to stringResource(R.string.pattern_diagonal),"gradient" to stringResource(R.string.pattern_gradient))){model.readingPreference("patternKind",it)}
                    StudySlider(label={v->Text(stringResource(R.string.visibility_percent, (v*100).toInt()))},value=background.optDouble("opacity",.06).toFloat(),onCommit={model.themeBackgroundPreference("patternOpacity",it)},valueRange=0f..0.25f)
                    if(background.optString("pattern")=="paws") {
                        StudySlider(label={v->Text(stringResource(R.string.paw_size, v.toInt()))},value=background.optDouble("size",24.0).toFloat(),onCommit={model.themeBackgroundPreference("patternSize",it)},valueRange=8f..64f)
                    }
                    if(background.optString("pattern")!="gradient") {
                        StudySlider(label={v->Text(stringResource(R.string.pattern_spacing, v.toInt()))},value=background.optDouble("spacing",24.0).toFloat(),onCommit={model.themeBackgroundPreference("patternSpacing",it)},valueRange=12f..192f)
                    }
                    Text(stringResource(R.string.viewing_only),style=MaterialTheme.typography.bodySmall)
                    TextButton(onClick=model::resetThemeBackground){Text(stringResource(R.string.use_theme_background))}
                }
                Text(stringResource(R.string.theme_edit_hint),style=MaterialTheme.typography.bodySmall)
                TextButton(onClick=showThemeGuide){Text(stringResource(R.string.theme_guide))}
            }
            if (section == "Reading & media") SettingsGroup(stringResource(R.string.reading)) {
                SwitchRow(stringResource(R.string.continue_position), state.restorePosition, onChange = model::restorePosition)
                FontChoice(stringResource(R.string.reading_font), if(state.font=="sans") "Manrope" else state.font, listOf("Manrope" to "Manrope", "roboto" to "Roboto", "noto" to "Noto Sans", "serif" to "Noto Serif", "mono" to "JetBrains Mono", "system" to stringResource(R.string.theme_system))+state.customFonts.map {it to it}) { model.appearance(font = it) }
                FilledTonalButton(onClick=importFont){Text(stringResource(R.string.import_font))}
                StudySlider(label={v->Text(stringResource(R.string.text_size, v.toInt()), style = MaterialTheme.typography.titleSmall, modifier = Modifier.padding(top = 16.dp))},value = state.size, onCommit = { model.appearance(size = it) }, valueRange = 6f..32f)
                StudySlider(label={v->Text(stringResource(R.string.reading_width, v.toInt()),style=MaterialTheme.typography.titleSmall)},value=state.widthPercent,onCommit={model.reading(widthPercent=it)},valueRange=50f..150f)
                StudySlider(label={v->Text(stringResource(R.string.vertical_spacing, "%.2f".format(v)),style=MaterialTheme.typography.titleSmall)},value=state.lineHeight,onCommit={model.reading(lineHeight=it)},valueRange=1.15f..2.2f)
                Text(stringResource(R.string.reading_width_desc), style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant)
            }
            if (section == "Reading & media") SettingsGroup(stringResource(R.string.images_and_diagrams)) {
                val choices=listOf("original" to stringResource(R.string.image_original),"invert-dark" to stringResource(R.string.image_invert),"auto" to stringResource(R.string.image_auto),"monochrome" to stringResource(R.string.image_monochrome),"contrast" to stringResource(R.string.image_contrast))
                // Five long choices read better as menus than as a sideways-scrolling row.
                DropdownChoice(stringResource(R.string.image_appearance),state.imageAppearance,choices){model.readingPreference("imageAppearance",it)}
                DropdownChoice(stringResource(R.string.diagram_appearance),state.svgAppearance,choices){model.readingPreference("svgAppearance",it)}
                StudySlider(label={v->Text(stringResource(R.string.separation_strength, "%.2f".format(v)))},value=state.imageContrast,onCommit=model::imageContrast,valueRange=1f..2f)
                Text(stringResource(R.string.images_desc),style=MaterialTheme.typography.bodySmall)
            }
            if (section == "Files & startup") SettingsGroup(stringResource(R.string.file_handling)) {
                OutlinedButton(onClick=recoverDraft) {Text(stringResource(R.string.recover_deleted_draft))}
                Choice(stringResource(R.string.on_startup),state.startup,listOf("restore" to stringResource(R.string.startup_restore),"new" to stringResource(R.string.startup_new))){model.readingPreference("startup",it)}
                Text(stringResource(R.string.startup_desc),style=MaterialTheme.typography.bodySmall)
                SwitchRow(stringResource(R.string.autosave_existing), state.autosave) { model.reading(autosave = it) }
                Text(stringResource(R.string.new_note_location),style=MaterialTheme.typography.titleSmall)
                FilledTonalButton(onClick=chooseNoteLocation,modifier=Modifier.fillMaxWidth()){Icon(Icons.Rounded.FolderOpen,null);Text(if(noteLocation.isBlank())stringResource(R.string.downloads) else android.net.Uri.decode(noteLocation.substringAfterLast('/')),Modifier.padding(start=8.dp),maxLines=1,overflow=TextOverflow.Ellipsis)}
            }
            if (section == "Writing & shortcuts") SettingsGroup(stringResource(R.string.writing)) {
                SwitchRow(stringResource(R.string.typewriter_scrolling), state.typewriterScroll, onChange = model::typewriterScroll)
                Text(stringResource(R.string.typewriter_desc),style=MaterialTheme.typography.bodySmall,color=MaterialTheme.colorScheme.onSurfaceVariant)
                SwitchRow(stringResource(R.string.spell_check), state.spellCheck) { model.writing(spellCheck = it) }
                SwitchRow(stringResource(R.string.grammar_check), state.grammarCheck) { model.writing(grammarCheck = it) }
                SwitchRow(stringResource(R.string.youtube_cards), state.youtubeCards, onChange = model::youtubeCards)
                Text(stringResource(R.string.youtube_cards_desc),style=MaterialTheme.typography.bodySmall,color=MaterialTheme.colorScheme.onSurfaceVariant)
                val webContext = LocalContext.current
                SwitchRow(stringResource(R.string.web_previews), YouTubeThumbnails.enabled(webContext)) { YouTubeThumbnails.setEnabled(webContext, it) }
                Text(stringResource(R.string.web_previews_desc),style=MaterialTheme.typography.bodySmall,color=MaterialTheme.colorScheme.onSurfaceVariant)
                SwitchRow(stringResource(R.string.latex_autofix), state.latexAutofix, onChange = model::latexAutofix)
                Text(stringResource(R.string.latex_autofix_desc),style=MaterialTheme.typography.bodySmall,color=MaterialTheme.colorScheme.onSurfaceVariant)
                Text(stringResource(R.string.spelling_desc),style=MaterialTheme.typography.bodySmall,color=MaterialTheme.colorScheme.onSurfaceVariant)
            }
            if (section == "Writing & shortcuts") SettingsGroup(stringResource(R.string.selected_text)) {
                Choice(stringResource(R.string.selection_assistant), state.selectionAssistant, SelectionActions.assistants, model::selectionAssistant)
                Text(stringResource(R.string.selection_desc),style=MaterialTheme.typography.bodySmall,color=MaterialTheme.colorScheme.onSurfaceVariant)
            }
            if (section == "Writing & shortcuts") SettingsGroup(stringResource(R.string.python_and_windows)) {
                Text(stringResource(R.string.shortcuts_desc), style = MaterialTheme.typography.bodyMedium)
                Text(stringResource(R.string.python_desc), style = MaterialTheme.typography.bodyMedium)
                Text(stringResource(R.string.windows_desc), style = MaterialTheme.typography.bodyMedium)
                Text(stringResource(R.string.monochrome_icon_desc), style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant)
            }
            if (section == "Python") SettingsGroup(stringResource(R.string.python_title)) { PythonSettings() }
            if (section == "Agent connection") SettingsGroup(stringResource(R.string.live_agent_access)) { AgentAccessSettings(activity) }
            if (section == "Storage") SettingsGroup(stringResource(R.string.storage_diagnostics)) {
                Text(stringResource(R.string.storage_desc), style = MaterialTheme.typography.bodyMedium)
                FilledTonalButton(onClick = model::inspectStorage, enabled = !state.storageScanning) {
                    Text(stringResource(if (state.storageScanning) R.string.inspecting else R.string.inspect_storage))
                }
                if (state.storageScanning) LinearProgressIndicator(Modifier.fillMaxWidth())
                state.storageReport?.let { report ->
                    Text(stringResource(R.string.retained_app_data), Modifier.semantics { heading() }, style = MaterialTheme.typography.titleSmall)
                    report.retained.filterNot { it.label == "Execution results" }.forEach { StorageUsageLine(it) }
                    Text(stringResource(R.string.execution_results), style = MaterialTheme.typography.titleSmall, modifier = Modifier.padding(top = 8.dp).semantics { heading() })
                    StorageUsageLine(report.executionResults)
                    StorageUsageLine(report.legacyExecutionResults)
                    OutlinedButton(
                        onClick = { confirmPythonCleanup = true },
                        enabled = !state.storageScanning && report.executionResults.files + report.legacyExecutionResults.files > 0,
                    ) { Text(stringResource(R.string.clear_python_ellipsis)) }

                    Text(stringResource(R.string.other_cache), style = MaterialTheme.typography.titleSmall, modifier = Modifier.padding(top = 8.dp).semantics { heading() })
                    StorageUsageLine(report.otherCache)
                    if (report.partial) Text(stringResource(R.string.storage_partial), color = MaterialTheme.colorScheme.onSurfaceVariant, style = MaterialTheme.typography.bodySmall)
                }
            }
            if (section == "Updates & about") SettingsGroup(stringResource(R.string.about_and_updates)) {
                Text(stringResource(R.string.app_version, BuildConfig.VERSION_NAME),style=MaterialTheme.typography.titleMedium)
                Text(stringResource(R.string.copyright),style=MaterialTheme.typography.bodySmall)
                SwitchRow(stringResource(R.string.check_on_open), update.checkOnOpen) { model.updates.preference(checkOnOpen = it) }
                SwitchRow(stringResource(R.string.auto_download), update.automatic) { model.updates.preference(automatic = it) }
                Text(stringResource(R.string.updates_desc),color=MaterialTheme.colorScheme.onSurfaceVariant)
                if(update.status.isNotBlank())Text(update.status)
                FilledTonalButton(onClick={scope.launch{model.updates.check()}},enabled=!update.checking){Text(stringResource(R.string.check_for_updates))}
                if(update.version!=null)Button(onClick={if(update.ready)runCatching{model.updates.install(activity)}.onFailure{model.fail(it.message ?: activity.getString(R.string.could_not_open_installer))} else if(Build.VERSION.SDK_INT<=28 && activity.checkSelfPermission(android.Manifest.permission.WRITE_EXTERNAL_STORAGE)!=android.content.pm.PackageManager.PERMISSION_GRANTED)downloadPermission.launch(android.Manifest.permission.WRITE_EXTERNAL_STORAGE) else scope.launch{model.updates.download()}},enabled=!update.checking){Text(stringResource(if(update.ready)R.string.install_update else R.string.download_update))}
                if(update.ready && !update.publicCopy)TextButton(onClick={if(Build.VERSION.SDK_INT<=28 && activity.checkSelfPermission(android.Manifest.permission.WRITE_EXTERNAL_STORAGE)!=android.content.pm.PackageManager.PERMISSION_GRANTED)downloadPermission.launch(android.Manifest.permission.WRITE_EXTERNAL_STORAGE) else scope.launch{model.updates.saveToDownloads()}},enabled=!update.checking){Text(stringResource(R.string.save_apk))}
                OutlinedButton(onClick = {
                    runCatching { activity.startActivity(Intent(Intent.ACTION_VIEW, android.net.Uri.parse("https://github.com/YashMahawa/reze/releases/latest"))) }
                        .onFailure { model.fail(activity.getString(R.string.could_not_open_github, it.message.orEmpty())) }
                }) { Text(stringResource(R.string.open_github_release)) }
                TextButton(onClick={activity.startActivity(Intent(android.provider.Settings.ACTION_APP_NOTIFICATION_SETTINGS).putExtra(android.provider.Settings.EXTRA_APP_PACKAGE,activity.packageName))}){Text(stringResource(R.string.update_notification_permissions))}
            }
        }
    }
    }
}

@Composable internal fun rememberByteDocumentExporter(
    mimeType: String, missingStreamError: String, successMessage: String, failurePrefix: String,
    contentResolver: android.content.ContentResolver = LocalContext.current.contentResolver, onMessage: (String) -> Unit,
): (suggestedName: String, bytes: ByteArray) -> Unit {
    var pendingBytes by remember { mutableStateOf<ByteArray?>(null) }
    val currentResolver by rememberUpdatedState(contentResolver)
    val currentOnMessage by rememberUpdatedState(onMessage)
    val launcher = rememberLauncherForActivityResult(ActivityResultContracts.CreateDocument(mimeType)) { uri ->
        val bytes = pendingBytes; pendingBytes = null
        if (uri != null && bytes != null) runCatching {
            currentResolver.openGuardedOutputStream(uri, "w")?.use { it.write(bytes); it.flush() } ?: error(missingStreamError)
        }.onSuccess { currentOnMessage(successMessage) }.onFailure { currentOnMessage("$failurePrefix: ${it.message}") }
    }
    return { suggestedName, bytes -> pendingBytes = bytes; launcher.launch(suggestedName) }
}

@Composable private fun AgentAccessSettings(activity: MainActivity) {
    val scope = rememberCoroutineScope()
    val saved = activity.agentAccessState.currentConfig()
    var origin by remember { mutableStateOf(saved?.serverOrigin.orEmpty()) }
    var message by remember { mutableStateOf("") }
    var enabled by remember { mutableStateOf(activity.agentAccessState.enabled) }
    fun revokeThen(action: () -> Unit) {
        message = activity.getString(R.string.agent_revoking_previous)
        activity.revokeAgentAccess { confirmed ->
            enabled = false
            action()
            if (!confirmed) message = activity.getString(R.string.agent_revoke_unconfirmed)
        }
    }
    fun joinWorkspace(text: String) {
        runCatching { activity.agentAccessState.joinPairingFile(text) }
            .onSuccess { config -> enabled = false; origin = config.serverOrigin; activity.refreshAgentRelay(); message = activity.getString(R.string.agent_joined) }
            .onFailure { message = activity.getString(R.string.could_not_join_workspace, it.message.orEmpty()) }
    }
    val pairingExport = rememberByteDocumentExporter("application/json", stringResource(R.string.pairing_write_failed), stringResource(R.string.pairing_saved), stringResource(R.string.pairing_save_failed), activity.contentResolver) { message = it }
    fun createWorkspace() {
        runCatching { activity.agentAccessState.createPairingFile(origin) }
            .onSuccess { origin = activity.agentAccessState.currentConfig()?.serverOrigin.orEmpty(); activity.refreshAgentRelay(); pairingExport("SuperMD-pairing.json", it.toByteArray(Charsets.UTF_8)) }
            .onFailure { message = activity.getString(R.string.could_not_create_workspace, it.message.orEmpty()) }
    }
    val pairingImport = rememberLauncherForActivityResult(ActivityResultContracts.OpenDocument()) { uri ->
        if (uri != null) scope.launch {
            val raw = runCatching { withContext(Dispatchers.IO) {
                activity.contentResolver.openGuardedInputStream(uri)?.use { input ->
                    val bytes = ByteArray(8 * 1024 + 1); val count = input.read(bytes)
                    require(count in 1..8 * 1024) { activity.getString(R.string.pairing_empty) }
                    String(bytes, 0, count, Charsets.UTF_8)
                } ?: error(activity.getString(R.string.pairing_unreadable))
            } }
            raw.onSuccess { text ->
                if (activity.agentAccessState.currentConfig() != null) revokeThen { joinWorkspace(text) }
                else joinWorkspace(text)
            }
                .onFailure { message = activity.getString(R.string.could_not_read_pairing, it.message.orEmpty()) }
        }
    }
    val guideExport = rememberByteDocumentExporter("text/markdown", stringResource(R.string.guide_write_failed), stringResource(R.string.setup_saved), stringResource(R.string.guide_save_failed), activity.contentResolver) { message = it }
    val skillExport = rememberByteDocumentExporter("application/zip", stringResource(R.string.skill_write_failed), stringResource(R.string.skill_saved), stringResource(R.string.skill_save_failed), activity.contentResolver) { message = it }
    val config = activity.agentConfigForThisWindow() ?: activity.agentAccessState.currentConfig()
    Column(verticalArrangement = Arrangement.spacedBy(10.dp)) {
        Text(stringResource(R.string.agent_intro), style = MaterialTheme.typography.bodyMedium)
        OutlinedTextField(value = origin, onValueChange = { origin = it }, modifier = Modifier.fillMaxWidth(), singleLine = true,
            label = { Text(stringResource(R.string.relay_origin)) }, placeholder = { Text("https://relay.example.com") })
        val relayState = stringResource(when (activity.agentRelayState) { AgentRelayClient.State.CONNECTED -> R.string.agent_state_connected; AgentRelayClient.State.CONNECTING -> R.string.agent_state_connecting; else -> R.string.agent_state_disconnected })
        SwitchRow(stringResource(R.string.live_agent_access), enabled, enabled = config != null,
            description = if (enabled) stringResource(R.string.agent_status_on, relayState) else stringResource(R.string.agent_status_off)) { checked ->
            enabled = checked
            activity.agentAccessState.setEnabled(checked)
            activity.refreshAgentRelay()
        }
        FlowRow(horizontalArrangement = Arrangement.spacedBy(8.dp), verticalArrangement = Arrangement.spacedBy(6.dp)) {
            FilledTonalButton(enabled = origin.isNotBlank(), onClick = {
                if (activity.agentAccessState.currentConfig() != null) revokeThen(::createWorkspace) else createWorkspace()
            }) { Text(stringResource(R.string.create_workspace)) }
            OutlinedButton(onClick = { pairingImport.launch(arrayOf("application/json", "application/octet-stream", "text/plain")) }) { Text(stringResource(R.string.join_pairing)) }
            OutlinedButton(enabled = config != null, onClick = {
                val file = activity.agentAccessState.currentPairingFile()
                if (file == null) message = activity.getString(R.string.join_first)
                else pairingExport("SuperMD-pairing.json", file.toByteArray(Charsets.UTF_8))
            }) { Text(stringResource(R.string.export_pairing)) }
            OutlinedButton(onClick = {
                runCatching { activity.assets.open("bundled/super-md-skill.zip").use { it.readBytes() } }
                    .onSuccess { bytes -> skillExport("super-md-skill.zip", bytes) }
                    .onFailure { message = activity.getString(R.string.could_not_load_skill, it.message.orEmpty()) }
            }) { Text(stringResource(R.string.export_skill)) }
        }
        if (config != null) {
            FlowRow(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                TextButton(onClick = {
                    val clipboard = activity.getSystemService(android.content.ClipboardManager::class.java)
                    clipboard.setPrimaryClip(android.content.ClipData.newPlainText("Reze MCP connector", config.mcpUrl))
                    message = activity.getString(R.string.mcp_copied)
                }) { Text(stringResource(R.string.copy_mcp_url)) }
                TextButton(onClick = {
                    val skill = runCatching { activity.assets.open("bundled/super-md-agent-SKILL.md").bufferedReader().use { it.readText() } }.getOrNull()
                    guideExport("SuperMD-Live-Agent-setup.md", AgentSetupGuide.instructions(config, skill).toByteArray(Charsets.UTF_8))
                }) { Text(stringResource(R.string.save_setup)) }
            }
        }
        Text(stringResource(R.string.agent_explain), style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant)
        if (config != null) TextButton(onClick = {
            message = activity.getString(R.string.agent_revoking)
            activity.revokeAgentAccess { confirmed ->
                enabled = false
                message = activity.getString(if (confirmed) R.string.agent_revoked else R.string.agent_revoke_unconfirmed)
                activity.refreshAgentRelay()
            }
        }) { Text(stringResource(R.string.revoke_device)) }
        if (message.isNotBlank()) Text(message, style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.primary)
    }
}

@Composable private fun StorageUsageLine(usage: StorageCategoryUsage) {
    Column(Modifier.fillMaxWidth().padding(vertical = 2.dp)) {
        Row(verticalAlignment = Alignment.CenterVertically) {
            Text(storageLabel(usage.label), Modifier.weight(1f), style = MaterialTheme.typography.bodyMedium)
            Text(stringResource(R.string.storage_usage, pluralStringResource(R.plurals.file_count, usage.files.toInt(), usage.files.toInt()), formatStorageBytes(usage.bytes)), style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant)
        }
        if (usage.skippedEntries > 0) Text(pluralStringResource(R.plurals.entries_skipped, usage.skippedEntries.toInt(), usage.skippedEntries.toInt()), style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant)
    }
}

@Composable private fun SearchableChoice(
    label: String,
    selectedKey: String,
    summary: String,
    choices: List<Pair<String, String>>,
    searchLabel: String,
    emptyLabel: String,
    topPadding: androidx.compose.ui.unit.Dp = 12.dp,
    change: (String) -> Unit,
) {
    var opened by remember { mutableStateOf(false) }
    Text(label, style = MaterialTheme.typography.titleSmall, modifier = Modifier.padding(top = topPadding, bottom = 6.dp))
    FilledTonalButton(onClick = { opened = true }, modifier = Modifier.fillMaxWidth().heightIn(min = 48.dp).semantics { stateDescription = summary }) {
        Text(summary, Modifier.weight(1f), maxLines = 1, overflow = TextOverflow.Ellipsis)
        Icon(Icons.Rounded.ExpandMore, null)
    }
    if (opened) {
        var query by remember { mutableStateOf("") }
        val matches = remember(query, choices) { choices.distinctBy { it.first }.filter { it.second.contains(query.trim(), ignoreCase = true) } }
        AlertDialog(onDismissRequest = { opened = false }, title = { Text(label) }, text = {
            Column(verticalArrangement = Arrangement.spacedBy(12.dp)) {
                OutlinedTextField(value = query, onValueChange = { query = it }, singleLine = true, label = { Text(searchLabel) }, leadingIcon = { Icon(Icons.Rounded.Search, null) }, modifier = Modifier.fillMaxWidth())
                if (matches.isEmpty()) Text(emptyLabel, color = MaterialTheme.colorScheme.onSurfaceVariant)
                LazyColumn(Modifier.heightIn(max = 340.dp)) {
                    items(matches, key = { it.first }) { (key, name) ->
                        val selected = key == selectedKey
                        ListItem(trailingContent = { if (selected) Icon(Icons.Rounded.Check, stringResource(R.string.selected)) }, colors = ListItemDefaults.colors(containerColor = if (selected) MaterialTheme.colorScheme.primaryContainer else Color.Transparent), modifier = Modifier.semantics { this.selected = selected }.clickable { change(key); opened = false }) { Text(name) }
                    }
                }
            }
        }, confirmButton = { TextButton(onClick = { opened = false }) { Text(stringResource(R.string.cancel)) } })
    }
}

@Composable private fun ThemePresetChoice(label: String, activeKind: String, activeId: String, activeName: String, choices: List<Pair<String,String>>, change: (String) -> Unit) {
    val selectedKey = when (activeKind) {
        "preset" -> activeId
        "saved" -> ""
        else -> "builtin"
    }
    val summary = when (activeKind) {
        "saved" -> stringResource(R.string.imported_theme, activeName)
        "preset" -> choices.find { it.first == activeId }?.second ?: activeName
        else -> stringResource(R.string.builtin_appearance)
    }
    SearchableChoice(label, selectedKey, summary, choices, stringResource(R.string.search_themes), stringResource(R.string.no_matching_themes), topPadding = 8.dp, change = change)
}

@Composable internal fun FontChoice(label: String, value: String, choices: List<Pair<String,String>>, change: (String) -> Unit) {
    SearchableChoice(label, value, choices.find { it.first == value }?.second ?: value, choices, stringResource(R.string.search_fonts), stringResource(R.string.no_matching_fonts), change = change)
}

@Composable private fun SettingsHome(onOpen: (String?)->Unit) {
    val categories = listOf(
        // The same order and icons as the Linux and Windows settings rail.
        Triple("Appearance", R.string.section_appearance_desc, Icons.Rounded.Palette),
        Triple("Reading & media", R.string.section_reading_desc, Icons.AutoMirrored.Rounded.MenuBook),
        Triple("Writing & shortcuts", R.string.section_writing_desc, Icons.Rounded.EditNote),
        Triple("Python", R.string.python_section_desc, Icons.Rounded.Code),
        Triple("Files & startup", R.string.section_files_desc, Icons.Rounded.FolderOpen),
        Triple("Agent connection", R.string.section_agent_desc, Icons.Rounded.SmartToy),
        Triple("Storage", R.string.section_storage_desc, Icons.Rounded.Storage),
        Triple("Language", R.string.section_language_desc, Icons.Rounded.Translate),
        Triple("Updates & about", R.string.section_updates_desc, Icons.Rounded.Info),
    )
    val palette = MaterialTheme.colorScheme
    Column(Modifier.fillMaxWidth().verticalScroll(rememberScrollState()), horizontalAlignment = Alignment.CenterHorizontally) {
        Column(Modifier.widthIn(max = 760.dp).fillMaxWidth().padding(16.dp), verticalArrangement = Arrangement.spacedBy(2.dp)) {
            Text(stringResource(R.string.personalize), Modifier.semantics { heading() }, style = MaterialTheme.typography.headlineSmall)
            Text(stringResource(R.string.choose_section), style = MaterialTheme.typography.bodyMedium, color = palette.onSurfaceVariant)
            Spacer(Modifier.height(14.dp))
            // One connected group, as Android's own settings: round outer
            // corners, tight inner ones, a tinted badge for each section.
            categories.forEachIndexed { index, (title, description, icon) ->
                val outer = 24.dp; val inner = 6.dp
                val shape = RoundedCornerShape(if (index == 0) outer else inner, if (index == 0) outer else inner,
                    if (index == categories.lastIndex) outer else inner, if (index == categories.lastIndex) outer else inner)
                Surface(shape = shape, color = palette.surfaceContainer, modifier = Modifier.fillMaxWidth().clip(shape).clickable(role = Role.Button) { onOpen(title) }) {
                    Row(Modifier.fillMaxWidth().padding(horizontal = 16.dp, vertical = 14.dp), verticalAlignment = Alignment.CenterVertically) {
                        // One tonal icon pill for every section, as the desktop rail.
                        Box(Modifier.size(44.dp, 36.dp).clip(RoundedCornerShape(18.dp)).background(palette.secondaryContainer), contentAlignment = Alignment.Center) {
                            Icon(icon, null, Modifier.size(22.dp), tint = palette.onSecondaryContainer)
                        }
                        Column(Modifier.weight(1f).padding(start = 16.dp)) {
                            Text(stringResource(settingsSectionTitle(title)), style = MaterialTheme.typography.titleMedium)
                            Text(stringResource(description), style = MaterialTheme.typography.bodyMedium, color = palette.onSurfaceVariant)
                        }
                    }
                }
            }
        }
    }
}

@Composable private fun SettingsGroup(title: String, content: @Composable ColumnScope.() -> Unit) {
    Surface(shape = RoundedCornerShape(28.dp), color = MaterialTheme.colorScheme.surfaceContainerLow) {
        Column(Modifier.fillMaxWidth().padding(16.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
            Text(title, style = MaterialTheme.typography.titleLarge, modifier = Modifier.padding(vertical = 4.dp).semantics { heading() })
            content()
        }
    }
}

/** Material 3 Expressive connected button group shapes for item [index] of [last]+1. */
@Composable internal fun connectedShapes(index: Int, last: Int) = when (index) {
    0 -> ButtonGroupDefaults.connectedLeadingButtonShapes()
    last -> ButtonGroupDefaults.connectedTrailingButtonShapes()
    else -> ButtonGroupDefaults.connectedMiddleButtonShapes()
}

/** Unchecked buttons on a tinted container, so the group reads as one control on any surface. */
@Composable internal fun connectedColors() = ToggleButtonDefaults.colors(containerColor = MaterialTheme.colorScheme.surfaceContainerHighest)

@Composable internal fun Choice(label: String, value: String, choices: List<Pair<String,String>>, change: (String) -> Unit) {
    Text(label, style = MaterialTheme.typography.titleSmall, modifier = Modifier.padding(top = 12.dp, bottom = 6.dp))
    Row(Modifier.horizontalScroll(rememberScrollState()), horizontalArrangement = Arrangement.spacedBy(ButtonGroupDefaults.ConnectedSpaceBetween)) {
        choices.forEachIndexed { index, (key, name) ->
            ToggleButton(checked = value == key, onCheckedChange = { change(key) }, shapes = connectedShapes(index, choices.lastIndex), colors = connectedColors(),
                modifier = Modifier.heightIn(min = 48.dp).semantics { role = Role.RadioButton }) { Text(name, maxLines = 1) }
        }
    }
}

/** A labelled menu of choices (M3 exposed dropdown), for lists too long for a button row. */
@OptIn(ExperimentalMaterial3Api::class)
@Composable internal fun DropdownChoice(label: String, value: String, choices: List<Pair<String,String>>, change: (String) -> Unit) {
    var open by remember { mutableStateOf(false) }
    ExposedDropdownMenuBox(expanded = open, onExpandedChange = { open = it }) {
        OutlinedTextField(choices.find { it.first == value }?.second ?: value, {}, readOnly = true, singleLine = true, label = { Text(label) },
            trailingIcon = { ExposedDropdownMenuDefaults.TrailingIcon(open) },
            modifier = Modifier.fillMaxWidth().menuAnchor(ExposedDropdownMenuAnchorType.PrimaryNotEditable))
        ExposedDropdownMenu(expanded = open, onDismissRequest = { open = false }) {
            choices.forEach { (key, name) -> DropdownMenuItem(text = { Text(name) }, onClick = { open = false; change(key) }) }
        }
    }
}

@Composable internal fun StudySlider(value: Float, valueRange: ClosedFloatingPointRange<Float>, label: (@Composable (Float) -> Unit)? = null, onCommit: (Float) -> Unit) {
    val slider = rememberSliderState(value = value, trackRange = valueRange)
    LaunchedEffect(value) { slider.value = value }
    // The label follows the thumb while dragging, so the number is always the one shown.
    label?.invoke(slider.value)
    // Material's gesture state handles every drag frame locally. Persisting
    // preferences and updating the document bridge happen once on release.
    Slider(state = slider, onValueChange = { slider.value = it }, onValueChangeFinished = { onCommit(slider.value) })
}

/** A labelled switch whose whole row toggles, read by TalkBack as one switch. */
@Composable internal fun SwitchRow(label: String, checked: Boolean, modifier: Modifier = Modifier, description: String? = null, enabled: Boolean = true, onChange: (Boolean) -> Unit) {
    Row(modifier.fillMaxWidth().heightIn(min = 48.dp).toggleable(value = checked, enabled = enabled, role = Role.Switch, onValueChange = onChange),
        verticalAlignment = Alignment.CenterVertically) {
        Column(Modifier.weight(1f).padding(end = 12.dp)) {
            Text(label, style = if (description != null) MaterialTheme.typography.titleSmall else MaterialTheme.typography.bodyLarge)
            if (description != null) Text(description, style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant)
        }
        Switch(checked = checked, onCheckedChange = null, enabled = enabled)
    }
}

/** Settings sections keep stable English keys (saved state); this is their shown title. */
internal fun settingsSectionTitle(section: String): Int = when (section) {
    "Appearance" -> R.string.section_appearance
    "Language" -> R.string.section_language
    "Reading & media" -> R.string.section_reading
    "Files & startup" -> R.string.section_files
    "Writing & shortcuts" -> R.string.section_writing
    "Agent connection" -> R.string.section_agent
    "Storage" -> R.string.section_storage
    "Python" -> R.string.python_title
    else -> R.string.section_updates
}

/** The shared access notices, translated; other details are shown as they are. */
internal fun localizedAccessMessage(detail: String): Int? = when (detail) {
    DOCUMENT_ACCESS_MESSAGE -> R.string.document_access_message
    LINKED_ASSET_ACCESS_MESSAGE -> R.string.linked_access_message
    else -> null
}

/** Storage categories are measured with English labels; show them translated. */
@Composable private fun storageLabel(label: String): String = when (label) {
    "Workspace and window recovery" -> stringResource(R.string.storage_workspace)
    "Deleted-draft recovery" -> stringResource(R.string.storage_deleted_drafts)
    "Closed-note recovery" -> stringResource(R.string.storage_closed_notes)
    "Reader conflict drafts" -> stringResource(R.string.storage_conflict_drafts)
    "Execution results" -> stringResource(R.string.execution_results)
    "Other app-owned files" -> stringResource(R.string.storage_other_files)
    "Execution results (legacy cache location; preserved by Reze; Android may clear cache)" -> stringResource(R.string.storage_legacy_results)
    "Other app cache (Android may clear cache)" -> stringResource(R.string.storage_other_cache)
    else -> label
}

/** System default plus each language in its own name; Android 13+ also lists it in system settings. */
@Composable private fun LanguageSettings(activity: MainActivity) {
    val current = remember { AppLanguage.current(activity) }
    Text(stringResource(R.string.language_intro), style = MaterialTheme.typography.bodyMedium, color = MaterialTheme.colorScheme.onSurfaceVariant)
    val choices = listOf("" to stringResource(R.string.language_system)) + AppLanguage.languages
    Column(verticalArrangement = Arrangement.spacedBy(2.dp), modifier = Modifier.selectableGroup()) {
        choices.forEachIndexed { index, (tag, name) ->
            val selected = tag == current
            val outer = 20.dp; val inner = 4.dp
            val shape = RoundedCornerShape(if (index == 0) outer else inner, if (index == 0) outer else inner,
                if (index == choices.lastIndex) outer else inner, if (index == choices.lastIndex) outer else inner)
            Surface(shape = shape, color = if (selected) MaterialTheme.colorScheme.primaryContainer else MaterialTheme.colorScheme.surfaceContainerHigh,
                modifier = Modifier.fillMaxWidth().clip(shape).selectable(selected = selected, role = Role.RadioButton) {
                    if (!selected) {
                        AppLanguage.set(activity, tag)
                        if (Build.VERSION.SDK_INT < 33) activity.recreate()
                    }
                }) {
                Row(Modifier.fillMaxWidth().heightIn(min = 56.dp).padding(horizontal = 16.dp, vertical = 8.dp), verticalAlignment = Alignment.CenterVertically) {
                    Text(name, Modifier.weight(1f), style = MaterialTheme.typography.bodyLarge,
                        color = if (selected) MaterialTheme.colorScheme.onPrimaryContainer else MaterialTheme.colorScheme.onSurface)
                    if (selected) Icon(Icons.Rounded.Check, null, tint = MaterialTheme.colorScheme.onPrimaryContainer)
                }
            }
        }
    }
}

/** Closes the soft keyboard a view opened, e.g. when an editor loses focus. */
internal fun hideKeyboard(view: android.view.View) {
    view.context.getSystemService(android.view.inputmethod.InputMethodManager::class.java)?.hideSoftInputFromWindow(view.windowToken, 0)
}

@Composable internal fun ExportedDialog(done: ExportedFile, onDismiss: () -> Unit) {
    val context = androidx.compose.ui.platform.LocalContext.current
    fun launch(intent: Intent): Boolean = runCatching { context.startActivity(intent); true }.getOrDefault(false)
    AlertDialog(onDismissRequest = onDismiss,
        icon = { Icon(Icons.Rounded.CheckCircle, null) },
        title = { Text(stringResource(R.string.export_done_title)) },
        text = { Text(done.name) },
        confirmButton = { TextButton({
            launch(Intent(Intent.ACTION_VIEW).setDataAndType(android.net.Uri.parse(done.uri), done.mime).addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION)) ||
                launch(Intent(Intent.ACTION_VIEW).setData(android.net.Uri.parse(done.uri)).addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION))
            onDismiss() }) { Text(stringResource(R.string.export_open)) } },
        dismissButton = { Row {
            TextButton({
                val folder = done.folder?.let { tree -> runCatching { android.provider.DocumentsContract.buildDocumentUriUsingTree(android.net.Uri.parse(tree), android.provider.DocumentsContract.getTreeDocumentId(android.net.Uri.parse(tree))) }.getOrNull() }
                (folder != null && launch(Intent(Intent.ACTION_VIEW).setDataAndType(folder, android.provider.DocumentsContract.Document.MIME_TYPE_DIR).addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION))) ||
                    launch(Intent(android.app.DownloadManager.ACTION_VIEW_DOWNLOADS).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK))
                onDismiss() }) { Text(stringResource(R.string.export_show_in_files)) }
            TextButton(onDismiss) { Text(stringResource(R.string.done)) }
        } })
}
