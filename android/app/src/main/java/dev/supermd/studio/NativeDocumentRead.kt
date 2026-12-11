package dev.supermd.studio

import androidx.compose.foundation.gestures.animateScrollBy
import androidx.compose.material.icons.automirrored.rounded.KeyboardArrowLeft
import androidx.compose.material.icons.automirrored.rounded.KeyboardArrowRight
import dev.agichaos.reze.R

import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.material.icons.rounded.PlayArrow
import androidx.compose.material.icons.rounded.Stop
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.wrapContentWidth
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.outlined.Tune
import androidx.compose.material.icons.outlined.Lightbulb
import androidx.compose.material.icons.outlined.WarningAmber
import androidx.compose.material.icons.outlined.ErrorOutline
import androidx.compose.material.icons.outlined.CheckCircle
import androidx.compose.material.icons.outlined.TaskAlt
import androidx.compose.material.icons.outlined.FormatQuote
import androidx.compose.material.icons.outlined.Summarize
import androidx.compose.material.icons.outlined.Info
import androidx.compose.material.icons.automirrored.outlined.HelpOutline
import androidx.compose.material.icons.automirrored.outlined.ListAlt
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material.icons.outlined.Search
import androidx.compose.material.icons.outlined.KeyboardArrowUp
import androidx.compose.material.icons.outlined.KeyboardArrowDown
import androidx.compose.material.icons.outlined.Close
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.ui.focus.focusRequester
import androidx.compose.material3.Surface
import androidx.compose.material.icons.outlined.ContentCopy
import androidx.compose.material.icons.outlined.ExpandLess
import androidx.compose.material.icons.outlined.ExpandMore
import androidx.compose.ui.res.pluralStringResource
import androidx.compose.foundation.border
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.requiredSize
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.wrapContentSize
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.InlineTextContent
import androidx.compose.foundation.text.appendInlineContent
import androidx.compose.foundation.text.selection.SelectionContainer
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.foundation.gestures.awaitEachGesture
import androidx.compose.foundation.gestures.awaitFirstDown
import androidx.compose.ui.graphics.luminance
import androidx.compose.ui.input.pointer.PointerEventPass
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.foundation.gestures.detectTapGestures
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.snapshotFlow
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.runtime.produceState
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.ui.Alignment
import androidx.compose.runtime.collectAsState
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.draw.drawWithContent
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.clipToBounds
import androidx.compose.foundation.layout.widthIn
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.graphics.toArgb
import androidx.compose.ui.layout.Layout
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.text.LinkAnnotation
import androidx.compose.ui.text.Placeholder
import androidx.compose.ui.text.PlaceholderVerticalAlign
import androidx.compose.ui.text.SpanStyle
import androidx.compose.ui.text.TextLinkStyles
import androidx.compose.ui.text.buildAnnotatedString
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontStyle
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.LineHeightStyle
import androidx.compose.foundation.layout.offset
import androidx.compose.material3.LocalTextStyle
import kotlin.math.roundToInt
import androidx.compose.ui.text.style.TextDecoration
import androidx.compose.ui.text.withStyle
import androidx.compose.ui.unit.Constraints
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.em
import androidx.compose.ui.unit.sp
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import org.json.JSONArray
import org.json.JSONObject
import java.text.Normalizer
import java.util.Locale
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.stateDescription
import androidx.compose.animation.animateContentSize
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.graphics.drawscope.drawIntoCanvas
import androidx.compose.ui.graphics.nativeCanvas
import androidx.compose.ui.layout.boundsInWindow
import androidx.compose.ui.layout.onGloballyPositioned
import androidx.compose.ui.text.style.Hyphens
import androidx.compose.ui.text.style.LineBreak
import androidx.compose.ui.text.style.BaselineShift
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextDirection

internal data class NativeReadRun(val text: String, val kind: String, val marks: Int, val target: String?, val link: String? = null,
    /** A display equation's `\\tag` number, "(1)", and its `\\label`s as `eq-` anchors. */
    val tag: String? = null, val anchors: List<String> = emptyList())

/** A run as Markdown again, so copying a table gives its source: $maths$, `code`, emphasis and links. */
internal fun runMarkdown(run: NativeReadRun): String {
    if (run.kind == "math") return run.link ?: "$" + run.text + "$"
    var out = if (run.kind == "code") "`" + run.text + "`" else run.text
    if (run.marks and 4 != 0) out = "~~$out~~"
    if (run.marks and 2 != 0) out = "*$out*"
    if (run.marks and 1 != 0) out = "**$out**"
    if (run.target != null) out = "[$out](${run.target})"
    return out
}
internal data class NativeReadBlock(
    val kind: String,
    val level: Int,
    val quoteDepth: Int,
    val listDepth: Int,
    val runs: List<NativeReadRun>,
    val language: String = "",
    val callout: String? = null,
    val tableHeader: Boolean = false,
    /** Where the block starts in the note (UTF-16), or -1. */
    val source: Int = -1,
    /** A foldable callout's first state, "folded" (`[!kind]-`) or "open" (`[!kind]+`); null cannot fold. */
    val calloutFold: String? = null,
    /** The last block of a callout. */
    val calloutEnd: Boolean = false,
    /** Raw HTML `align`: "start", "center" or "end". */
    val align: String = "start",
    /** On a `<details>` summary: whether it starts open and how many blocks it folds. */
    val details: NativeDetails? = null,
    /** `<img width height>` sizes in CSS px, by run index. */
    val imageSizes: Map<Int, NativeImageSize> = emptyMap(),
    /** Set by [foldDetails] on a shown summary: its section number (by order), else -1. */
    val summary: Int = -1,
    val summaryOpen: Boolean = false,
) {
    val plainText get() = runs.joinToString(separator = "") { it.text }
}

internal data class NativeDetails(val open: Boolean, val body: Int)
internal data class NativeImageSize(val width: Int?, val height: Int?) {
    /** The width asked for, in CSS px, given the picture's aspect (as GTK's `html_width`). */
    fun widthFor(aspect: Float): Float? = width?.toFloat() ?: height?.takeIf { aspect.isFinite() && aspect > 0f }?.let { it * aspect }
}

/** Compose's text alignment for a block's raw HTML `align`. */
internal fun textAlignFor(align: String): TextAlign = when (align) {
    "center" -> TextAlign.Center
    "end" -> TextAlign.End
    else -> TextAlign.Unspecified
}

/**
 * The blocks Read shows with `<details>` sections folded: a closed section's
 * body is left out (nested sections with it), and each shown summary carries
 * its section number and state. [toggled] holds the sections flipped from
 * their default (`<details open>` starts open, others closed), numbered by
 * order in the note as GTK numbers them.
 */
internal fun foldDetails(blocks: List<NativeReadBlock>, toggled: Set<Int>): List<NativeReadBlock> {
    if (blocks.none { it.details != null }) return blocks
    val out = ArrayList<NativeReadBlock>(blocks.size)
    var seen = 0
    var hiddenUntil = 0
    blocks.forEachIndexed { index, block ->
        val details = block.details
        val number = if (details != null) seen++ else -1
        if (index < hiddenUntil) return@forEachIndexed
        if (details == null) { out += block; return@forEachIndexed }
        val open = details.open != (number in toggled)
        if (!open) hiddenUntil = index + 1 + details.body
        out += block.copy(summary = number, summaryOpen = open)
    }
    return out
}

internal fun decodeNativeDocument(payload: String): List<NativeReadBlock> {
    val blocks = JSONArray(payload)
    return List(blocks.length()) { index ->
        val block = blocks.getJSONObject(index)
        val runs = block.getJSONArray("runs")
        NativeReadBlock(block.getString("kind"), block.getInt("level"), block.getInt("quoteDepth"), block.getInt("listDepth"),
            List(runs.length()) { runIndex ->
                val run = runs.getJSONObject(runIndex)
                NativeReadRun(run.getString("text"), run.getString("kind"), run.getInt("marks"), run.optString("target").ifEmpty { null }, run.optString("link").ifEmpty { null },
                    run.optString("tag").ifEmpty { null }, run.optJSONArray("anchors")?.let { list -> List(list.length()) { list.getString(it) } }.orEmpty())
            },
            block.optString("language"), block.optString("callout").takeIf { block.has("callout") && !block.isNull("callout") },
            block.optBoolean("tableHeader"), block.optInt("source", -1), block.optString("calloutFold").ifEmpty { null }, block.optBoolean("calloutEnd"),
            block.optString("align").ifEmpty { "start" },
            block.optJSONObject("details")?.let { NativeDetails(it.optBoolean("open"), it.optInt("body")) },
            block.optJSONArray("imageSizes")?.let { sizes ->
                (0 until sizes.length()).associate { at ->
                    val size = sizes.getJSONObject(at)
                    fun dimension(name: String) = if (size.has(name) && !size.isNull(name)) size.getInt(name) else null
                    size.getInt("run") to NativeImageSize(dimension("width"), dimension("height"))
                }
            }.orEmpty())
    }
}

/** What one list row shows: a block, a whole table, or a quote/callout box. */
internal sealed interface ReadItem {
    data class Single(val block: NativeReadBlock) : ReadItem
    data class Table(val rows: List<NativeReadBlock>) : ReadItem
    data class Quote(val blocks: List<NativeReadBlock>, val callout: String?) : ReadItem
}

/** Groups table rows and quoted blocks so each draws as one box. */
internal fun readItems(blocks: List<NativeReadBlock>): List<ReadItem> {
    val items = ArrayList<ReadItem>()
    var index = 0
    while (index < blocks.size) {
        val block = blocks[index]
        var end = index + 1
        items += when {
            block.kind == "tableRow" -> {
                while (end < blocks.size && blocks[end].kind == "tableRow") end++
                ReadItem.Table(blocks.subList(index, end))
            }
            block.quoteDepth > 0 -> {
                // One box per callout: it ends at its last block, and a new
                // callout straight after starts its own box.
                if (!(block.callout != null && block.calloutEnd))
                    while (end < blocks.size && blocks[end].quoteDepth > 0 && blocks[end].callout == null) {
                        end++
                        if (blocks[end - 1].calloutEnd) break
                    }
                ReadItem.Quote(blocks.subList(index, end), block.callout)
            }
            else -> ReadItem.Single(block)
        }
        index = end
    }
    return items
}

/** A table row's cells: GFM cells are separated by tabs in text runs. */
internal fun tableCells(row: NativeReadBlock): List<List<NativeReadRun>> {
    val cells = mutableListOf(mutableListOf<NativeReadRun>())
    row.runs.forEach { run ->
        if (run.kind != "text" || '\t' !in run.text) { cells.last() += run; return@forEach }
        run.text.split('\t').forEachIndexed { part, text ->
            if (part > 0) cells += mutableListOf<NativeReadRun>()
            if (text.isNotEmpty()) cells.last() += run.copy(text = text)
        }
    }
    return cells
}

private val headingPunctuation = Regex("""[^\p{L}\p{N}_\s-]""")
private val headingSpacing = Regex("""\s+""")
private val headingScale = floatArrayOf(2f, 1.5f, 1.17f, 1f, 0.83f, 0.67f)

private fun nativeHeadingSlug(title: String): String =
    Normalizer.normalize(title, Normalizer.Form.NFKC).lowercase(Locale.ROOT)
        .replace(headingPunctuation, "").trim().replace(headingSpacing, "-")

internal fun canOpenNativeAndroidRead(note: Note): Boolean = note.id.isNotEmpty() && note.content.length <= 4_000_000

/** Reading settings and services every block needs. */
internal data class ReadContext(
    val size: Float,
    val lineHeight: Float,
    val dark: Boolean,
    val ink: Color,
    val accent: Color,
    val openLink: (String) -> Unit,
    val openAsset: (String) -> ReaderAssetSource?,
    val runPython: (suspend (String) -> JSONObject)?,
    val openViewer: ((ViewerRequest) -> Unit)? = null,
    val peekLink: ((String) -> Unit)? = null,
    val presentSteps: ((StepPresentation) -> Unit)? = null,
    val motion: Boolean = true,
    /** Find-in-note text: every occurrence is tinted. */
    val highlight: String = "",
    val highlightColor: Color = Color.Unspecified,
    /** Image / diagram appearance: original, invert-dark, auto, monochrome or contrast. */
    val imageMode: String = "auto",
    val svgMode: String = "auto",
    val paper: Color = Color.White,
    /** Settings › Break wide equations: off by default, wide equations scroll sideways. */
    val breakEquations: Boolean = false,
    /** Opens or closes `<details>` section N. */
    val toggleDetails: (Int) -> Unit = {},
)

@Composable
internal fun NativeDocumentRead(
    note: Note,
    chromeHeight: Dp,
    size: Float,
    lineHeight: Float,
    query: String,
    fontFamily: FontFamily = FontFamily.Default,
    widthPercent: Float = 100f,
    searchRequest: Int,
    searchDirection: Int,
    jump: Int?,
    anchor: String?,
    onJumped: () -> Unit,
    onMatches: (Int, Int) -> Unit = { _, _ -> },
    onOutline: (JSONArray) -> Unit,
    onLink: (String) -> Unit,
    dark: Boolean = false,
    openAsset: (String) -> ReaderAssetSource? = { null },
    runPython: (suspend (String) -> JSONObject)? = null,
    span: FloatArray? = null,
    openViewer: ((ViewerRequest) -> Unit)? = null,
    peekLink: ((String) -> Unit)? = null,
    presentSteps: ((StepPresentation) -> Unit)? = null,
    motion: Boolean = true,
    initialReadingOffset: Int = 0,
    linkedReadingOffset: Int? = null,
    onReadingOffsetChanged: (Int) -> Unit = {},
    zoom: Float = 1f,
    centerLock: Boolean = true,
    imageAppearance: String = "auto",
    svgAppearance: String = "auto",
    onZoom: (Float) -> Unit = {},
) {
    val result by produceState<Result<List<NativeReadBlock>>?>(null, note.id, note.content) {
        value = withContext(Dispatchers.Default) {
            try {
                Result.success(decodeNativeDocument(NativeRender.document(note.content)))
            } catch (error: CancellationException) {
                throw error
            } catch (error: Exception) {
                Result.failure(error)
            } catch (error: LinkageError) {
                Result.failure(error)
            }
        }
    }
    // `<details>` sections opened or closed by the reader, by order in the note.
    var toggledDetails by remember(note.id) { mutableStateOf(emptySet<Int>()) }
    val blocks = result?.getOrNull()
    val items = remember(blocks, toggledDetails) { blocks?.let { readItems(foldDetails(it, toggledDetails)) } }
    if (items == null) {
        Box(Modifier.fillMaxSize().padding(top = chromeHeight), contentAlignment = Alignment.Center) {
            if (result != null) Text(stringResource(R.string.reader_failed))
        }
        return
    }
    val initialIndex = remember(note.id, items) {
        itemIndexForOffset(items, initialReadingOffset)
    }
    val properties = remember(note.content) { noteProperties(note.content) }
    val list = rememberLazyListState(initialFirstVisibleItemIndex = initialIndex)
    val trackReadingOffset by rememberUpdatedState(onReadingOffsetChanged)
    var linkedIndex by remember(list) { mutableStateOf<Int?>(null) }
    LaunchedEffect(linkedReadingOffset, items) {
        val offset = linkedReadingOffset ?: return@LaunchedEffect
        val index = itemIndexForOffset(items, offset)
        if (index != list.firstVisibleItemIndex && index in items.indices) {
            linkedIndex = index
            list.scrollToItem(index)
        }
    }
    LaunchedEffect(list, items) {
        snapshotFlow { list.firstVisibleItemIndex }.collect { index ->
            val fromLinkedPane = linkedIndex == index
            linkedIndex = null
            if (!fromLinkedPane) items.getOrNull(index)?.let(::readItemOffset)?.takeIf { it >= 0 }?.let(trackReadingOffset)
        }
    }
    // The visible rows as fractions of the note, for agents asking what is on screen.
    if (span != null) LaunchedEffect(list, items) {
        snapshotFlow { list.firstVisibleItemIndex to (list.layoutInfo.visibleItemsInfo.lastOrNull()?.index ?: 0) }.collect { (first, last) ->
            span[0] = first / items.size.coerceAtLeast(1).toFloat(); span[1] = (last + 1) / items.size.coerceAtLeast(1).toFloat()
        }
    }
    val headings = remember(items) {
        items.withIndex().filter { (it.value as? ReadItem.Single)?.block?.kind == "heading" }
            .map { (index, item) -> index to (item as ReadItem.Single).block }
    }
    LaunchedEffect(headings) {
        onOutline(JSONArray(headings.map { (index, block) ->
            JSONObject().put("id", "native:$index").put("title", block.plainText).put("level", block.level).put("offset", index)
        }))
    }
    LaunchedEffect(jump, anchor, items) {
        if (jump == null && anchor == null) return@LaunchedEffect
        val resolved = jump ?: anchor?.takeIf { it.startsWith("^") }?.let { blockAnchorItem(note.content, it.removePrefix("^"), items) }
            ?: anchor?.takeIf { it.startsWith("eq-") }?.let { equationItem(it, items) }
            ?: headings.firstOrNull { nativeHeadingSlug(it.second.plainText) == nativeHeadingSlug(anchor.orEmpty()) }?.first
        if (resolved != null && resolved in items.indices) list.scrollToItem(resolved)
        onJumped()
    }
    // Find in note, as GTK's find bar: every row holding the text, a running
    // "n of total" count, and next/previous stepping through the rows.
    val pattern = remember(query, FindOptions.matchCase, FindOptions.wholeWord, FindOptions.regex) { if (query.isBlank()) null else findPattern(query) }
    val hits = remember(pattern, items) {
        if (pattern == null) emptyList() else items.indices.mapNotNull { index ->
            val count = findMatches(itemText(items[index]), pattern).size
            if (count > 0) index to count else null
        }
    }
    var hit by remember(query, items) { androidx.compose.runtime.mutableIntStateOf(-1) }
    val chromeHeightPx = with(LocalDensity.current) { chromeHeight.roundToPx() }
    LaunchedEffect(searchRequest, hits) {
        if (hits.isEmpty()) { onMatches(0, 0); return@LaunchedEffect }
        hit = if (hit < 0) hits.indexOfFirst { it.first >= list.firstVisibleItemIndex }.let { if (it < 0) 0 else it }
            else if (searchRequest == 0) hit else Math.floorMod(hit + searchDirection, hits.size)
        list.animateScrollToItem(hits[hit].first, -(chromeHeightPx + 24))
        onMatches(hits.take(hit).sumOf { it.second } + 1, hits.sumOf { it.second })
    }
    val palette = MaterialTheme.colorScheme
    val openLink by rememberUpdatedState(onLink)
    val context = remember(size, lineHeight, dark, palette.onSurface, palette.primary, runPython, openAsset, openViewer, peekLink, presentSteps, motion, query, imageAppearance, svgAppearance) {
        ReadContext(size, lineHeight, dark, palette.onSurface, palette.primary, { openLink(it) }, openAsset, runPython, openViewer, peekLink, presentSteps, motion,
            query.trim(), Color(0xFFF6C945).copy(alpha = if (dark) .45f else .6f), imageAppearance, svgAppearance, palette.surface,
            toggleDetails = { number -> toggledDetails = if (number in toggledDetails) toggledDetails - number else toggledDetails + number })
    }
    val selection = androidx.compose.foundation.text.selection.TextSelectionColors(palette.primary, palette.primary.copy(alpha = if (dark) .34f else .26f))
    androidx.compose.runtime.CompositionLocalProvider(androidx.compose.foundation.text.selection.LocalTextSelectionColors provides selection) { SelectionContainer { ZoomablePage(zoom, onZoom, list, chromeHeight, centerLock) { androidx.compose.runtime.CompositionLocalProvider(LocalFormulaSharpness provides formulaSharpness(zoom)) {
        androidx.compose.foundation.layout.BoxWithConstraints(Modifier.fillMaxSize()) {
        // The reading width setting sets the column; the rest is even margins.
        val side = ((maxWidth.value - readingColumn(maxWidth.value, widthPercent)) / 2f).coerceAtLeast(12f).dp
        androidx.compose.material3.ProvideTextStyle(LocalTextStyle.current.copy(fontFamily = fontFamily)) {
        LazyColumn(
            state = list,
            // Transparent, so the theme's artwork and pattern show behind the page.
            modifier = Modifier.fillMaxSize(),
            contentPadding = PaddingValues(start = side, end = side, top = chromeHeight + 18.dp, bottom = 64.dp),
        ) {
            items(items.size, key = { "${readItemOffset(items[it])}:$it" }, contentType = { items[it]::class }) { index ->
                // Front matter shows as a properties card above the first block (indices stay jump targets).
                Column {
                    if (index == 0) properties?.let { PropertiesCard(it, context.size) }
                    when (val item = items[index]) {
                        is ReadItem.Single -> ReadBlock(item.block, context)
                        is ReadItem.Table -> ReadTable(item.rows, context)
                        is ReadItem.Quote -> ReadQuote(item, context)
                    }
                }
            }
        }
        } }
    } } }
    ReadScrollbar(list, chromeHeight) }
}

/** A short note excerpt drawn like Read (maths, lists, quotes), for the link preview card. */
@Composable
internal fun ReadExcerpt(markdown: String, modifier: Modifier = Modifier) {
    val items by produceState<List<ReadItem>?>(null, markdown) {
        value = withContext(Dispatchers.Default) {
            runCatching { readItems(foldDetails(decodeNativeDocument(NativeRender.document(markdown)), emptySet())) }.getOrNull()
        }
    }
    val palette = MaterialTheme.colorScheme
    val dark = palette.surface.luminance() < 0.5f
    val context = remember(palette.onSurfaceVariant, palette.primary, dark) {
        ReadContext(15f, 1.5f, dark, palette.onSurfaceVariant, palette.primary, {}, { null }, null)
    }
    val shown = items
    if (shown == null) Text(markdown, modifier, color = palette.onSurfaceVariant)
    else Column(modifier) {
        shown.forEach { item ->
            when (item) {
                is ReadItem.Single -> ReadBlock(item.block, context)
                is ReadItem.Table -> ReadTable(item.rows, context)
                is ReadItem.Quote -> ReadQuote(item, context)
            }
        }
    }
}

internal fun itemIndexForOffset(items: List<ReadItem>, offset: Int): Int =
    items.indexOfLast { readItemOffset(it) in 0..offset }.coerceAtLeast(0)

internal fun readItemOffset(item: ReadItem): Int = when (item) {
    is ReadItem.Single -> item.block.source
    is ReadItem.Table -> item.rows.first().source
    is ReadItem.Quote -> item.blocks.first().source
}

private fun itemText(item: ReadItem): String = when (item) {
    is ReadItem.Single -> item.block.plainText
    is ReadItem.Table -> item.rows.joinToString("\n") { it.plainText }
    is ReadItem.Quote -> item.blocks.joinToString("\n") { it.plainText }
}

@Composable
private fun ReadBlock(block: NativeReadBlock, context: ReadContext) {
    val palette = MaterialTheme.colorScheme
    if (block.summary >= 0) return DetailsSummary(block, context)
    when (block.kind) {
        "rule" -> HorizontalDivider(Modifier.padding(vertical = 16.dp), color = palette.outlineVariant)
        "code" -> ReadCode(block, context)
        "heading" -> {
            val scale = headingScale[(block.level - 1).coerceIn(0, 5)]
            // Headings get room above them, as on the desktop apps, so sections read apart.
            Paragraph(block.runs, context, context.size * scale, Modifier.padding(top = (context.size * scale * 1.05f).dp, bottom = (context.size * 0.5f).dp).semantics { heading() },
                weight = if (block.level == 1) FontWeight.ExtraBold else FontWeight.Bold, leading = 1.23f, align = textAlignFor(block.align))
        }
        // Paragraphs breathe (about 0.9 em apart); list items sit closer but
        // still clear of each other. As on GTK, a list marker hangs in its own
        // column, so wrapped lines line up with the item's text, and only
        // nested lists step in.
        else -> {
            val depth = block.listDepth.coerceAtMost(6)
            val step = context.size * 1.5f
            val bottom = (context.size * if (depth > 0) 0.6f else 0.9f).dp
            val split = remember(block) { listMarker(block) }
            if (depth > 0 && split != null) {
                val (marker, rest) = split
                if (marker == "☐" || marker == "☑") {
                    // A task: a drawn box (the same on every platform), centred on the
                    // first line's x-height; a done item's text reads muted.
                    val checked = marker == "☑"
                    val muted = palette.onSurfaceVariant
                    val text = if (checked) context.copy(ink = muted) else context
                    val boxBaseline = with(LocalDensity.current) { TaskBoxGeometry.baselineFromTop(context.size).dp.roundToPx() }
                    Row(Modifier.padding(start = ((depth - 1) * step).dp, bottom = bottom)) {
                        TaskBox(checked, marker, context.size, muted, context.accent, palette.onPrimary,
                            Modifier.alignBy { boxBaseline })
                        androidx.compose.runtime.CompositionLocalProvider(androidx.compose.material3.LocalContentColor provides if (checked) muted else androidx.compose.material3.LocalContentColor.current) {
                            Segments(rest, text, Modifier.weight(1f).alignBy(androidx.compose.ui.layout.FirstBaseline))
                        }
                    }
                    return
                }
                Row(Modifier.padding(start = ((depth - 1) * step).dp, bottom = bottom)) {
                    val bullet = marker.length == 1
                    Text(
                        buildAnnotatedString { if (bullet) withStyle(SpanStyle(fontSize = 1.4.em)) { append(marker) } else append(marker) },
                        Modifier.widthIn(min = step.dp).padding(end = (context.size * 0.3f).dp),
                        fontSize = context.size.sp, lineHeight = (context.size * context.lineHeight).sp,
                        color = context.ink.copy(alpha = if (bullet) 0.85f else 1f),
                        style = LocalTextStyle.current.copy(lineHeightStyle = GROWING_LINES, fontFeatureSettings = "tnum"),
                    )
                    Segments(rest, context, Modifier.weight(1f))
                }
            } else Segments(block, context, Modifier.padding(start = (depth * step).dp, bottom = bottom))
        }
    }
}

/** A `<details>` summary: a ▸/▾ in the accent and its text; a tap shows or hides the section. */
@Composable
private fun DetailsSummary(block: NativeReadBlock, context: ReadContext) {
    val heading = block.kind == "heading"
    val size = if (heading) context.size * headingScale[(block.level - 1).coerceIn(0, 5)] else context.size
    val state = stringResource(if (block.summaryOpen) R.string.callout_expanded else R.string.callout_collapsed)
    Row(
        Modifier.fillMaxWidth().padding(bottom = (context.size * 0.6f).dp)
            .clickable(role = androidx.compose.ui.semantics.Role.Button, onClickLabel = block.plainText) { context.toggleDetails(block.summary) }
            .semantics { stateDescription = state },
        verticalAlignment = Alignment.Top,
    ) {
        Text(if (block.summaryOpen) "▾" else "▸", Modifier.widthIn(min = (context.size * 1.3f).dp), color = context.accent,
            fontSize = size.sp, lineHeight = (size * context.lineHeight).sp)
        Paragraph(block.runs, context, size, Modifier.weight(1f), weight = if (heading) FontWeight.Bold else FontWeight.SemiBold,
            align = textAlignFor(block.align))
    }
}

/** A list item's marker (a bullet by depth, as on GTK, or its number) and the block without it. */
private fun listMarker(block: NativeReadBlock): Pair<String, NativeReadBlock>? {
    val first = block.runs.firstOrNull() ?: return null
    val number = Regex("^(\\d+[.)])\\s+").find(first.text)
    val marker = when {
        first.text.startsWith("• ") -> when (block.listDepth) { 0, 1 -> "•"; 2 -> "◦"; else -> "▪" }
        // A task's box stands where its bullet would.
        first.text.startsWith("☐ ") || first.text.startsWith("☑ ") -> first.text.substring(0, 1)
        number != null -> number.groupValues[1]
        else -> return null
    }
    val cut = if (number != null && !first.text.startsWith("• ") && !first.text.startsWith("☐ ") && !first.text.startsWith("☑ ")) number.value.length else 2
    val rest = listOf(first.copy(text = first.text.substring(cut))) + block.runs.drop(1)
    return marker to block.copy(runs = rest)
}

/** Splits a paragraph at display maths and pictures, which stand on their own lines. */
@Composable
private fun Segments(block: NativeReadBlock, context: ReadContext, modifier: Modifier) {
    val pieces = remember(block) {
        val out = ArrayList<List<NativeReadRun>>()
        var text = ArrayList<NativeReadRun>()
        block.runs.forEach { run ->
            if (run.kind == "displayMath" || run.kind == "image") {
                if (text.any { it.text.isNotBlank() }) out += text
                out += listOf(run)
                text = ArrayList()
            } else text += run
        }
        if (text.any { it.text.isNotBlank() }) out += text
        // Text after display maths starts on its own line: drop the space
        // (or newline) the source had there, and any trailing one.
        out.map { piece ->
            if (piece.size == 1 && piece[0].kind in setOf("displayMath", "image")) piece
            else piece.toMutableList().also { list ->
                list[0] = list[0].copy(text = list[0].text.trimStart())
                list[list.lastIndex] = list[list.lastIndex].copy(text = list[list.lastIndex].text.trimEnd())
            }
        }
    }
    Column(modifier, verticalArrangement = Arrangement.spacedBy((context.size * 0.6f).dp)) {
        pieces.forEach { piece ->
            val only = piece.singleOrNull()
            when (only?.kind) {
                "displayMath" -> DisplayMath(only.text, context, only.tag)
                "image" -> ReadPicture(only.target.orEmpty(), only.text, context, link = only.link,
                    htmlSize = block.imageSizes[block.runs.indexOfFirst { it === only }], align = block.align)
                else -> Paragraph(piece, context, context.size, Modifier, align = textAlignFor(block.align))
            }
        }
    }
}

/** Text with inline maths drawn by the shared typesetter, baseline-aligned. */
@Composable
private fun Paragraph(
    sourceRuns: List<NativeReadRun>, context: ReadContext, size: Float, modifier: Modifier,
    weight: FontWeight = FontWeight.Normal, leading: Float = context.lineHeight, keepFormulasWhole: Boolean = false,
    align: TextAlign = TextAlign.Unspecified,
) {
    // A long formula may break after a relation (=, ≈, ⟹ …) like text, as a
    // browser cannot, so it wraps instead of shrinking or running off the edge.
    val runs = remember(sourceRuns, keepFormulasWhole) { if (keepFormulasWhole) sourceRuns else breakableFormulas(sourceRuns) }
    val density = LocalDensity.current
    val pxPerPt = Pictures.mathScale(with(density) { size.sp.toPx() })
    val maths = remember(runs) { runs.filter { it.kind == "math" }.map { it.text to false } }
    val drawn = readFormulas(maths, pxPerPt, context.ink.toArgb())
    // The widest a formula may be: the window less page margins and a list indent.
    val columnPx = with(density) { (androidx.compose.ui.platform.LocalConfiguration.current.screenWidthDp.dp - 88.dp).toPx() }
    val inline = HashMap<String, InlineTextContent>()
    // Compose sizes a paragraph's minimum line height from its first line only,
    // so a tall formula on a later line would paint over the line above. The
    // tallest formula's slot sets every line of its paragraph instead.
    var tallestSlot = 0f
    val text = buildAnnotatedString {
        var math = 0
        runs.forEach { run ->
            val style = SpanStyle(
                fontWeight = FontWeight.Bold.takeIf { run.marks and 1 != 0 },
                fontStyle = FontStyle.Italic.takeIf { run.marks and 2 != 0 },
                textDecoration = TextDecoration.LineThrough.takeIf { run.marks and 4 != 0 },
                fontFamily = FontFamily.Monospace.takeIf { run.kind == "code" },
                background = if (run.kind == "code") context.ink.copy(alpha = 0.08f) else Color.Unspecified,
                // `<sub>`/`<sup>` from raw HTML, at GTK's 0.75 scale.
                baselineShift = when {
                    run.marks and 8 != 0 -> BaselineShift.Subscript
                    run.marks and 16 != 0 -> BaselineShift.Superscript
                    else -> null
                },
                fontSize = if (run.marks and 24 != 0) 0.75.em else androidx.compose.ui.unit.TextUnit.Unspecified,
            )
            val mathIndex = if (run.kind == "math") math++ else -1
            val picture = drawn?.getOrNull(mathIndex)
            when {
                picture != null -> {
                    val id = "m$mathIndex"
                    val emPx = with(density) { size.sp.toPx() }
                    val limit = if (keepFormulasWhole) Float.MAX_VALUE else columnPx
                    inline[id] = mathContent(picture, density, emPx, limit)
                    tallestSlot = maxOf(tallestSlot, mathSlot(picture, emPx, limit))
                    // Copying a selection gives the formula's Markdown source, dollars included.
                    appendInlineContent(id, run.link ?: ("$" + run.text + "$"))
                }
                mathIndex >= 0 && drawn == null -> {
                    val id = "m$mathIndex"
                    val width = size * (run.text.length * .36f).coerceIn(1f, 8f)
                    inline[id] = InlineTextContent(Placeholder(width.sp, size.sp, PlaceholderVerticalAlign.TextCenter)) {}
                    appendInlineContent(id, run.link ?: ("$" + run.text + "$"))
                }
                run.target != null && run.kind != "math" -> {
                    pushLink(LinkAnnotation.Clickable(run.target, TextLinkStyles(SpanStyle(color = context.accent, textDecoration = TextDecoration.Underline))) { context.openLink(run.target) })
                    withStyle(style) { append(run.text) }
                    pop()
                }
                else -> withStyle(if (run.kind == "math") style.copy(fontFamily = FontFamily.Serif, fontStyle = FontStyle.Italic) else style) { append(run.text) }
            }
        }
        // Find in note: tint every occurrence of the searched text.
        val needle = context.highlight
        if (needle.isNotEmpty()) {
            val plain = toAnnotatedString().text
            for (range in findMatches(plain, findPattern(needle))) {
                addStyle(SpanStyle(background = context.highlightColor), range.first, range.last + 1)
            }
        }
    }
    // A long press on a link shows its preview card instead of selecting text.
    var laidOut by remember { mutableStateOf<androidx.compose.ui.text.TextLayoutResult?>(null) }
    val peek = context.peekLink?.takeIf { runs.any { it.target != null } }?.let { show ->
        Modifier.pointerInput(text) {
            awaitEachGesture {
                val down = awaitFirstDown(requireUnconsumed = false, pass = PointerEventPass.Initial)
                val offset = laidOut?.getOffsetForPosition(down.position) ?: return@awaitEachGesture
                val target = text.getLinkAnnotations(offset, offset).firstNotNullOfOrNull { (it.item as? LinkAnnotation.Clickable)?.tag }
                    ?: return@awaitEachGesture
                val released = withTimeoutOrNull((viewConfiguration.longPressTimeoutMillis * 0.8f).toLong()) {
                    while (true) {
                        val change = awaitPointerEvent(PointerEventPass.Initial).changes.firstOrNull { it.id == down.id } ?: break
                        if (!change.pressed || (change.position - down.position).getDistance() > viewConfiguration.touchSlop) break
                    }
                    true
                }
                if (released != null) return@awaitEachGesture
                show(target)
                // The rest of this press belongs to the card, not to selection or the link.
                while (true) {
                    val event = awaitPointerEvent(PointerEventPass.Initial)
                    event.changes.forEach { it.consume() }
                    if (event.changes.none { it.pressed }) break
                }
            }
        }
    } ?: Modifier
    // Minimum, not fixed, line height: a line holding a tall formula grows.
    // In a table cell the widest formula sets the cell's least width: a formula
    // never breaks, and its placeholder's text would otherwise let the cell be
    // measured narrower than the formula, clipping it.
    val formulaWidth = if (keepFormulasWhole) with(density) { (drawn?.maxOfOrNull { it?.width ?: 0f } ?: 0f).toDp() } else 0.dp
    Text(text, modifier.widthIn(min = formulaWidth).fillMaxWidth().then(peek), onTextLayout = { laidOut = it }, inlineContent = inline, fontSize = size.sp,
        lineHeight = maxOf((size * leading).sp.value, with(density) { (tallestSlot + 0.12f * size.sp.toPx()).toSp().value }).sp, fontWeight = weight, textAlign = align,
        style = LocalTextStyle.current.copy(lineHeightStyle = GROWING_LINES, textDirection = TextDirection.Content, lineBreak = NOTE_LINE_BREAK, hyphens = Hyphens.None))
}

/**
 * A formula placeholder centred on the text's middle (about 0.34 em above
 * the baseline) and padded to be symmetric, so it reserves room for the
 * formula's depth below the baseline as well as its height above, and the
 * line grows instead of overlapping its neighbours.
 */
/** The height [mathContent] reserves for [picture], in pixels. */
private fun mathSlot(picture: Drawn, emPx: Float, maxWidthPx: Float): Float {
    val k = if (maxWidthPx > 0f && picture.width > maxWidthPx) maxWidthPx / picture.width else 1f
    val middle = 0.34f * emPx
    return 2 * (maxOf(picture.base * k - middle, (picture.height - picture.base) * k + middle) + 0.08f * emPx)
}

private fun mathContent(picture: Drawn, density: androidx.compose.ui.unit.Density, emPx: Float, maxWidthPx: Float = Float.MAX_VALUE): InlineTextContent = with(density) {
    // Last resort only: a single unbreakable piece wider than the whole column.
    val k = if (maxWidthPx > 0f && picture.width > maxWidthPx) maxWidthPx / picture.width else 1f
    val middle = 0.34f * emPx
    val above = picture.base * k - middle
    val below = (picture.height - picture.base) * k + middle
    val half = maxOf(above, below) + 0.08f * emPx
    InlineTextContent(Placeholder((picture.width * k).toSp(), (2 * half).toSp(), PlaceholderVerticalAlign.TextCenter)) {
        Image(picture.bitmap.asImageBitmap(), null,
            Modifier.wrapContentSize(Alignment.TopStart, unbounded = true)
                .offset { androidx.compose.ui.unit.IntOffset(0, (half - above).roundToInt()) }
                .requiredSize((picture.width * k).toDp(), (picture.height * k).toDp()))
    }
}

@Composable
private fun DisplayMath(tex: String, context: ReadContext, tag: String? = null) {
    val density = LocalDensity.current
    val pxPerPt = Pictures.mathScale(with(density) { context.size.sp.toPx() })
    val formulas = remember(tex) { listOf(tex to true) }
    val result = readFormulas(formulas, pxPerPt, context.ink.toArgb())
    // Wider than the page: break it after its relations, each piece on as
    // few lines as fit, centred (scrolling sideways stays for the rare
    // formula with nothing to break at).
    val parts = remember(tex) { relationParts(tex) }
    val columnPx = with(density) { (androidx.compose.ui.platform.LocalConfiguration.current.screenWidthDp.dp - 56.dp).toPx() }
    val wide = (result?.firstOrNull()?.width ?: 0f) > columnPx
    if (context.breakEquations && wide && parts.size > 1) {
        val pieces = readFormulas(remember(parts) { parts.map { it to true } }, pxPerPt, context.ink.toArgb())
        if (pieces != null && pieces.none { it == null }) {
            val emPx = with(density) { context.size.sp.toPx() }
            val inline = HashMap<String, InlineTextContent>()
            val text = buildAnnotatedString {
                pieces.forEachIndexed { index, piece ->
                    inline["p$index"] = mathContent(piece!!, density, emPx, columnPx)
                    if (index > 0) append(" ")
                    appendInlineContent("p$index", if (index == 0) "$$" + tex.trim().replace('\n', ' ') + "$$" else "\u200B")
                }
                if (tag != null) append("\u2003$tag")
            }
            Text(text, Modifier.fillMaxWidth().padding(vertical = 10.dp), inlineContent = inline, textAlign = androidx.compose.ui.text.style.TextAlign.Center,
                lineHeight = (context.size * 1.2f).sp, style = LocalTextStyle.current.copy(lineHeightStyle = GROWING_LINES))
            return
        }
    }
    val sideways = rememberScrollState()
    // A wide equation scrolls sideways; a fade at the edge shows there is
    // more. No buttons over it: they hid the formula's end.
    Box(Modifier.fillMaxWidth()) {
    // `\tag{…}`: the number at the right margin, as MathJax sets it.
    if (tag != null) Text(tag, Modifier.align(Alignment.CenterEnd), color = context.ink)
    Box(Modifier.fillMaxWidth().padding(end = if (tag != null) (context.size * 2.5f).dp else 0.dp).sidewaysFade(sideways).horizontalScroll(sideways).padding(vertical = 10.dp), contentAlignment = Alignment.Center) {
        val picture = result?.firstOrNull()
        when {
            picture != null -> with(density) {
                // A text holding the picture, so a selection takes the whole
                // formula with the text around it and copies its $$ source.
                val description = stringResource(R.string.formula_description, tex)
                val content = remember(picture) { mapOf("f" to InlineTextContent(Placeholder(picture.width.toSp(), picture.height.toSp(), PlaceholderVerticalAlign.TextCenter)) {
                    Image(picture.bitmap.asImageBitmap(), description, Modifier.size(picture.width.toDp(), picture.height.toDp()))
                }) }
                Text(buildAnnotatedString { appendInlineContent("f", "$$" + tex.trim().replace('\n', ' ') + "$$") }, inlineContent = content,
                    lineHeight = picture.height.toSp(), style = LocalTextStyle.current.copy(lineHeightStyle = GROWING_LINES))
            }
            result == null -> Box(Modifier.size(context.size.dp).semantics { contentDescription = tex })
            else -> Text(tex, fontFamily = FontFamily.Monospace, color = context.ink.copy(alpha = 0.6f),
                style = LocalTextStyle.current.copy(textDirection = TextDirection.Ltr))
        }
    }
    }
}

/**
 * Pending formulas reserve their place. Keep raw source available only if
 * the typesetter still fails, and reload when size or theme ink changes.
 */
@Composable
private fun readFormulas(formulas: List<Pair<String, Boolean>>, scale: Float, ink: Int): List<Drawn?>? =
    key(formulas, scale, ink) {
        // Typeset finer once a pinch zoom settles, as GTK re-renders at the
        // new scale; the old pictures stay up meanwhile, so nothing jumps.
        val sharp = LocalFormulaSharpness.current
        fun cachedAt(sharp: Float) = formulas.map { Pictures.cached(Pictures.mathKey(it.first, it.second, scale * sharp, ink))?.let { d -> Drawn(d.bitmap, d.baseline, sharp) } }
            .takeIf { it.none { draw -> draw == null } }
        val state = remember { mutableStateOf(cachedAt(sharp) ?: cachedAt(1f)) }
        LaunchedEffect(sharp) {
            if (state.value?.firstOrNull { it != null }?.sharp == sharp) return@LaunchedEffect
            state.value = cachedAt(sharp) ?: Pictures.formulas(formulas, scale * sharp, ink).map { d -> d?.let { Drawn(it.bitmap, it.baseline, sharp) } }
        }
        state.value
    }

/** How much finer than the page formulas are typeset: the settled zoom, in half steps. */
internal val LocalFormulaSharpness = androidx.compose.runtime.compositionLocalOf { 1f }

internal fun formulaSharpness(zoom: Float): Float = if (zoom <= 1.05f) 1f else (kotlin.math.ceil(zoom * 2f) / 2f).coerceAtMost(3f)

/** A note picture (local, portable or SVG) or a Mermaid diagram, fitted to the column. */
@Composable
private fun ReadPicture(source: String, alt: String, context: ReadContext, mermaid: String? = null, link: String? = null, svg: String? = null,
    htmlSize: NativeImageSize? = null, align: String = "start") {
    // A YouTube thumbnail inside a link is a video card (when the setting is on).
    val vector = mermaid ?: svg
    val video = remember(source, link) { link?.let { MarkdownEditing.youtubeThumbnailId(source) } }
    if (video != null && link != null) return YouTubeCard(video, alt, link, context)
    var visible by remember(source, vector) { mutableStateOf(false) }
    BoxWithConstraints(Modifier.fillMaxWidth().padding(vertical = 4.dp).onGloballyPositioned {
        val bounds = it.boundsInWindow()
        visible = bounds.width > 0f && bounds.height > 0f
    }) {
        val width = constraints.maxWidth
        // Raster pictures are sized like CSS pixels (one per dp, as on Linux), up to the column.
        var raster by remember(source, vector) { mutableStateOf(false) }
        val drawn by produceState<Drawn?>(null, source, vector, width, context.dark, mermaid != null, context.imageMode, context.svgMode, context.paper, context.ink) {
            var isSvg = vector != null
            val plain = runCatching {
                if (vector != null) Pictures.vector(vector, mermaid != null, context.dark, width)
                else context.openAsset(source)?.let { asset ->
                    raster = !asset.mime.contains("svg")
                    isSvg = asset.mime.contains("svg")
                    Pictures.image(asset.fingerprint, width, asset.mime.contains("svg"), asset.open)
                }
            }.getOrNull()
            value = plain
            // The appearance setting (Settings › Reading › Images & diagrams).
            val mode = if (isSvg) context.svgMode else context.imageMode
            if (plain != null && mode != "original") value = withContext(Dispatchers.Default) {
                runCatching { Drawn(adaptPicture(plain.bitmap, mode, context.dark, context.paper.toArgb(), context.ink.toArgb()), plain.baseline) }.getOrDefault(plain)
            }
        }
        // Decode animated frames only when this row intersects the viewport.
        val moving by produceState<ViewerContent.Moving?>(null, source, width, visible, context.motion) {
            if (!visible || !context.motion || vector != null || android.os.Build.VERSION.SDK_INT < 28) {
                value = null
                return@produceState
            }
            value = withContext(Dispatchers.IO) {
                runCatching {
                    context.openAsset(source)?.takeIf { it.mime == "image/gif" || it.mime == "image/webp" }
                        ?.let { decodeViewerContent(it.open, it.mime, width) as? ViewerContent.Moving }
                }.getOrNull()
            }
        }
        val density = LocalDensity.current
        val title = alt.ifBlank { source.substringAfterLast('/') }
        val viewerTitle = if (vector != null) stringResource(R.string.viewer_diagram) else title
        drawn?.let { picture ->
            // `<img width height>`: that size (CSS px at the reading size), never wider than the column.
            val asked = htmlSize?.widthFor(picture.bitmap.width.toFloat() / picture.bitmap.height.coerceAtLeast(1))
                ?.let { (it * context.size / 18f).coerceAtLeast(8f) * density.density }
            val scale = minOf(width.toFloat() / picture.bitmap.width, if (raster) density.density else 1f)
                .let { fitted -> if (asked != null) minOf(width.toFloat(), asked) / picture.bitmap.width else fitted }
            // A tap opens the picture or diagram in the immersive viewer, drawn
            // again at screen resolution so zooming stays sharp.
            val open = if (link != null) ({ context.openLink(link) }) else context.openViewer?.let { show -> {
                show(ViewerRequest(viewerTitle) { maxSide ->
                    // The viewer shows the picture as Read does, theme appearance included.
                    fun adapt(content: ViewerContent?, svg: Boolean): ViewerContent? {
                        val mode = if (svg) context.svgMode else context.imageMode
                        val still = content as? ViewerContent.Still ?: return content
                        if (mode == "original") return content
                        return runCatching { ViewerContent.Still(adaptPicture(still.bitmap, mode, context.dark, context.paper.toArgb(), context.ink.toArgb())) }.getOrDefault(content)
                    }
                    withContext(Dispatchers.Default) {
                        if (vector != null) adapt(Pictures.viewerVector(vector, mermaid != null, context.dark, maxSide)?.let { ViewerContent.Still(it.bitmap) }, true)
                        else context.openAsset(source)?.let { asset -> adapt(decodeViewerContent(asset.open, asset.mime, maxSide), asset.mime.contains("svg")) }
                    }
                })
            } }
            with(density) {
                // Pictures centre in the column unless their block is aligned to its end.
                val frame = Modifier.align(if (align == "end") Alignment.CenterEnd else Alignment.Center)
                    .clip(RoundedCornerShape(if (asked != null && asked < 200f * density.density) 0.dp else 12.dp))
                    .then(if (open != null) Modifier.clickable(onClickLabel = stringResource(R.string.viewer_open), onClick = open) else Modifier)
                    .width((picture.bitmap.width * scale).toDp()).height((picture.bitmap.height * scale).toDp())
                val animation = moving
                if (animation != null) {
                    val ticks = rememberFrameTicks(animation.drawable, visible && context.motion)
                    androidx.compose.foundation.Canvas(frame.semantics { contentDescription = title }) {
                        @Suppress("UNUSED_EXPRESSION") ticks
                        drawIntoCanvas { canvas ->
                            animation.drawable.setBounds(0, 0, size.width.toInt(), size.height.toInt())
                            animation.drawable.draw(canvas.nativeCanvas)
                        }
                    }
                } else Image(picture.bitmap.asImageBitmap(), title, frame)
            }
        } ?: Text(alt.ifBlank { source }, color = context.ink.copy(alpha = 0.6f), fontSize = (context.size * 0.9f).sp)
    }
}

@Composable
private fun ReadCode(block: NativeReadBlock, context: ReadContext) {
    // reze-* is the current fence family; smd-* stays readable for older notes.
    val language = block.language.lowercase(Locale.ROOT).let { if (it.startsWith("reze-")) "smd-" + it.removePrefix("reze-") else it }
    if (language == "smd-steps") {
        ReadStepFence(block.plainText, context) { CodeContents(block, context, language) }
        return
    }
    if (language == "mermaid") return ReadPicture("", stringResource(R.string.diagram_description, block.plainText.trim()), context, mermaid = block.plainText)
    if (language == "svg" || language == "smd-tree" || language == "smd-diagram") {
        val svg = produceState<String?>(null, language, block.plainText) {
            value = withContext(Dispatchers.Default) {
                val request = JSONObject().put("op", "diagramSvg").put("kind", language).put("text", block.plainText)
                org.json.JSONTokener(NativeRender.edit(request.toString())).nextValue() as? String
            }
        }.value
        if (svg != null) return ReadPicture("", stringResource(R.string.viewer_diagram), context, svg = svg)
    }
    if (language == "smd-chart" && ReadChart(block.plainText, context.size)) return
    CodeContents(block, context, language)
}

@Composable
private fun CodeContents(block: NativeReadBlock, context: ReadContext, language: String) {
    val palette = MaterialTheme.colorScheme
    val code = block.plainText.trimEnd('\n')
    val clipboard = androidx.compose.ui.platform.LocalClipboardManager.current
    val toast = androidx.compose.ui.platform.LocalContext.current
    var folded by remember(block) { mutableStateOf(false) }
    val cell = remember(block.plainText) { CellRun() }
    val cellScope = rememberCoroutineScope()
    val failed = stringResource(R.string.python_failed)
    val lines = code.count { it == '\n' } + 1
    val dark = context.dark
    val colours = remember(dark, palette.primary) { CodeColours(palette.primary, if (dark) Color(0xFF8BD5A0) else Color(0xFF1E7A3C),
        if (dark) Color(0xFFF2B866) else Color(0xFFA0570B), palette.onSurfaceVariant) }
    val highlighted = remember(code, language, colours) { highlightCode(code, language, colours) }
    Column(Modifier.fillMaxWidth().padding(bottom = 12.dp).clip(RoundedCornerShape(16.dp)).background(palette.surfaceContainerHigh)) {
        // The header GTK and Windows draw: language, line count, copy, fold.
        Row(Modifier.fillMaxWidth().background(palette.surfaceContainerHighest).padding(start = 2.dp, end = 4.dp), verticalAlignment = Alignment.CenterVertically) {
            // Collapse on the left, as on the desktop apps.
            IconButton({ folded = !folded }) {
                Icon(if (folded) Icons.Outlined.ExpandMore else Icons.Outlined.ExpandLess,
                    stringResource(if (folded) R.string.expand_code else R.string.collapse_code), Modifier.size(20.dp), tint = palette.onSurfaceVariant)
            }
            Text(language.ifEmpty { "text" }.let { if (it.startsWith("smd-")) "reze-" + it.removePrefix("smd-") else it },
                color = palette.primary, fontSize = 13.sp, fontWeight = FontWeight.Medium)
            Text(pluralStringResource(R.plurals.code_lines, lines, lines), Modifier.padding(start = 10.dp).weight(1f),
                color = palette.onSurfaceVariant, fontSize = 12.sp)
            // Run is a triangle beside Copy.
            val runner = context.runPython?.takeIf { language == "python" }
            // While it runs, the same button stops it (the worker is killed).
            val stopped = stringResource(R.string.python_stopped)
            if (runner != null) IconButton({ if (cell.running) cell.stop(stopped) else cell.start(cellScope, block.plainText, failed, runner) }) {
                if (cell.running) Box(contentAlignment = Alignment.Center) {
                    androidx.compose.material3.CircularProgressIndicator(Modifier.size(26.dp), strokeWidth = 2.dp)
                    Icon(Icons.Rounded.Stop, stringResource(R.string.python_stop), Modifier.size(14.dp), tint = palette.primary)
                }
                else Icon(Icons.Rounded.PlayArrow, stringResource(R.string.run), Modifier.size(22.dp), tint = palette.primary)
            }
            IconButton({ clipboard.setText(androidx.compose.ui.text.AnnotatedString(code))
                android.widget.Toast.makeText(toast, R.string.code_copied, android.widget.Toast.LENGTH_SHORT).show() }) {
                Icon(Icons.Outlined.ContentCopy, stringResource(R.string.copy_code), Modifier.size(18.dp), tint = palette.onSurfaceVariant)
            }
        }
        if (!folded) Column(Modifier.padding(14.dp, 10.dp, 14.dp, 14.dp)) {
        val sideways = rememberScrollState()
        Text(highlighted, Modifier.sidewaysFade(sideways).horizontalScroll(sideways),
            fontFamily = FontFamily.Monospace, fontSize = (context.size * 0.88f).sp, lineHeight = (context.size * 1.4f).sp, softWrap = false,
            style = LocalTextStyle.current.copy(textDirection = TextDirection.Content))
        context.runPython?.takeIf { language == "python" }?.let { PythonCell(block.plainText, context, cell, it) }
        }
    }
}

internal data class CodeColours(val keyword: Color, val string: Color, val number: Color, val comment: Color)

private val CODE_KEYWORDS = ("and as assert async await break case catch class const continue def default del do elif else enum except export extends " +
    "false final finally fn for from func function if impl import in interface is lambda let loop match mod mut new nil None not null or " +
    "package pass private protected pub public raise return self static struct super switch this throw throws trait true True False try type " +
    "typeof use val var void when where while with yield").split(' ').toSet()
private val CODE_TOKENS = Regex("""(#[^\n]*|//[^\n]*|/\*[\s\S]*?\*/|--[^\n]*)|("(?:\\.|[^"\\\n])*"|'(?:\\.|[^'\\\n])*'|`[^`]*`)|\b(\d[\d_.xXa-fA-F]*)\b|\b([A-Za-z_][A-Za-z0-9_]*)\b""")

/** A small, language-agnostic highlighter: comments, strings, numbers, keywords. */
internal fun highlightCode(code: String, language: String, colours: CodeColours): androidx.compose.ui.text.AnnotatedString = buildAnnotatedString {
    append(code)
    if (code.length > 60_000 || language in setOf("", "text", "txt", "plain", "markdown", "md")) return@buildAnnotatedString
    // '#' starts a comment only in languages that use it, and '--' only in SQL/Lua/Haskell.
    val hashComments = language in setOf("python", "py", "sh", "bash", "zsh", "shell", "ruby", "rb", "r", "yaml", "yml", "toml", "perl", "make", "makefile", "dockerfile", "nix", "conf", "ini")
    val dashComments = language in setOf("sql", "lua", "haskell", "hs")
    CODE_TOKENS.findAll(code).forEach { match ->
        val (comment, string, number, word) = match.destructured
        val style = when {
            comment.isNotEmpty() -> when {
                comment.startsWith("#") && !hashComments -> null
                comment.startsWith("--") && !dashComments -> null
                else -> SpanStyle(color = colours.comment, fontStyle = FontStyle.Italic)
            }
            string.isNotEmpty() -> SpanStyle(color = colours.string)
            number.isNotEmpty() -> SpanStyle(color = colours.number)
            word in CODE_KEYWORDS -> SpanStyle(color = colours.keyword, fontWeight = FontWeight.SemiBold)
            else -> null
        }
        if (style != null) addStyle(style, match.range.first, match.range.last + 1)
    }
}

@Composable
internal fun ReadStepMarkdown(markdown: String, context: ReadContext) {
    val items by produceState<List<ReadItem>>(emptyList(), markdown) {
        value = withContext(Dispatchers.Default) {
            readItems(foldDetails(decodeNativeDocument(NativeRender.document(markdown)), emptySet()))
        }
    }
    items.forEach { item ->
        when (item) {
            is ReadItem.Single -> ReadBlock(item.block, context)
            is ReadItem.Table -> ReadTable(item.rows, context)
            is ReadItem.Quote -> ReadQuote(item, context)
        }
    }
}

@Composable
private fun ReadQuote(item: ReadItem.Quote, context: ReadContext) {
    val palette = MaterialTheme.colorScheme
    val kind = item.callout?.lowercase(Locale.ROOT)
    // As on Linux: the page surface with an 8% accent wash, a 36% hairline,
    // a 4 px accent bar inset 12 px, and the kind's icon before the title.
    val accent = if (kind == null) palette.outline else calloutColor(kind, context.dark, palette.primary)
    val shape = RoundedCornerShape(14.dp)
    Box(Modifier.fillMaxWidth().padding(bottom = 12.dp).clip(shape).background(palette.surface).background(accent.copy(alpha = if (kind == null) 0.05f else 0.08f))
        .border(1.dp, accent.copy(alpha = if (kind == null) 0.3f else 0.36f), shape)) {
        Box(Modifier.matchParentSize().padding(vertical = 12.dp).wrapContentWidth(Alignment.Start).width(4.dp)
            .clip(RoundedCornerShape(topEnd = 4.dp, bottomEnd = 4.dp)).background(accent.copy(alpha = if (kind == null) 0.5f else 1f)))
        // `[!kind]-` starts folded and `[!kind]+` open, as Obsidian; the title folds it.
        val fold = item.blocks.firstOrNull()?.calloutFold?.takeIf { kind != null }
        var open by androidx.compose.runtime.saveable.rememberSaveable(item.blocks.firstOrNull()?.source) { mutableStateOf(fold != "folded") }
        Column(Modifier.fillMaxWidth().padding(start = 20.dp, end = 16.dp, top = 12.dp, bottom = if (open) 2.dp else 10.dp)
            .animateContentSize()) {
            item.blocks.forEachIndexed { index, block ->
                if (index == 0 && kind != null) {
                    val title = block.plainText.substringBefore('\n')
                    val name = title.ifBlank { kind.replaceFirstChar { it.titlecase(Locale.ROOT) } }
                    val stateText = stringResource(if (open) R.string.callout_expanded else R.string.callout_collapsed)
                    Row(Modifier.fillMaxWidth().padding(bottom = if (open) 6.dp else 0.dp)
                        .then(if (fold != null) Modifier.clickable(role = androidx.compose.ui.semantics.Role.Button,
                            onClickLabel = name) { open = !open }.semantics { stateDescription = stateText } else Modifier),
                        verticalAlignment = Alignment.CenterVertically) {
                        Icon(calloutIcon(kind), null, Modifier.size((context.size * 1.15f).dp), tint = accent)
                        Text(name, Modifier.padding(start = 8.dp).weight(1f),
                            fontWeight = FontWeight.SemiBold, color = accent, fontSize = context.size.sp,
                            style = LocalTextStyle.current.copy(textDirection = TextDirection.Content))
                        if (fold != null) Icon(Icons.Outlined.ExpandMore, null,
                            Modifier.size((context.size * 1.3f).dp).graphicsLayer { rotationZ = if (open) 180f else 0f }, tint = accent)
                    }
                    val rest = block.runs.dropTitle(title.length)
                    if (open && rest.isNotEmpty()) ReadBlock(block.copy(runs = rest), context)
                } else if (open) ReadBlock(block, context)
            }
        }
    }
}

/** Callout accents shared with Linux (light pages get the deeper shade). */
internal fun calloutColor(kind: String, dark: Boolean, primary: Color): Color = when (kind) {
    "tip", "hint", "success", "check", "done" -> if (dark) Color(0xff39aa7a) else Color(0xff1b6948)
    "warning", "caution", "attention" -> if (dark) Color(0xffd49a3d) else Color(0xff7d520d)
    "error", "danger", "failure", "fail", "missing", "bug" -> if (dark) Color(0xffdf6f72) else Color(0xffa52b30)
    "info", "question", "faq", "help" -> if (dark) Color(0xff65a7e6) else Color(0xff245d92)
    "example", "abstract", "summary", "tldr" -> if (dark) Color(0xffad8be3) else Color(0xff6b3998)
    else -> primary
}

private fun calloutIcon(kind: String): androidx.compose.ui.graphics.vector.ImageVector = when (kind) {
    "tip", "hint" -> Icons.Outlined.Lightbulb
    "warning", "caution", "attention" -> Icons.Outlined.WarningAmber
    "error", "danger", "failure", "fail", "missing", "bug" -> Icons.Outlined.ErrorOutline
    "success", "check", "done" -> Icons.Outlined.CheckCircle
    "question", "faq", "help" -> Icons.AutoMirrored.Outlined.HelpOutline
    "answer", "solution" -> Icons.Outlined.TaskAlt
    "example" -> Icons.AutoMirrored.Outlined.ListAlt
    "quote", "cite" -> Icons.Outlined.FormatQuote
    "abstract", "summary", "tldr" -> Icons.Outlined.Summarize
    else -> Icons.Outlined.Info
}

private fun List<NativeReadRun>.dropTitle(length: Int): List<NativeReadRun> {
    var skip = length + 1
    return mapNotNull { run ->
        if (skip <= 0) return@mapNotNull run
        val cut = minOf(skip, run.text.length)
        skip -= cut
        run.copy(text = run.text.substring(cut)).takeIf { it.text.isNotEmpty() }
    }
}

/** Columns sized to their widest cell (capped), scrolling sideways when wide. */
@Composable
private fun ReadTable(rows: List<NativeReadBlock>, context: ReadContext) {
    val palette = MaterialTheme.colorScheme
    val cells = remember(rows) { rows.map(::tableCells) }
    val columns = cells.maxOf { it.size }
    val density = LocalDensity.current
    val mathColumns = remember(cells) { BooleanArray(columns) { c -> cells.any { row -> row.getOrElse(c) { emptyList() }.any { it.kind == "math" } } } }
    androidx.compose.foundation.layout.BoxWithConstraints(Modifier.fillMaxWidth().padding(bottom = 12.dp)) {
    val viewport = constraints.maxWidth
    // Row bottoms from the last layout: the header band and the row rules are
    // drawn full row height and width, never per cell (cells differ in height).
    val bands = remember(rows) { mutableListOf<Int>() }
    val headerRows = remember(rows) { rows.takeWhile { it.tableHeader }.size }
    val rule = palette.outlineVariant.copy(alpha = .55f)
    val band = palette.surfaceContainerHighest
    val clipboard = androidx.compose.ui.platform.LocalClipboardManager.current
    val toast = androidx.compose.ui.platform.LocalContext.current
    // Double-tap copies the table as Markdown (long-press stays text selection).
    val markdown = remember(cells) {
        cells.mapIndexed { index, line ->
            val row = "| " + List(columns) { c -> line.getOrElse(c) { emptyList() }.joinToString("") { runMarkdown(it) }.replace("|", "\\|").trim() }.joinToString(" | ") + " |"
            if (index == 0 && rows[0].tableHeader) row + "\n|" + " --- |".repeat(columns) else row
        }.joinToString("\n")
    }
    Box(Modifier.fillMaxWidth().clip(RoundedCornerShape(16.dp)).background(palette.surfaceContainer)
        .pointerInput(markdown) { detectTapGestures(onDoubleTap = {
            clipboard.setText(androidx.compose.ui.text.AnnotatedString(markdown))
            android.widget.Toast.makeText(toast, R.string.table_copied, android.widget.Toast.LENGTH_SHORT).show()
        }) }
        .let { box -> val sideways = rememberScrollState(); box.sidewaysFade(sideways).horizontalScroll(sideways) }) {
        Layout(modifier = Modifier.drawBehind {
            if (headerRows > 0 && bands.size >= headerRows) drawRect(band, size = androidx.compose.ui.geometry.Size(size.width, bands[headerRows - 1].toFloat()))
            val stroke = 1.dp.toPx()
            for (index in headerRows until bands.size - 1) {
                val y = bands[index].toFloat()
                drawLine(rule, androidx.compose.ui.geometry.Offset(0f, y), androidx.compose.ui.geometry.Offset(size.width, y), stroke)
            }
        }, content = {
            cells.forEachIndexed { row, line ->
                repeat(columns) { column ->
                    val header = rows[row].tableHeader
                    // A cell paints only inside itself: no fragments in its neighbours.
                    Box(Modifier.clipToBounds().padding(12.dp, 8.dp)) {
                        Paragraph(line.getOrElse(column) { emptyList() }.map { if (it.kind == "code") it.copy(text = breakableCode(it.text)) else it }, context, context.size * 0.94f, Modifier,
                            weight = if (header) FontWeight.Bold else FontWeight.Normal, leading = 1.4f, keepFormulasWhole = true)
                    }
                }
            }
        }) { measurables, constraints ->
            // The shared rule (smd-core table_layout): words stay whole up to
            // 14 em, prose wraps to about four lines before anything squeezes,
            // spare room is shared, and only a table too wide even then scrolls.
            val em = with(density) { (context.size * 0.94f).sp.toPx() }
            val pad = with(density) { 24.dp.toPx() }
            val measures = List(columns) { column ->
                val cellsOf = (column until measurables.size step columns)
                val word = cellsOf.maxOf { measurables[it].minIntrinsicWidth(Constraints.Infinity) }.toFloat()
                val line = cellsOf.maxOf { measurables[it].maxIntrinsicWidth(Constraints.Infinity) }.toFloat()
                // Formulas never break: a column holding one keeps its whole width.
                if (mathColumns[column]) ColumnMeasure(word, word, line) else ColumnMeasure(word, 0f, line)
            }
            val widths = tableColumnWidths(measures, viewport.toFloat(), em).first.let { w ->
                IntArray(columns) { w[it].roundToInt().coerceAtLeast(pad.roundToInt()) }
            }
            val placeables = measurables.mapIndexed { index, m -> m.measure(Constraints.fixedWidth(widths[index % columns])) }
            val heights = placeables.chunked(columns).map { row -> row.maxOf { it.height } }
            bands.clear(); heights.runningReduce(Int::plus).let(bands::addAll)
            layout(widths.sum(), heights.sum()) {
                var y = 0
                placeables.chunked(columns).forEachIndexed { row, line ->
                    var x = 0
                    // placeRelative mirrors the columns in a right-to-left layout.
                    line.forEachIndexed { column, placeable -> placeable.placeRelative(x, y); x += widths[column] }
                    y += heights[row]
                }
            }
        }
    }
    }
}


/** A Python cell's run state, shared by the header's Run triangle and the output below. */
internal class CellRun {
    var output by mutableStateOf<JSONObject?>(null)
    var running by mutableStateOf(false)
    var job: kotlinx.coroutines.Job? = null
}

private fun CellRun.start(scope: kotlinx.coroutines.CoroutineScope, code: String, failed: String, run: suspend (String) -> JSONObject) {
    if (running) return
    running = true
    job = scope.launch {
        try {
            output = runCatching { run(code) }.getOrElse {
                if (it is kotlinx.coroutines.CancellationException) throw it
                JSONObject().put("stderr", it.message ?: failed)
            }
        } finally {
            running = false
            job = null
        }
    }
}

/** Cancels the run; the runner kills its Python worker on cancellation. */
private fun CellRun.stop(message: String) {
    job?.cancel()
    output = JSONObject().put("stderr", message)
}

/** Runs a Python cell in the app's Python worker; shows text and SVG figures. */
@Composable
private fun PythonCell(code: String, context: ReadContext, cell: CellRun, run: suspend (String) -> JSONObject) {
    var output by cell::output
    var running by cell::running
    val scope = rememberCoroutineScope()
    val failed = stringResource(R.string.python_failed)
    val result = output ?: return
    val printed = (result.optString("stdout") + result.optString("stderr")).trimEnd()
    if (printed.isNotEmpty()) Text(printed, fontFamily = FontFamily.Monospace, fontSize = 14.sp)
    // A missing package installs right here, then the cell runs again.
    result.optString("missing").takeIf { it.isNotEmpty() && it != "null" }?.let { missing ->
        val app = androidx.compose.ui.platform.LocalContext.current.applicationContext as android.app.Application
        val packages by PythonPackages.state.collectAsState()
        val installing = packages.busy?.second == missing
        Text(stringResource(R.string.python_missing_module, missing))
        androidx.compose.material3.FilledTonalButton(enabled = packages.busy == null && !running, onClick = {
            PythonPackages.run(app, PythonPackages.Job.Install, missing) { ok ->
                if (ok) scope.launch {
                    running = true
                    output = runCatching { run(code) }.getOrElse { JSONObject().put("stderr", it.message ?: failed) }
                    running = false
                }
            }
        }) { Text(stringResource(if (installing) R.string.python_installing else R.string.python_install_module, missing)) }
        // A failed install says so here (offline, no Android build, a bad download), as Settings › Python does.
        packages.outcome?.takeIf { !it.ok && it.job == PythonPackages.Job.Install && it.name.equals(missing, ignoreCase = true) }?.let { outcome ->
            Text(stringResource(R.string.python_install_failed, missing), color = MaterialTheme.colorScheme.error)
            if (outcome.details.isNotBlank()) Text(outcome.details, fontFamily = FontFamily.Monospace, fontSize = 13.sp, color = MaterialTheme.colorScheme.error)
        }
    }
    val figures = result.optJSONArray("images") ?: return
    for (index in 0 until figures.length()) {
        val svg = remember(figures, index) {
            runCatching { String(android.util.Base64.decode(figures.getString(index).substringAfter(','), 0)) }.getOrNull()
        } ?: continue
        BoxWithConstraints(Modifier.fillMaxWidth()) {
            val width = constraints.maxWidth
            val drawn by produceState<Drawn?>(null, svg, width) { value = Pictures.vector(svg, false, context.dark, width) }
            drawn?.let { with(LocalDensity.current) { Image(it.bitmap.asImageBitmap(), stringResource(R.string.figure), Modifier.size(it.bitmap.width.toDp(), it.bitmap.height.toDp())) } }
        }
    }
}

@Composable
internal fun NativeReadFindBar(query: String, onQuery: (String) -> Unit, current: Int, total: Int, onStep: (Int) -> Unit, onDismiss: () -> Unit) {
    // A find bar above the keyboard, as on the desktop apps: it searches as you
    // type, tints every match, counts them and steps with the arrows or Enter.
    val focus = remember { androidx.compose.ui.focus.FocusRequester() }
    LaunchedEffect(Unit) { focus.requestFocus() }
    androidx.activity.compose.BackHandler(onBack = onDismiss)
    Box(Modifier.fillMaxSize().imePadding().navigationBarsPadding(), contentAlignment = Alignment.BottomCenter) {
        Surface(Modifier.padding(12.dp).fillMaxWidth(), shape = RoundedCornerShape(28.dp), color = MaterialTheme.colorScheme.surfaceContainerHigh, tonalElevation = 6.dp, shadowElevation = 6.dp) {
            Row(Modifier.padding(start = 16.dp, end = 4.dp), verticalAlignment = Alignment.CenterVertically) {
                Icon(Icons.Outlined.Search, null, tint = MaterialTheme.colorScheme.onSurfaceVariant)
                androidx.compose.foundation.text.BasicTextField(query, onQuery, Modifier.weight(1f).padding(horizontal = 12.dp, vertical = 16.dp).focusRequester(focus),
                    singleLine = true, textStyle = LocalTextStyle.current.copy(color = MaterialTheme.colorScheme.onSurface, fontSize = 17.sp),
                    cursorBrush = androidx.compose.ui.graphics.SolidColor(MaterialTheme.colorScheme.primary),
                    keyboardOptions = androidx.compose.foundation.text.KeyboardOptions(imeAction = androidx.compose.ui.text.input.ImeAction.Search),
                    keyboardActions = androidx.compose.foundation.text.KeyboardActions(onSearch = { onStep(1) }),
                    decorationBox = { field -> Box { if (query.isEmpty()) Text(stringResource(R.string.find_in_note), color = MaterialTheme.colorScheme.onSurfaceVariant, fontSize = 17.sp); field() } })
                if (query.isNotBlank()) Text(if (total == 0) stringResource(R.string.find_none) else stringResource(R.string.find_count, current, total),
                    color = if (total == 0) MaterialTheme.colorScheme.error else MaterialTheme.colorScheme.onSurfaceVariant, fontSize = 13.sp)
                FindOptionsButton()
                IconButton({ onStep(-1) }, enabled = total > 0) { Icon(Icons.Outlined.KeyboardArrowUp, stringResource(R.string.find_previous)) }
                IconButton({ onStep(1) }, enabled = total > 0) { Icon(Icons.Outlined.KeyboardArrowDown, stringResource(R.string.find_next)) }
                IconButton(onDismiss) { Icon(Icons.Outlined.Close, stringResource(R.string.close)) }
            }
        }
    }
}

/** Match case, whole word and regular expression, as on the desktop find bars. */
@Composable
internal fun FindOptionsButton() {
    var open by remember { mutableStateOf(false) }
    val on = FindOptions.matchCase || FindOptions.wholeWord || FindOptions.regex
    Box {
        IconButton({ open = true }) {
            Icon(Icons.Outlined.Tune, stringResource(R.string.find_options),
                tint = if (on) MaterialTheme.colorScheme.primary else MaterialTheme.colorScheme.onSurfaceVariant)
        }
        androidx.compose.material3.DropdownMenu(open, { open = false }, shape = RoundedCornerShape(16.dp)) {
            listOf(
                Triple(R.string.match_case, FindOptions.matchCase) { v: Boolean -> FindOptions.matchCase = v },
                Triple(R.string.whole_word, FindOptions.wholeWord) { v: Boolean -> FindOptions.wholeWord = v },
                Triple(R.string.use_regex, FindOptions.regex) { v: Boolean -> FindOptions.regex = v },
            ).forEach { (label, checked, set) ->
                androidx.compose.material3.DropdownMenuItem(
                    text = { Text(stringResource(label)) },
                    onClick = { set(!checked) },
                    trailingIcon = { androidx.compose.material3.Checkbox(checked, { set(it) }) },
                )
            }
        }
    }
}

/** Strict breaking keeps CJK closing punctuation and small kana off line starts; simple keeps it cheap. */
private val NOTE_LINE_BREAK = LineBreak(LineBreak.Strategy.Simple, LineBreak.Strictness.Strict, LineBreak.WordBreak.Default)

private val GROWING_LINES = LineHeightStyle(LineHeightStyle.Alignment.Center, LineHeightStyle.Trim.None, LineHeightStyle.Mode.Minimum)

/** The row holding the `^id` block: the last row that starts at or before the block's offset. */
/** The row holding the equation labelled `\\label{x}` (anchor `eq-x`), for `\\ref` links. */
internal fun equationItem(anchor: String, items: List<ReadItem>): Int? = items.indexOfFirst { item ->
    val blocks = when (item) {
        is ReadItem.Single -> listOf(item.block)
        is ReadItem.Table -> item.rows
        is ReadItem.Quote -> item.blocks
    }
    blocks.any { block -> block.runs.any { anchor in it.anchors } }
}.takeIf { it >= 0 }

internal fun blockAnchorItem(content: String, id: String, items: List<ReadItem>): Int? {
    val offset = MarkdownEditing.blockOffset(content, id) ?: return null
    var found: Int? = null
    items.forEachIndexed { index, item ->
        val start = when (item) {
            is ReadItem.Single -> item.block.source
            is ReadItem.Table -> item.rows.firstOrNull()?.source ?: -1
            is ReadItem.Quote -> item.blocks.firstOrNull()?.source ?: -1
        }
        if (start in 0..offset) found = index
    }
    return found
}

/** A YouTube link as a thumbnail card with a play badge; a tap opens the video. */
@Composable
private fun YouTubeCard(id: String, title: String, link: String, context: ReadContext) {
    val app = androidx.compose.ui.platform.LocalContext.current.applicationContext
    val palette = MaterialTheme.colorScheme
    BoxWithConstraints(Modifier.fillMaxWidth().padding(vertical = 6.dp)) {
        val width = constraints.maxWidth
        val previews = YouTubeThumbnails.enabled(app)
        val thumbnail by produceState<Drawn?>(null, id, width, previews) { value = if (previews) YouTubeThumbnails.load(app, id, width) else null }
        val density = LocalDensity.current
        val label = title.ifBlank { "YouTube" }
        val height = with(density) { (width * 9f / 16f).toDp() }
        Box(Modifier.fillMaxWidth().height(height).clip(RoundedCornerShape(16.dp)).background(palette.surfaceContainerHighest)
            .clickable(onClickLabel = stringResource(R.string.youtube_open), onClick = { context.openLink(link) })
            .semantics { contentDescription = label }) {
            thumbnail?.let { Image(it.bitmap.asImageBitmap(), null, Modifier.fillMaxSize(), contentScale = androidx.compose.ui.layout.ContentScale.Crop) }
            Box(Modifier.align(Alignment.Center).size(64.dp, 44.dp).clip(RoundedCornerShape(14.dp)).background(Color(0xE6FF0033)), contentAlignment = Alignment.Center) {
                androidx.compose.material3.Icon(androidx.compose.material.icons.Icons.Rounded.PlayArrow, null, tint = Color.White, modifier = Modifier.size(30.dp))
            }
            // Web previews off: a placeholder, and no request was made.
            if (!previews) Text(stringResource(R.string.web_previews_off) + " · youtu.be/$id", Modifier.align(Alignment.TopStart).padding(12.dp),
                color = palette.onSurfaceVariant, fontSize = (context.size * 0.8f).sp, maxLines = 1)
            if (title.isNotBlank() && title != "YouTube video") Text(title, Modifier.align(Alignment.BottomStart).fillMaxWidth()
                .background(Color(0x99000000)).padding(horizontal = 12.dp, vertical = 8.dp), color = Color.White, maxLines = 2,
                fontSize = (context.size * 0.85f).sp)
        }
    }
}

/**
 * Fades the edge a sideways-scrolling equation, table or code block can
 * still scroll toward, so wide content reads as swipeable, not clipped.
 */
internal fun Modifier.sidewaysFade(state: androidx.compose.foundation.ScrollState): Modifier =
    graphicsLayer { compositingStrategy = androidx.compose.ui.graphics.CompositingStrategy.Offscreen }
        .drawWithContent {
            drawContent()
            val edge = minOf(28.dp.toPx(), size.width / 4)
            val rtl = layoutDirection == androidx.compose.ui.unit.LayoutDirection.Rtl
            val back = state.value > 0
            val forward = state.value < state.maxValue
            if (if (rtl) forward else back) drawRect(Brush.horizontalGradient(listOf(Color.Transparent, Color.Black), 0f, edge),
                size = androidx.compose.ui.geometry.Size(edge, size.height), blendMode = androidx.compose.ui.graphics.BlendMode.DstIn)
            if (if (rtl) back else forward) drawRect(Brush.horizontalGradient(listOf(Color.Black, Color.Transparent), size.width - edge, size.width),
                topLeft = androidx.compose.ui.geometry.Offset(size.width - edge, 0f), size = androidx.compose.ui.geometry.Size(edge, size.height),
                blendMode = androidx.compose.ui.graphics.BlendMode.DstIn)
        }

/**
 * A picture recoloured for the theme, as on the desktop apps:
 * - auto: neutral ink and paper (greys, white, black) take the theme's ink and
 *   paper; coloured parts keep their hue, so charts stay readable.
 * - monochrome: the whole picture in the theme's ink on its paper.
 * - invert-dark: inverted in dark themes only.
 * - contrast: unchanged (the frame adds the backing).
 */
internal fun adaptPicture(source: android.graphics.Bitmap, mode: String, dark: Boolean, paper: Int, ink: Int): android.graphics.Bitmap {
    if (mode == "contrast" || mode == "original" || (mode == "invert-dark" && !dark)) return source
    val w = source.width; val h = source.height
    val pixels = IntArray(w * h)
    source.getPixels(pixels, 0, w, 0, 0, w, h)
    val pr = paper shr 16 and 255; val pg = paper shr 8 and 255; val pb = paper and 255
    val ir = ink shr 16 and 255; val ig = ink shr 8 and 255; val ib = ink and 255
    for (i in pixels.indices) {
        val c = pixels[i]; val a = c ushr 24
        if (a == 0) continue
        val r = c shr 16 and 255; val g = c shr 8 and 255; val b = c and 255
        if (mode == "invert-dark") { pixels[i] = (a shl 24) or ((255 - r) shl 16) or ((255 - g) shl 8) or (255 - b); continue }
        val max = maxOf(r, g, b); val min = minOf(r, g, b)
        val light = (0.299f * r + 0.587f * g + 0.114f * b) / 255f
        // How neutral the pixel is: 1 for greys, 0 for clearly coloured.
        val neutral = if (mode == "monochrome") 1f else (1f - (max - min) / 64f).coerceIn(0f, 1f)
        if (neutral <= 0f) continue
        val tr = ir + (pr - ir) * light; val tg = ig + (pg - ig) * light; val tb = ib + (pb - ib) * light
        val nr = (r + (tr - r) * neutral).toInt().coerceIn(0, 255)
        val ng = (g + (tg - g) * neutral).toInt().coerceIn(0, 255)
        val nb = (b + (tb - b) * neutral).toInt().coerceIn(0, 255)
        pixels[i] = (a shl 24) or (nr shl 16) or (ng shl 8) or nb
    }
    return android.graphics.Bitmap.createBitmap(pixels, w, h, android.graphics.Bitmap.Config.ARGB_8888)
}

private val RELATIONS = listOf("\\Longleftrightarrow", "\\Longrightarrow", "\\Leftrightarrow", "\\Rightarrow", "\\implies", "\\iff",
    "\\approx", "\\equiv", "\\simeq", "\\cong", "\\propto", "\\neq", "\\leq", "\\geq", "\\le", "\\ge", "\\ne", "=", "<", ">")

/**
 * A formula cut before each top-level relation after the first, as a
 * multi-line equation breaks: `a = b = c` gives `a = b` and `= c`. Braces,
 * \left…\right and environments keep their insides whole.
 */
internal fun relationParts(tex: String, after: Boolean = false): List<String> {
    if (tex.contains("\\begin") || tex.contains("&")) return listOf(tex)
    val cuts = ArrayList<Int>()
    var depth = 0
    var relations = 0
    var i = 0
    while (i < tex.length) {
        val c = tex[i]
        when {
            c == '\\' && tex.startsWith("\\left", i) && !tex.startsWith("\\leftarrow", i) -> { depth++; i += 5; continue }
            c == '\\' && tex.startsWith("\\right", i) && !tex.startsWith("\\rightarrow", i) -> { depth--; i += 6; continue }
            c == '\\' && i + 1 < tex.length && tex[i + 1] in "{}" -> { i += 2; continue }
            c == '{' -> depth++
            c == '}' -> depth--
            depth == 0 -> {
                val relation = RELATIONS.firstOrNull { name ->
                    tex.startsWith(name, i) && (name.length == 1 || i + name.length >= tex.length || !tex[i + name.length].isLetter())
                }
                if (relation != null) {
                    // Inline breaks after each relation, as KaTeX and GTK do;
                    // display lines start with the relation, as equations are set.
                    if (after) { if (i + relation.length < tex.length) cuts += i + relation.length }
                    else if (relations > 0) cuts += i
                    relations++
                    i += relation.length
                    continue
                }
            }
        }
        i++
    }
    if (cuts.isEmpty()) return listOf(tex)
    val parts = ArrayList<String>()
    var from = 0
    cuts.forEach { parts += tex.substring(from, it).trim(); from = it }
    parts += tex.substring(from).trim()
    return parts.filter { it.isNotEmpty() }
}

/**
 * Inline formulas with several relations become pieces the line may wrap
 * between; the first piece copies as the whole formula's source.
 */
private fun breakableFormulas(runs: List<NativeReadRun>): List<NativeReadRun> {
    if (runs.none { it.kind == "math" && it.text.length > 24 }) return runs
    val out = ArrayList<NativeReadRun>()
    runs.forEach { run ->
        val parts = if (run.kind == "math" && run.text.length > 24) relationParts(run.text, after = true) else listOf(run.text)
        if (parts.size < 2) out += run
        else parts.forEachIndexed { index, part ->
            if (index > 0) out += NativeReadRun(" ", "text", run.marks, null)
            out += run.copy(text = part, link = if (index == 0) "$" + run.text + "$" else "\u200B")
        }
    }
    return out
}
