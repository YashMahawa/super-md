package dev.supermd.studio

import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.animation.core.tween
import androidx.compose.foundation.gestures.detectVerticalDragGestures
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyListState
import androidx.compose.material3.MaterialTheme
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.derivedStateOf
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.geometry.CornerRadius
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch

/** Where the reader is through the note, 0..1, from the visible rows (rows differ in height). */
internal fun readProgress(first: Int, offset: Int, firstSize: Int, visible: Int, total: Int): Float {
    val scrollable = (total - visible).coerceAtLeast(0)
    if (scrollable == 0) return 0f
    val part = if (firstSize > 0) offset.toFloat() / firstSize else 0f
    return ((first + part) / scrollable).coerceIn(0f, 1f)
}

/**
 * A scrollbar for Read: a slim thumb on the trailing edge that shows while
 * the note moves and can be dragged to jump through a long note (it widens
 * under the finger). Hidden when the note fits on one screen.
 */
@Composable internal fun ReadScrollbar(list: LazyListState, top: Dp) {
    val scope = rememberCoroutineScope()
    var dragging by remember { mutableStateOf(false) }
    var recent by remember { mutableStateOf(false) }
    val info by remember { derivedStateOf {
        val layout = list.layoutInfo
        val items = layout.visibleItemsInfo
        val total = layout.totalItemsCount
        if (items.isEmpty() || total == 0 || (!list.canScrollForward && !list.canScrollBackward)) null
        else readProgress(list.firstVisibleItemIndex, list.firstVisibleItemScrollOffset, items.first().size, items.size, total) to
            (items.size.toFloat() / total).coerceIn(0.06f, 1f)
    } }
    LaunchedEffect(list.isScrollInProgress, dragging) {
        if (list.isScrollInProgress || dragging) recent = true else { delay(1200); recent = false }
    }
    val shown by animateFloatAsState(if ((recent || dragging) && info != null) 1f else 0f, tween(220), label = "scrollbar")
    val color = MaterialTheme.colorScheme.onSurfaceVariant
    val active = MaterialTheme.colorScheme.primary
    Box(Modifier.fillMaxSize().padding(top = top + 8.dp, bottom = 12.dp), contentAlignment = Alignment.TopEnd) {
        val (progress, share) = info ?: return@Box
        Box(Modifier.fillMaxHeight().width(40.dp)
            .pointerInput(list) {
                fun jump(y: Float) {
                    val total = list.layoutInfo.totalItemsCount
                    val visible = list.layoutInfo.visibleItemsInfo.size
                    val thumb = size.height * share
                    val fraction = ((y - thumb / 2) / (size.height - thumb).coerceAtLeast(1f)).coerceIn(0f, 1f)
                    scope.launch { list.scrollToItem((fraction * (total - visible).coerceAtLeast(0)).toInt()) }
                }
                detectVerticalDragGestures(
                    onDragStart = { if (shown > 0.5f) { dragging = true; jump(it.y) } },
                    onDragEnd = { dragging = false }, onDragCancel = { dragging = false },
                ) { change, _ -> if (dragging) { change.consume(); jump(change.position.y) } }
            }
            .drawBehind {
                if (shown <= 0f) return@drawBehind
                val thumb = (size.height * share).coerceAtLeast(56.dp.toPx())
                val width = (if (dragging) 12.dp else 8.dp).toPx()
                val y = (size.height - thumb) * progress
                drawRoundRect(
                    (if (dragging) active else color).copy(alpha = (if (dragging) .9f else .45f) * shown),
                    topLeft = Offset(size.width - width - 4.dp.toPx(), y), size = Size(width, thumb),
                    cornerRadius = CornerRadius(width / 2),
                )
            })
    }
}

/**
 * The same scrollbar for Live and Source: the editor reports where it is,
 * and dragging the thumb scrolls it, so long notes can be crossed quickly.
 */
@Composable internal fun EditorScrollbar(editor: NativeSourceEditor?, top: Dp) {
    if (editor == null) return
    var metrics by remember(editor) { mutableStateOf(Triple(0, 0, 0)) }
    var moved by remember(editor) { mutableStateOf(0L) }
    androidx.compose.runtime.DisposableEffect(editor) {
        editor.onScrollMetrics = { y, range, extent -> metrics = Triple(y, range, extent); moved = System.nanoTime() }
        editor.post { editor.reportScroll() }
        onDispose { if (editor.onScrollMetrics != null) editor.onScrollMetrics = null }
    }
    var dragging by remember { mutableStateOf(false) }
    var recent by remember { mutableStateOf(false) }
    LaunchedEffect(moved, dragging) {
        if (moved == 0L && !dragging) return@LaunchedEffect
        recent = true
        if (!dragging) { delay(1200); recent = false }
    }
    val (y, range, extent) = metrics
    val scrollable = range - extent
    val shown by animateFloatAsState(if ((recent || dragging) && scrollable > 0) 1f else 0f, tween(220), label = "editorScrollbar")
    if (scrollable <= 0) return
    val progress = (y.toFloat() / scrollable).coerceIn(0f, 1f)
    val share = (extent.toFloat() / range).coerceIn(0.06f, 1f)
    val color = MaterialTheme.colorScheme.onSurfaceVariant
    val active = MaterialTheme.colorScheme.primary
    Box(Modifier.fillMaxSize().padding(top = top + 8.dp, bottom = 12.dp), contentAlignment = Alignment.TopEnd) {
        Box(Modifier.fillMaxHeight().width(40.dp)
            .pointerInput(editor) {
                fun jump(at: Float) {
                    val thumb = (size.height * share).coerceAtLeast(56.dp.toPx())
                    editor.scrollToFraction((at - thumb / 2) / (size.height - thumb).coerceAtLeast(1f))
                }
                detectVerticalDragGestures(
                    onDragStart = { if (shown > 0.5f) { dragging = true; jump(it.y) } },
                    onDragEnd = { dragging = false }, onDragCancel = { dragging = false },
                ) { change, _ -> if (dragging) { change.consume(); jump(change.position.y) } }
            }
            .drawBehind {
                if (shown <= 0f) return@drawBehind
                val thumb = (size.height * share).coerceAtLeast(56.dp.toPx())
                val width = (if (dragging) 12.dp else 8.dp).toPx()
                val top = (size.height - thumb) * progress
                drawRoundRect(
                    (if (dragging) active else color).copy(alpha = (if (dragging) .9f else .45f) * shown),
                    topLeft = Offset(size.width - width - 4.dp.toPx(), top), size = Size(width, thumb),
                    cornerRadius = CornerRadius(width / 2),
                )
            })
    }
}
