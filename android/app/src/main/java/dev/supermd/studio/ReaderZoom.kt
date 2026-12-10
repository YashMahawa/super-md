package dev.supermd.studio

import androidx.compose.animation.AnimatedVisibility
import androidx.compose.animation.fadeIn
import androidx.compose.animation.fadeOut
import androidx.compose.animation.core.tween
import androidx.compose.foundation.gestures.Orientation
import androidx.compose.foundation.gestures.awaitEachGesture
import androidx.compose.foundation.gestures.awaitFirstDown
import androidx.compose.foundation.gestures.calculateCentroid
import androidx.compose.foundation.gestures.calculatePan
import androidx.compose.foundation.gestures.calculateZoom
import androidx.compose.foundation.gestures.rememberScrollableState
import androidx.compose.foundation.gestures.scrollable
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxScope
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.lazy.LazyListState
import androidx.compose.material3.FilledTonalButton
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableFloatStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clipToBounds
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.TransformOrigin
import androidx.compose.ui.input.pointer.PointerEventPass
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.layout.layout
import androidx.compose.ui.unit.Constraints
import androidx.compose.ui.unit.dp
import kotlin.math.abs
import kotlin.math.ceil
import kotlin.math.roundToInt

/** Zoom bounds and the focal maths, kept pure so they can be unit tested. */
internal object PageZoom {
    const val MIN = 0.5f
    const val MAX = 3f

    /** Sideways offset of the magnified page (negative = panned right), or the centring margin when zoomed out. */
    fun translation(zoom: Float, pan: Float, width: Float): Float = if (zoom >= 1f) -pan else (width - width * zoom) / 2f

    fun maxPan(zoom: Float, width: Float): Float = (width * zoom - width).coerceAtLeast(0f)

    /** The pan that keeps the page point under [focusX] there when the zoom goes from [old] to [new]. */
    fun panAfter(old: Float, new: Float, pan: Float, focusX: Float, width: Float): Float {
        val pageX = (focusX - translation(old, pan, width)) / old
        return if (new < 1f) 0f else (pageX * new - focusX).coerceIn(0f, maxPan(new, width))
    }

    /** How far the list scrolls (in page pixels) so the line under [focusY] stays there. */
    fun scrollAfter(old: Float, new: Float, focusY: Float, top: Float = 0f): Float =
        (focusY - lift(old, top)) / old - (focusY - lift(new, top)) / new

    /** Vertical shift that keeps the page's top inset (the toolbar gap) the same size at any zoom. */
    fun lift(zoom: Float, top: Float): Float = top * (1f - zoom)
}

/**
 * PDF-like zoom for the reading page (as Linux 0024b2aa): the page is laid
 * out once at the column width and magnified as it is, so nothing reflows and
 * wide blocks keep their size. Pinch zooms about the fingers, one finger pans
 * sideways when the page is wider than the screen (wide blocks scroll first),
 * and the zoom chip resets to 100%.
 */
@Composable internal fun ZoomablePage(zoom: Float, onZoom: (Float) -> Unit, list: LazyListState, top: androidx.compose.ui.unit.Dp = 0.dp, centerLock: Boolean = false, content: @Composable BoxScope.() -> Unit) {
    val inset = with(androidx.compose.ui.platform.LocalDensity.current) { top.toPx() }
    var scale by remember { mutableFloatStateOf(zoom.coerceIn(PageZoom.MIN, PageZoom.MAX)) }
    var pan by remember { mutableFloatStateOf(0f) }
    var width by remember { mutableFloatStateOf(0f) }
    var pinching by remember { mutableFloatStateOf(0f) }
    val report by rememberUpdatedState(onZoom)
    val locked by rememberUpdatedState(centerLock)
    // Centre lock (as on the desktop apps): a magnified page stays centred and
    // only moves up and down; unlocked, it pans sideways too.
    fun settle(value: Float) = if (locked) PageZoom.maxPan(scale, width) / 2f else value.coerceIn(0f, PageZoom.maxPan(scale, width))
    LaunchedEffect(centerLock) { pan = settle(pan) }
    LaunchedEffect(zoom) { if (pinching == 0f && abs(zoom - scale) > 0.001f) { scale = zoom.coerceIn(PageZoom.MIN, PageZoom.MAX); pan = settle(pan) } }
    val sideways = rememberScrollableState { delta ->
        val before = pan
        pan = (pan - delta).coerceIn(0f, PageZoom.maxPan(scale, width))
        before - pan
    }
    Box(Modifier.fillMaxSize().clipToBounds()
        .scrollable(sideways, Orientation.Horizontal, enabled = scale > 1f && !centerLock)
        .pointerInput(list) {
            awaitEachGesture {
                awaitFirstDown(requireUnconsumed = false, pass = PointerEventPass.Initial)
                var zoomed = false
                do {
                    val event = awaitPointerEvent(PointerEventPass.Initial)
                    if (event.changes.count { it.pressed } >= 2) {
                        pinching = 1f
                        val factor = event.calculateZoom()
                        val focus = event.calculateCentroid(useCurrent = true)
                        val move = event.calculatePan()
                        if (focus != Offset.Unspecified) {
                            val old = scale
                            val new = (old * factor).coerceIn(PageZoom.MIN, PageZoom.MAX)
                            if (new != old) {
                                pan = PageZoom.panAfter(old, new, pan, focus.x, width)
                                list.dispatchRawDelta(PageZoom.scrollAfter(old, new, focus.y, inset))
                                scale = new
                                pan = settle(pan)
                                zoomed = true
                            }
                            // Two fingers also drag the page.
                            if (move != Offset.Zero) {
                                pan = settle(pan - move.x)
                                list.dispatchRawDelta(-move.y / scale)
                            }
                        }
                        event.changes.forEach { it.consume() }
                    }
                } while (event.changes.any { it.pressed })
                pinching = 0f
                if (zoomed) report(scale)
            }
        }
        .layout { measurable, constraints ->
            val w = constraints.maxWidth; val h = constraints.maxHeight
            width = w.toFloat()
            // Laid out at the column width, as tall as the magnified view shows.
            val lift = PageZoom.lift(scale, inset)
            val page = measurable.measure(Constraints.fixed(w, ceil((h - lift) / scale).toInt().coerceAtLeast(1)))
            layout(w, h) {
                page.placeWithLayer(0, 0) {
                    scaleX = scale; scaleY = scale
                    transformOrigin = TransformOrigin(0f, 0f)
                    translationX = PageZoom.translation(scale, pan, w.toFloat())
                    translationY = lift
                }
            }
        }, content = content)
    // The percentage shows while the zoom changes and fades 1.2 s after it
    // settles; a tap on it returns to 100%.
    var chipShown by remember { mutableStateOf(false) }
    LaunchedEffect(scale) {
        if (abs(scale - 1f) <= 0.01f) { chipShown = false; return@LaunchedEffect }
        chipShown = true
        kotlinx.coroutines.delay(1200)
        chipShown = false
    }
    Box(Modifier.fillMaxSize(), contentAlignment = Alignment.BottomCenter) {
        AnimatedVisibility(chipShown, enter = fadeIn(tween(150)), exit = fadeOut(tween(250))) {
            FilledTonalButton(onClick = { scale = 1f; pan = 0f; report(1f) }, modifier = Modifier.padding(bottom = 16.dp)) {
                Text("${(scale * 100).roundToInt()}%")
            }
        }
    }
}
