package dev.supermd.studio

import dev.agichaos.reze.R

import android.graphics.Bitmap
import android.graphics.drawable.Animatable as AnimatedDrawable
import android.graphics.drawable.Drawable
import android.os.Build
import androidx.activity.compose.BackHandler
import androidx.compose.animation.AnimatedVisibility
import androidx.compose.animation.core.Animatable
import androidx.compose.animation.core.AnimationVector1D
import androidx.compose.animation.core.exponentialDecay
import androidx.compose.animation.core.spring
import androidx.compose.animation.core.tween
import androidx.compose.animation.fadeIn
import androidx.compose.animation.fadeOut
import androidx.compose.animation.slideInVertically
import androidx.compose.animation.slideOutVertically
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.background
import androidx.compose.foundation.focusable
import androidx.compose.foundation.gestures.awaitEachGesture
import androidx.compose.foundation.gestures.awaitFirstDown
import androidx.compose.foundation.gestures.calculateCentroid
import androidx.compose.foundation.gestures.calculatePan
import androidx.compose.foundation.gestures.calculateZoom
import androidx.compose.foundation.gestures.detectTapGestures
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.displayCutout
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.systemBarsIgnoringVisibility
import androidx.compose.foundation.layout.union
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.layout.windowInsetsPadding
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.rounded.Add
import androidx.compose.material.icons.rounded.Close
import androidx.compose.material.icons.rounded.FitScreen
import androidx.compose.material.icons.rounded.Remove
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material.icons.rounded.Share
import androidx.compose.material.icons.rounded.ContentCopy
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.produceState
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.runtime.withFrameNanos
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.graphics.drawscope.drawIntoCanvas
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.graphics.nativeCanvas
import androidx.compose.ui.input.key.Key
import androidx.compose.ui.input.key.KeyEventType
import androidx.compose.ui.input.key.isCtrlPressed
import androidx.compose.ui.input.key.key
import androidx.compose.ui.input.key.onPreviewKeyEvent
import androidx.compose.ui.input.key.type
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.input.pointer.positionChanged
import androidx.compose.ui.input.pointer.util.VelocityTracker
import androidx.compose.ui.layout.onSizeChanged
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalView
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.IntSize
import androidx.compose.ui.unit.dp
import androidx.core.view.WindowCompat
import androidx.core.view.WindowInsetsCompat
import androidx.core.view.WindowInsetsControllerCompat
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import kotlin.math.abs
import kotlin.math.max
import kotlin.math.min

/** What the viewer shows: a still bitmap, or an animated GIF/WebP drawable. */
internal sealed interface ViewerContent {
    val width: Int
    val height: Int
    class Still(val bitmap: Bitmap) : ViewerContent { override val width get() = bitmap.width; override val height get() = bitmap.height }
    class Moving(val drawable: Drawable, override val width: Int, override val height: Int) : ViewerContent
}

/**
 * A picture or diagram to open full screen. [load] draws it for a canvas
 * [maxSide] pixels on its long edge (diagrams render sharper than the page's
 * copy, so zooming stays crisp).
 */
internal class ViewerRequest(val title: String, val load: suspend (maxSide: Int) -> ViewerContent?)

/** Pure zoom maths shared by gestures, buttons and keys; unit tested. */
internal object ViewerMath {
    const val MAX_ZOOM = 8f
    const val DOUBLE_TAP_ZOOM = 2.5f

    /** The scale that fits an [image] inside a [box], never enlarging small pictures past 2×. */
    fun fit(image: IntSize, box: IntSize): Float {
        if (image.width <= 0 || image.height <= 0 || box.width <= 0 || box.height <= 0) return 1f
        return min(box.width.toFloat() / image.width, box.height.toFloat() / image.height)
    }

    /** How far the picture's centre may move from the box centre at [zoom] (relative to fit). */
    fun bounds(image: IntSize, box: IntSize, zoom: Float): Offset {
        val scale = fit(image, box) * zoom
        return Offset(max(0f, (image.width * scale - box.width) / 2f), max(0f, (image.height * scale - box.height) / 2f))
    }

    fun clamp(offset: Offset, limit: Offset) = Offset(offset.x.coerceIn(-limit.x, limit.x), offset.y.coerceIn(-limit.y, limit.y))

    /** Zoom by [factor] around [focus] (relative to the box centre), keeping that point still. */
    fun zoomAround(offset: Offset, zoom: Float, factor: Float, focus: Offset): Pair<Float, Offset> {
        val next = zoom * factor
        val applied = next / zoom
        return next to (offset * applied + focus * (1f - applied))
    }
}

@Composable
internal fun ImmersiveViewer(request: ViewerRequest, motion: Boolean, onDismiss: () -> Unit) {
    val palette = MaterialTheme.colorScheme
    val view = LocalView.current
    val context = LocalContext.current
    val scope = rememberCoroutineScope()
    BackHandler(onBack = onDismiss)
    var box by remember { mutableStateOf(IntSize.Zero) }
    val screenSide = remember { context.resources.displayMetrics.let { max(it.widthPixels, it.heightPixels) } }
    val content by produceState<ViewerContent?>(null, request) {
        value = withContext(Dispatchers.Default) { runCatching { request.load((screenSide * 2.5f).toInt().coerceAtMost(4096)) }.getOrNull() }
    }
    var failed by remember(request) { mutableStateOf(false) }
    LaunchedEffect(request) { delay(8000); if (content == null) failed = true }
    val zoom = remember { Animatable(1f) }
    val panX = remember { Animatable(0f) }
    val panY = remember { Animatable(0f) }
    var controls by remember { mutableStateOf(true) }
    var poke by remember { mutableIntStateOf(0) }
    val imageSize = content?.let { IntSize(it.width, it.height) } ?: IntSize.Zero
    fun settle(targetZoom: Float, targetPan: Offset) {
        val z = targetZoom.coerceIn(1f, ViewerMath.MAX_ZOOM)
        val p = ViewerMath.clamp(targetPan, ViewerMath.bounds(imageSize, box, z))
        val spec = if (motion) spring<Float>(dampingRatio = 0.9f, stiffness = 500f) else tween(0)
        scope.launch { zoom.animateTo(z, spec) }
        scope.launch { panX.animateTo(p.x, spec) }
        scope.launch { panY.animateTo(p.y, spec) }
    }
    fun zoomBy(factor: Float, focus: Offset = Offset.Zero) {
        val (z, p) = ViewerMath.zoomAround(Offset(panX.value, panY.value), zoom.value, factor, focus)
        settle(z, p)
        poke++
    }
    // A turned device or resized window keeps the zoom and re-clamps the pan.
    LaunchedEffect(box, imageSize) { if (imageSize != IntSize.Zero) settle(zoom.value, Offset(panX.value, panY.value)) }
    // Controls fade after a moment of no interaction; system bars follow them.
    LaunchedEffect(controls, poke) { if (controls) { delay(2600); controls = false } }
    DisposableEffect(controls) {
        val window = (context as? android.app.Activity)?.window
        if (window != null) WindowCompat.getInsetsController(window, view).apply {
            systemBarsBehavior = WindowInsetsControllerCompat.BEHAVIOR_SHOW_TRANSIENT_BARS_BY_SWIPE
            if (controls) show(WindowInsetsCompat.Type.systemBars()) else hide(WindowInsetsCompat.Type.systemBars())
        }
        onDispose { }
    }
    DisposableEffect(Unit) {
        onDispose {
            val window = (context as? android.app.Activity)?.window
            if (window != null) WindowCompat.getInsetsController(window, view).show(WindowInsetsCompat.Type.systemBars())
        }
    }
    val focus = remember { FocusRequester() }
    LaunchedEffect(Unit) { runCatching { focus.requestFocus() } }
    val label = stringResource(R.string.viewer_label, request.title)
    val resetLabel = stringResource(R.string.viewer_reset)
    Box(
        Modifier.fillMaxSize().background(palette.surface).testTag("immersiveViewer")
            .onSizeChanged { box = it }
            .focusRequester(focus).focusable()
            .onPreviewKeyEvent { event ->
                if (event.type != KeyEventType.KeyDown) return@onPreviewKeyEvent false
                when (event.key) {
                    Key.Escape -> { onDismiss(); true }
                    Key.Plus, Key.Equals, Key.NumPadAdd -> { zoomBy(1.25f); true }
                    Key.Minus, Key.NumPadSubtract -> { zoomBy(0.8f); true }
                    Key.Zero, Key.NumPad0 -> { settle(1f, Offset.Zero); true }
                    else -> event.isCtrlPressed && event.key == Key.W && run { onDismiss(); true }
                }
            },
    ) {
        val shown = content
        if (shown == null) {
            Box(Modifier.fillMaxSize(), contentAlignment = Alignment.Center) {
                if (failed) Text(stringResource(R.string.viewer_failed), color = palette.onSurfaceVariant)
                else CircularProgressIndicator()
            }
        } else {
            val fit = ViewerMath.fit(imageSize, box)
            // An animated drawable asks for each next frame; only then does Compose redraw.
            val frame = if (shown is ViewerContent.Moving) rememberFrameTicks(shown.drawable, motion) else 0
            Canvas(
                Modifier.fillMaxSize().semantics { contentDescription = label }
                    .pointerInputGestures(
                        onTap = { controls = !controls; poke++ },
                        onDoubleTap = { at ->
                            val focusPoint = at - Offset(box.width / 2f, box.height / 2f)
                            if (zoom.value > 1.05f) settle(1f, Offset.Zero) else zoomBy(ViewerMath.DOUBLE_TAP_ZOOM, focusPoint)
                        },
                        onTransform = { centroid, pan, factor ->
                            scope.launch {
                                val focusPoint = centroid - Offset(box.width / 2f, box.height / 2f)
                                // Past the limits the pinch resists instead of stopping dead.
                                val resisted = if (zoom.value * factor < 1f || zoom.value * factor > ViewerMath.MAX_ZOOM) 1f + (factor - 1f) * 0.35f else factor
                                val (z, p) = ViewerMath.zoomAround(Offset(panX.value, panY.value), zoom.value, resisted, focusPoint)
                                val limit = ViewerMath.bounds(imageSize, box, z)
                                val moved = p + pan
                                // Pan stops at the picture's edges (a little give past them).
                                val give = 48f
                                zoom.snapTo(z.coerceIn(0.6f, ViewerMath.MAX_ZOOM * 1.4f))
                                panX.snapTo(moved.x.coerceIn(-limit.x - give, limit.x + give))
                                panY.snapTo(moved.y.coerceIn(-limit.y - give, limit.y + give))
                            }
                        },
                        onRelease = { velocity ->
                            val z = zoom.value.coerceIn(1f, ViewerMath.MAX_ZOOM)
                            val limit = ViewerMath.bounds(imageSize, box, z)
                            if (z != zoom.value || abs(velocity.x) + abs(velocity.y) < 300f || !motion) settle(z, Offset(panX.value, panY.value))
                            else {
                                // A fling glides to a stop inside the picture's bounds.
                                scope.launch { zoom.animateTo(z) }
                                scope.launch { panX.updateBounds(-limit.x, limit.x); panX.animateDecay(velocity.x, exponentialDecay()); panX.updateBounds(null, null) }
                                scope.launch { panY.updateBounds(-limit.y, limit.y); panY.animateDecay(velocity.y, exponentialDecay()); panY.updateBounds(null, null) }
                            }
                        },
                        onInteract = { scope.launch { zoom.stop(); panX.stop(); panY.stop() } },
                    )
                    .graphicsLayer { scaleX = zoom.value; scaleY = zoom.value; translationX = panX.value; translationY = panY.value },
            ) {
                @Suppress("UNUSED_EXPRESSION") frame
                val w = imageSize.width * fit
                val h = imageSize.height * fit
                val left = (size.width - w) / 2f
                val top = (size.height - h) / 2f
                when (shown) {
                    is ViewerContent.Still -> drawImage(shown.bitmap.asImageBitmap(), dstOffset = androidx.compose.ui.unit.IntOffset(left.toInt(), top.toInt()),
                        dstSize = IntSize(w.toInt(), h.toInt()), filterQuality = androidx.compose.ui.graphics.FilterQuality.High)
                    is ViewerContent.Moving -> drawIntoCanvas { canvas ->
                        shown.drawable.setBounds(left.toInt(), top.toInt(), (left + w).toInt(), (top + h).toInt())
                        shown.drawable.draw(canvas.nativeCanvas)
                    }
                }
            }
        }
        val insets = WindowInsets.systemBarsIgnoringVisibility.union(WindowInsets.displayCutout)
        AnimatedVisibility(controls, Modifier.align(Alignment.TopCenter).fillMaxWidth(),
            enter = fadeIn(tween(if (motion) 160 else 0)) + slideInVertically(tween(if (motion) 200 else 0)) { -it / 3 },
            exit = fadeOut(tween(if (motion) 220 else 0)) + slideOutVertically(tween(if (motion) 220 else 0)) { -it / 3 }) {
            Row(Modifier.fillMaxWidth().windowInsetsPadding(insets).padding(12.dp), verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(10.dp)) {
                ViewerPill {
                    IconButton(onClick = onDismiss, Modifier.size(48.dp).testTag("viewerClose")) {
                        Icon(Icons.Rounded.Close, stringResource(R.string.viewer_close))
                    }
                }
                ViewerPill(Modifier.weight(1f, fill = false).widthIn(max = 520.dp)) {
                    Text(request.title, Modifier.padding(horizontal = 16.dp, vertical = 12.dp), maxLines = 1, overflow = TextOverflow.Ellipsis,
                        style = MaterialTheme.typography.titleSmall)
                }
            }
        }
        AnimatedVisibility(controls && content != null, Modifier.align(Alignment.BottomCenter),
            enter = fadeIn(tween(if (motion) 160 else 0)) + slideInVertically(tween(if (motion) 200 else 0)) { it / 3 },
            exit = fadeOut(tween(if (motion) 220 else 0)) + slideOutVertically(tween(if (motion) 220 else 0)) { it / 3 }) {
            ViewerPill(Modifier.windowInsetsPadding(insets).padding(16.dp)) {
                Row(Modifier.padding(horizontal = 4.dp), verticalAlignment = Alignment.CenterVertically) {
                    IconButton(onClick = { zoomBy(0.8f) }, Modifier.size(48.dp)) { Icon(Icons.Rounded.Remove, stringResource(R.string.viewer_zoom_out)) }
                    TextButton(onClick = { settle(1f, Offset.Zero); poke++ }, Modifier.semantics { contentDescription = resetLabel }) {
                        Text("${(zoom.value * 100).toInt()}%", style = MaterialTheme.typography.labelLarge)
                    }
                    IconButton(onClick = { zoomBy(1.25f) }, Modifier.size(48.dp)) { Icon(Icons.Rounded.Add, stringResource(R.string.viewer_zoom_in)) }
                    IconButton(onClick = { settle(1f, Offset.Zero); poke++ }, Modifier.size(48.dp)) { Icon(Icons.Rounded.FitScreen, stringResource(R.string.viewer_fit)) }
                    // Copy or share the picture (as on GTK's picture menu).
                    (content as? ViewerContent.Still)?.let { still ->
                        val context = androidx.compose.ui.platform.LocalContext.current
                        val scope = androidx.compose.runtime.rememberCoroutineScope()
                        val copied = stringResource(R.string.image_copied)
                        IconButton(onClick = { scope.launch {
                            val uri = viewerPng(context, still.bitmap, request.title) ?: return@launch
                            val clipboard = context.getSystemService(android.content.ClipboardManager::class.java)
                            clipboard.setPrimaryClip(android.content.ClipData.newUri(context.contentResolver, request.title.ifBlank { "image" }, uri))
                            android.widget.Toast.makeText(context, copied, android.widget.Toast.LENGTH_SHORT).show()
                        } }, Modifier.size(48.dp)) { Icon(Icons.Rounded.ContentCopy, stringResource(R.string.copy_image)) }
                        IconButton(onClick = { scope.launch {
                            val uri = viewerPng(context, still.bitmap, request.title) ?: return@launch
                            val send = android.content.Intent(android.content.Intent.ACTION_SEND).setType("image/png").putExtra(android.content.Intent.EXTRA_STREAM, uri)
                                .addFlags(android.content.Intent.FLAG_GRANT_READ_URI_PERMISSION)
                            runCatching { context.startActivity(android.content.Intent.createChooser(send, null)) }
                        } }, Modifier.size(48.dp)) { Icon(Icons.Rounded.Share, stringResource(R.string.share_image)) }
                    }
                }
            }
        }
    }
}

/** A floating translucent control surface over the canvas. */
@Composable
private fun ViewerPill(modifier: Modifier = Modifier, content: @Composable () -> Unit) {
    val palette = MaterialTheme.colorScheme
    Surface(modifier, shape = RoundedCornerShape(28.dp), color = palette.surfaceContainerHigh.copy(alpha = 0.86f),
        contentColor = palette.onSurface, tonalElevation = 3.dp, shadowElevation = 6.dp) { content() }
}

/** Taps, double taps and two-finger transforms with a release velocity, on one element. */
private fun Modifier.pointerInputGestures(
    onTap: () -> Unit,
    onDoubleTap: (Offset) -> Unit,
    onTransform: (centroid: Offset, pan: Offset, zoom: Float) -> Unit,
    onRelease: (velocity: Offset) -> Unit,
    onInteract: () -> Unit,
): Modifier = this
    .pointerInput(Unit) { detectTapGestures(onTap = { onTap() }, onDoubleTap = onDoubleTap) }
    .pointerInputTransform(onTransform, onRelease, onInteract)

private fun Modifier.pointerInputTransform(
    onTransform: (Offset, Offset, Float) -> Unit,
    onRelease: (Offset) -> Unit,
    onInteract: () -> Unit,
): Modifier = pointerInput(Unit) {
    awaitEachGesture {
        awaitFirstDown(requireUnconsumed = false)
        onInteract()
        val tracker = VelocityTracker()
        var moved = false
        do {
            val event = awaitPointerEvent()
            val factor = event.calculateZoom()
            val pan = event.calculatePan()
            val centroid = event.calculateCentroid(useCurrent = false)
            val touchSlop = viewConfiguration.touchSlop
            if (!moved && (abs(factor - 1f) > 0.01f || pan.getDistance() > touchSlop / 2)) moved = true
            if (moved && (factor != 1f || pan != Offset.Zero) && centroid.isSpecified()) {
                onTransform(centroid, pan, factor)
                event.changes.forEach { if (it.positionChanged()) it.consume() }
            }
            event.changes.firstOrNull()?.let { tracker.addPosition(it.uptimeMillis, it.position) }
        } while (event.changes.any { it.pressed })
        if (moved) onRelease(tracker.calculateVelocity().let { Offset(it.x, it.y) })
    }
}

private fun Offset.isSpecified() = x.isFinite() && y.isFinite()

/** Decodes a picture for the viewer: GIF/WebP animate (API 28+), others no larger than [maxSide]. */
internal fun decodeViewerContent(bytes: () -> java.io.InputStream, mime: String, maxSide: Int): ViewerContent? {
    if (mime.contains("svg")) {
        val text = bytes().use { it.readBytes().toString(Charsets.UTF_8) }
        return Pictures.unpackOne(NativeRender.picture(text, false, false, maxSide.toFloat(), 8f))?.let { ViewerContent.Still(it.bitmap) }
    }
    if (Build.VERSION.SDK_INT >= 28 && (mime == "image/gif" || mime == "image/webp")) {
        val data = bytes().use { it.readBytes() }
        val source = android.graphics.ImageDecoder.createSource(java.nio.ByteBuffer.wrap(data))
        var size = IntSize.Zero
        val drawable = android.graphics.ImageDecoder.decodeDrawable(source) { decoder, info, _ ->
            val (w, h) = gifDecodeSize(info.size.width, info.size.height, maxSide)
            decoder.setTargetSize(w, h)
            size = IntSize(w, h)
        }
        if (drawable is AnimatedDrawable) return ViewerContent.Moving(drawable, size.width, size.height)
        if (drawable is android.graphics.drawable.BitmapDrawable) return ViewerContent.Still(drawable.bitmap)
    }
    val bounds = android.graphics.BitmapFactory.Options().apply { inJustDecodeBounds = true }
    bytes().use { android.graphics.BitmapFactory.decodeStream(it, null, bounds) }
    var sample = 1
    while (max(bounds.outWidth, bounds.outHeight) / (sample * 2) >= maxSide) sample *= 2
    while (bounds.outWidth.toLong() * bounds.outHeight * 4 / (sample.toLong() * sample) > 48L shl 20) sample *= 2
    return bytes().use { android.graphics.BitmapFactory.decodeStream(it, null, android.graphics.BitmapFactory.Options().apply { inSampleSize = sample }) }
        ?.let { ViewerContent.Still(it) }
}

/**
 * Size an animated picture is decoded at: no larger than [maxSide] and never
 * more than 8 MiB a frame (the decoder keeps about two frames alive).
 */
internal fun gifDecodeSize(width: Int, height: Int, maxSide: Int, frameBudget: Long = 8L shl 20): Pair<Int, Int> {
    if (width <= 0 || height <= 0) return 1 to 1
    var scale = min(1f, maxSide.toFloat() / max(width, height))
    val bytes = width.toLong() * height * 4 * scale * scale
    if (bytes > frameBudget) scale *= kotlin.math.sqrt(frameBudget / bytes.toDouble()).toFloat()
    return max(1, (width * scale).toInt()) to max(1, (height * scale).toInt())
}

/**
 * Redraw ticks for an animated drawable: it invalidates itself when its next
 * frame is due, so nothing spins between frames. Same pause rules as Linux:
 * it runs while visible and motion is enabled, and stops on backgrounding or disposal.
 */
@Composable
internal fun rememberFrameTicks(drawable: Drawable, enabled: Boolean = true): Int {
    var ticks by remember(drawable) { mutableIntStateOf(0) }
    val callback = remember(drawable) {
        object : Drawable.Callback {
            override fun invalidateDrawable(who: Drawable) { ticks++ }
            override fun scheduleDrawable(who: Drawable, what: Runnable, `when`: Long) {
                android.os.Handler(android.os.Looper.getMainLooper()).postAtTime(what, who, `when`)
            }
            override fun unscheduleDrawable(who: Drawable, what: Runnable) {
                android.os.Handler(android.os.Looper.getMainLooper()).removeCallbacks(what, who)
            }
        }
    }
    val lifecycle = androidx.lifecycle.compose.LocalLifecycleOwner.current.lifecycle
    val animate = enabled && isSystemMotionEnabled(LocalContext.current)
    DisposableEffect(drawable, lifecycle, animate) {
        // Drawables hold their callback weakly: this composition keeps it alive.
        drawable.callback = callback
        val animated = drawable as? AnimatedDrawable
        val observer = androidx.lifecycle.LifecycleEventObserver { _, event ->
            when (event) {
                androidx.lifecycle.Lifecycle.Event.ON_START -> if (animate) animated?.start()
                androidx.lifecycle.Lifecycle.Event.ON_STOP -> animated?.stop()
                else -> Unit
            }
        }
        if (animate && lifecycle.currentState.isAtLeast(androidx.lifecycle.Lifecycle.State.STARTED)) animated?.start()
        lifecycle.addObserver(observer)
        onDispose { lifecycle.removeObserver(observer); animated?.stop(); drawable.callback = null }
    }
    return ticks
}

/** A picture handed to the app by another one. */
internal sealed interface IncomingPicture {
    /** Opened (VIEW): show it full screen. */
    data class View(val uri: android.net.Uri, val mime: String, val name: String) : IncomingPicture
    /** Shared in (SEND): insert into the open note. */
    data class Share(val uris: List<android.net.Uri>) : IncomingPicture
}

internal fun incomingPictureOf(intent: android.content.Intent?, resolver: android.content.ContentResolver): IncomingPicture? {
    intent ?: return null
    return when (intent.action) {
        android.content.Intent.ACTION_VIEW -> {
            val uri = intent.data ?: return null
            val mime = (intent.type ?: runCatching { resolver.getType(uri) }.getOrNull()).orEmpty()
            if (mime != "image/gif" && mime != "image/webp") return null
            val name = runCatching {
                resolver.query(uri, arrayOf(android.provider.OpenableColumns.DISPLAY_NAME), null, null, null)?.use { if (it.moveToFirst()) it.getString(0) else null }
            }.getOrNull() ?: uri.lastPathSegment?.substringAfterLast('/') ?: "GIF"
            IncomingPicture.View(uri, mime, name)
        }
        android.content.Intent.ACTION_SEND, android.content.Intent.ACTION_SEND_MULTIPLE -> {
            if (intent.type?.startsWith("image/") != true) return null
            val uris = buildList {
                intent.clipData?.let { clip -> for (i in 0 until clip.itemCount) clip.getItemAt(i).uri?.let(::add) }
                if (isEmpty()) {
                    @Suppress("DEPRECATION")
                    (intent.getParcelableExtra<android.net.Uri>(android.content.Intent.EXTRA_STREAM))?.let(::add)
                    @Suppress("DEPRECATION")
                    intent.getParcelableArrayListExtra<android.net.Uri>(android.content.Intent.EXTRA_STREAM)?.let(::addAll)
                }
            }
            uris.takeIf { it.isNotEmpty() }?.let { IncomingPicture.Share(it) }
        }
        else -> null
    }
}

/** Writes the viewed picture as a PNG the clipboard and share sheet can read. */
internal suspend fun viewerPng(context: android.content.Context, bitmap: Bitmap, title: String): android.net.Uri? =
    kotlinx.coroutines.withContext(kotlinx.coroutines.Dispatchers.IO) { runCatching {
        val folder = java.io.File(context.cacheDir, "share/pictures").apply { mkdirs() }
        val name = title.substringAfterLast('/').substringBeforeLast('.').replace(Regex("[^A-Za-z0-9._-]"), "_").ifBlank { "image" }.take(60)
        val file = java.io.File(folder, "$name.png")
        file.outputStream().use { bitmap.compress(Bitmap.CompressFormat.PNG, 100, it) }
        androidx.core.content.FileProvider.getUriForFile(context, "${context.packageName}.share", file)
    }.getOrNull() }
