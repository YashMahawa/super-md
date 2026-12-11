package dev.supermd.studio

import dev.agichaos.reze.R

import android.content.Context
import android.graphics.Canvas
import android.graphics.Paint
import android.graphics.RectF
import android.graphics.Typeface
import android.text.Editable
import android.text.Layout
import android.text.Spanned
import android.text.TextPaint
import android.text.style.LeadingMarginSpan
import android.text.style.LineBackgroundSpan
import android.text.style.LineHeightSpan
import android.text.style.MetricAffectingSpan
import android.text.style.ReplacementSpan
import androidx.core.view.doOnLayout
import androidx.lifecycle.findViewTreeLifecycleOwner
import androidx.lifecycle.lifecycleScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import org.json.JSONArray
import org.json.JSONObject

/** Colours and sizes Live draws with. */
internal data class LiveLook(val ink: Int, val faint: Int, val accent: Int, val surface: Int, val tint: Int, val dark: Boolean,
    val paper: Int = 0xffffffff.toInt(), val imageMode: String = "auto", val svgMode: String = "auto") {
    /** A picture as Settings › Images & diagrams asks, as Read shows it. */
    fun adapt(bitmap: android.graphics.Bitmap, svg: Boolean): android.graphics.Bitmap =
        runCatching { adaptPicture(bitmap, if (svg) svgMode else imageMode, dark, paper, ink) }.getOrDefault(bitmap)
}

/** Every span Live adds, so a relayout can find and diff its own. */
private interface LiveMark { val key: String }

/**
 * Live mode, as GTK's: Android's EditText edits the Markdown itself (IME,
 * selection, undo), the shared Rust layout styles it, hides syntax away
 * from the caret and draws maths, pictures and diagrams over their source.
 * Spans are diffed by position on every relayout, so typing only touches
 * what changed.
 */
internal class NativeLiveEditor(
    context: Context,
    private val onEdit: (String) -> Unit,
    private val openAsset: (String) -> ReaderAssetSource?,
    private val assetScope: String = "",
    /**
     * Source mode, as GTK's: the same styling (headings, bold, italic, code,
     * links, maths) with every Markdown mark left visible in a faint colour,
     * and no pictures, rules or indents drawn over the text.
     */
    private val sourceMode: Boolean = false,
) : NativeSourceEditor(context, onEdit) {
    var look = LiveLook(0xff202020.toInt(), 0x80202020.toInt(), 0xff3366cc.toInt(), 0x10202020, 0x203366cc, false)
        set(value) { if (field != value) { field = value; schedule(0) } }
    private var layoutJob: Job? = null
    private var picturesJob: Job? = null
    private var parsed: Parsed? = null
    /** The text range currently styled: the screen and a margin either side. */
    private var window = 0 until 0

    private class Item(val start: Int, val end: Int, val kind: String, val a: Int, val b: Int)
    private class Element(val start: Int, val end: Int, val kind: String, val data: JSONArray) {
        val steps = data.optJSONObject(3)?.takeIf { kind == "steps" }?.let(::decodeStepDeck)
    }
    private class Parsed(val styles: List<Item>, val markers: List<Item>, val elements: List<Element>)

    // EditText reports a selection from its own constructor, before ours runs.
    private var ready = false

    init {
        if (!sourceMode) typeface = base
        // View.layout() calls layout listeners before it sets isLaidOut, so
        // schedule() (which waits for the first layout) runs on the next frame.
        doOnLayout { post { schedule(0) } }
        ready = true
    }

    /** Text just came from the model: style it in one pass, laid out once. */
    private var fresh = true

    /** A note from the model is laid out once, already styled; until then the old text stays. */
    private var pending: String? = null
    /** Model text the next fresh pass installs, styled, in place of the old. */
    private var incoming: String? = null

    override fun bindText(content: String) {
        // Source shows the text at once and colours it a moment later; Live
        // waits so a long note never flashes its raw Markdown.
        if (sourceMode || content.length < 4_000) super.bindText(content) else pending = content
        fresh = !sourceMode
        schedule(0)
    }

    override fun onTextEdited() = schedule(90)

    // The rest of a long note has arrived: style what is now on screen.
    override fun onLoaded() { if (ready && parsed != null) restyle(force = true) }

    /** Lays the note out off the main thread, then styles what is near the screen. */
    private fun schedule(wait: Long) {
        // Before the first layout there is no screen window to style; the
        // doOnLayout hook in init schedules the one pass that counts.
        if (!isLaidOut) return
        val owner = findViewTreeLifecycleOwner() ?: return
        layoutJob?.cancel()
        layoutJob = owner.lifecycleScope.launch {
            delay(wait)
            val source = pending ?: fullText()
            // Read and Source prepare this ahead (see [prefetch]), so switching
            // to Live on a long note does not wait for the whole-note pass.
            val layout = (LiveLayouts.get(source) as? Parsed)
                ?: withContext(Dispatchers.Default) { runCatching { parse(JSONObject(NativeRender.live(source))) }.getOrNull() }
                    ?.also { LiveLayouts.put(source, it) }
                ?: return@launch
            if ((pending ?: fullText()) != source) return@launch
            incoming = pending?.takeIf { it != fullText() }
            pending = null
            parsed = layout
            restyle(force = true)
            if (!sourceMode) loadPictures()
        }
    }

    private fun parse(layout: JSONObject): Parsed = parseStatic(layout)

    override fun onDetachedFromWindow() {
        layoutJob?.cancel()
        picturesJob?.cancel()
        super.onDetachedFromWindow()
    }

    override fun onSelectionChanged(selStart: Int, selEnd: Int) {
        super.onSelectionChanged(selStart, selEnd)
        if (ready) restyle()
    }

    override fun onScrollChanged(horizontal: Int, vertical: Int, oldHorizontal: Int, oldVertical: Int) {
        super.onScrollChanged(horizontal, vertical, oldHorizontal, oldVertical)
        val visible = visibleRange() ?: return
        // Restyle before the screen reaches the edge of the styled range.
        if (visible.first - window.first < MARGIN / 3 && window.first > 0 ||
            window.last - visible.last < MARGIN / 3 && window.last < (text?.length ?: 0) - 1) {
            restyle(force = true)
            if (sourceMode) return
            val owner = findViewTreeLifecycleOwner() ?: return
            picturesJob?.cancel()
            picturesJob = owner.lifecycleScope.launch { loadPictures() }
        }
    }

    private var caretLine = -1 to -1

    /**
     * One diffed pass for everything Live draws in the window: styles, hidden
     * syntax and pictures. The caret's line shows its Markdown, so moving the
     * caret or scrolling changes only the few spans that differ.
     */
    private fun restyle(force: Boolean = false) {
        val layout = parsed ?: return
        val editable: CharSequence = incoming ?: text ?: return
        val caret = selectionStart.coerceIn(0, editable.length)
        val line = editable.lastIndexOf('\n', caret - 1) + 1 to editable.indexOf('\n', caret).let { if (it < 0) editable.length else it }
        if (!force && line == caretLine) return
        caretLine = line
        val visible = visibleRange() ?: (0 until minOf(editable.length, MARGIN))
        window = maxOf(0, visible.first - MARGIN) until minOf(editable.length, visible.last + MARGIN)
        // Later passes only diff the window, so caret moves and edits touch a
        // few hundred spans at most.
        // A fresh note is styled only around the screen too: styling a long
        // note whole took a third of a second on the main thread; the rest is
        // styled as scrolling nears it.
        val region = if (fresh) 0..editable.length.coerceAtMost(window.last) else window
        val near = { start: Int, end: Int -> end > window.first && start < window.last && end <= editable.length }
        val valid = { start: Int, end: Int -> end > region.first && start < region.last && end <= editable.length }
        val onCaretLine = { start: Int, end: Int -> sourceMode || (end >= line.first && start <= line.second) }
        val wanted = HashMap<String, Triple<Any, Int, Int>>()
        fun want(span: LiveMark, start: Int, end: Int) { wanted[span.key + "@$start:$end"] = Triple(span, start, end) }
        val density = resources.displayMetrics.density
        // Replacement spans (pictures, rules) win over markers inside them.
        val drawnRanges = ArrayList<IntRange>()
        layout.styles.forEach { item ->
            if (!valid(item.start, item.end)) return@forEach
            if (sourceMode) {
                if (item.kind in SOURCE_STYLES) want(Style(item.kind, item.a, look, source = true), item.start, item.end)
                return@forEach
            }
            when (item.kind) {
                "list" -> want(Indent(item.a, (item.a * 22 * density).toInt(), look, bullet = item.b == 0), item.start, item.end)
                "quote" -> want(Indent(0, (18 * density).toInt(), look, bar = true), item.start, item.end)
                "calloutEdge" -> Unit
                "blank" -> want(Blank(), item.start, item.end)
                "rule" -> if (!onCaretLine(item.start, item.end)) { want(Rule(look), item.start, item.end); drawnRanges += item.start until item.end }
                "callout" -> want(Tint(look.tint), item.start, item.end)
                "properties" -> {
                    if (onCaretLine(item.start, item.end)) want(Style("code", 1, look), item.start, item.end)
                    else {
                        val headerEnd = editable.indexOf('\n', item.start).coerceIn(item.start, item.end)
                        val footerStart = editable.lastIndexOf('\n', item.end - 1) + 1
                        if (headerEnd > item.start && footerStart > headerEnd) {
                            want(PropertiesTitle(context.getString(R.string.note_properties), look), item.start, headerEnd)
                            want(Style("properties", 0, look), headerEnd, footerStart)
                            want(Hidden(fold = true), footerStart, item.end)
                            want(Tint(look.surface), item.start, item.end)
                            drawnRanges += item.start until item.end
                        }
                    }
                }
                else -> want(Style(item.kind, item.a, look), item.start, item.end)
            }
        }
        layout.elements.forEach { element ->
            // Tables stay editable source, set in monospace so columns line up.
            if (element.kind == "table" && valid(element.start, element.end)) want(Style("code", 1, look), element.start, element.end)
            if (!near(element.start, element.end) || onCaretLine(element.start, element.end)) return@forEach
            val firstBreak = editable.indexOf('\n', element.start).let { if (it < 0 || it > element.end) element.end else it }
            val stepDeck = element.steps
            if (stepDeck != null) {
                val title = stepDeck.title.ifBlank { context.getString(R.string.steps_title) }
                want(StepPreview(title, context.getString(R.string.step_counter, 1, stepDeck.steps.size), column, look), element.start, firstBreak)
            } else {
                if (element.kind == "steps") return@forEach
                val drawn = Pictures.cached(pictureKey(element)) ?: return@forEach
                want(Picture(drawn, display(element), column), element.start, firstBreak)
            }
            drawnRanges += element.start until element.end
            // Later lines of a multi-line element fold away under the picture.
            var cursor = firstBreak + 1
            while (cursor < element.end) {
                val next = editable.indexOf('\n', cursor).let { if (it < 0 || it > element.end) element.end else it }
                if (next > cursor) want(Hidden(fold = true), cursor, next)
                cursor = next + 1
            }
        }
        // Overlapping replacement spans would split a picture into pieces.
        layout.markers.forEach { item ->
            if (sourceMode) { if (valid(item.start, item.end)) want(Faint(look.faint), item.start, item.end) }
            else if (valid(item.start, item.end) && !onCaretLine(item.start, item.end) && drawnRanges.none { item.start in it })
                want(Hidden(), item.start, item.end)
        }
        // Each span change re-lays its paragraph out, so a fresh note is styled
        // on a copy and laid out once; later passes change only what differs.
        // Plain text only: copying the Editable would bring the editor's own
        // layout watchers along and re-lay it out for every span again.
        val target = if (fresh) android.text.SpannableStringBuilder(editable.toString()) else text ?: return
        // Never restyle the word the keyboard is still composing: changing
        // spans across it makes some IMEs restart or commit the composition.
        val composeStart = if (fresh) -1 else android.view.inputmethod.BaseInputConnection.getComposingSpanStart(target)
        val composeEnd = if (composeStart < 0) -1 else android.view.inputmethod.BaseInputConnection.getComposingSpanEnd(target)
        val composing = { start: Int, end: Int -> composeStart >= 0 && end >= composeStart && start <= composeEnd }
        target.getSpans(region.first, region.last, LiveMark::class.java).forEach { span ->
            val start = target.getSpanStart(span); val end = target.getSpanEnd(span)
            if (composing(start, end)) { wanted.remove(span.key + "@$start:$end"); return@forEach }
            if (wanted.remove(span.key + "@$start:$end") == null) target.removeSpan(span)
        }
        wanted.values.removeAll { (_, start, end) -> composing(start, end) }
        // In start order: SpannableStringBuilder sorts on insert, so unsorted
        // spans cost quadratic time (1.4 s for 8000 of them).
        wanted.values.sortedBy { it.second }.forEach { (span, start, end) -> target.setSpan(span, start, end, Spanned.SPAN_EXCLUSIVE_EXCLUSIVE) }
        if (fresh) { fresh = false; incoming = null; setQuietly(target) }
    }

    /** A tapped picture or diagram (not on the caret's line), for the immersive viewer. */
    var onOpenSteps: ((StepDeck) -> Unit)? = null
    var onOpenPicture: ((ViewerRequest) -> Unit)? = null

    // Live mode reads first: a single tap only opens pictures and decks, and
    // a double tap starts editing where it lands, so scrolling and reading
    // never move the caret or raise the keyboard by accident. Once editing,
    // taps place the caret as usual; Back ends editing.
    private var downX = 0f
    private var downY = 0f
    private var downTime = 0L
    private var moved = false
    private var lastTap = 0L
    private var lastTapX = 0f
    private var lastTapY = 0f

    override fun onTouchEvent(event: android.view.MotionEvent): Boolean {
        if (isFocused) return super.onTouchEvent(event)
        val slop = android.view.ViewConfiguration.get(context).scaledTouchSlop
        when (event.actionMasked) {
            android.view.MotionEvent.ACTION_DOWN -> { downX = event.x; downY = event.y; downTime = event.downTime; moved = false }
            android.view.MotionEvent.ACTION_MOVE -> if (kotlin.math.hypot(event.x - downX, event.y - downY) > slop) moved = true
            android.view.MotionEvent.ACTION_POINTER_DOWN -> moved = true
            android.view.MotionEvent.ACTION_UP -> {
                val tap = !moved && event.eventTime - downTime < android.view.ViewConfiguration.getLongPressTimeout()
                if (tap) {
                    val cancel = android.view.MotionEvent.obtain(event).apply { action = android.view.MotionEvent.ACTION_CANCEL }
                    super.onTouchEvent(cancel)
                    cancel.recycle()
                    if (tappedAt(event.x, event.y)) return true
                    // Live edits on a double tap (reading stays a tap away);
                    // Source is plain Markdown, so one tap places the caret.
                    val second = sourceMode || event.eventTime - lastTap < android.view.ViewConfiguration.getDoubleTapTimeout() &&
                        kotlin.math.hypot(event.x - lastTapX, event.y - lastTapY) < slop * 4
                    if (second) {
                        lastTap = 0L
                        startEditing(event.x, event.y)
                    } else {
                        lastTap = event.eventTime; lastTapX = event.x; lastTapY = event.y
                    }
                    return true
                }
            }
        }
        return super.onTouchEvent(event)
    }

    private fun startEditing(x: Float, y: Float) {
        val offset = getOffsetForPosition(x, y).coerceIn(0, text?.length ?: 0)
        requestFocus()
        setSelection(offset)
        (context.getSystemService(android.content.Context.INPUT_METHOD_SERVICE) as android.view.inputmethod.InputMethodManager)
            .showSoftInput(this, 0)
    }

    override fun onKeyPreIme(keyCode: Int, event: android.view.KeyEvent): Boolean {
        if (keyCode == android.view.KeyEvent.KEYCODE_BACK && event.action == android.view.KeyEvent.ACTION_UP && isFocused) {
            // Back hides the keyboard and ends editing, so the next single tap reads again.
            post { clearFocus() }
        }
        return super.onKeyPreIme(keyCode, event)
    }

    override val maxLeading: Float get() = Float.MAX_VALUE
    override val hangingIndents: Boolean get() = sourceMode

    override fun tappedAt(x: Float, y: Float): Boolean {
        val content = text ?: return false
        val offset = offsetAt(x, y).takeIf { it >= 0 } ?: return false
        if (content.getSpans(offset, offset, StepPreview::class.java).isNotEmpty()) {
            val deck = parsed?.elements?.firstOrNull { offset in it.start..it.end && it.steps != null }?.steps
            if (deck != null && onOpenSteps != null) {
                onOpenSteps?.invoke(deck)
                return true
            }
        }
        val open = onOpenPicture ?: return false
        if (content.getSpans(offset, offset, Picture::class.java).isEmpty()) return false
        val element = parsed?.elements?.firstOrNull { offset >= it.start && offset <= it.end && (it.kind == "image" || it.kind == "diagram") } ?: return false
        val source = element.data.getString(3)
        val dark = look.dark
        val look = look
        open(if (element.kind == "diagram") ViewerRequest(context.getString(R.string.viewer_diagram)) { maxSide ->
            val mermaid = element.data.getBoolean(4)
            Pictures.viewerVector(source, mermaid, dark, maxSide)?.let { ViewerContent.Still(withContext(Dispatchers.Default) { look.adapt(it.bitmap, true) }) }
        } else ViewerRequest(source.substringAfterLast('/')) { maxSide ->
            openAsset(source)?.let { asset ->
                when (val content = decodeViewerContent(asset.open, asset.mime, maxSide)) {
                    is ViewerContent.Still -> ViewerContent.Still(withContext(Dispatchers.Default) { look.adapt(content.bitmap, asset.mime.contains("svg")) })
                    else -> content
                }
            }
        })
        return true
    }

    private val pxPerPt get() = Pictures.mathScale(textSize)
    private val column get() = (width - paddingLeft - paddingRight).coerceAtLeast(1)
    private fun display(element: Element) = element.kind != "formula" || element.data.optBoolean(4)

    private fun pictureKey(element: Element): String = when (element.kind) {
        "formula" -> Pictures.mathKey(element.data.getString(3), element.data.getBoolean(4), pxPerPt, look.ink)
        "diagram" -> "live|d|${look.dark}|${look.svgMode}|${look.paper}|$column|${element.data.getString(3).hashCode()}"
        "table" -> "live|t|${look.hashCode()}|$column|$textSize|${tableSource(element).hashCode()}"
        else -> "live|i|$assetScope|${look.imageMode}|${look.svgMode}|${look.dark}|${look.paper}|$column|${element.data.getString(3)}"
    }

    private fun tableSource(element: Element) = text?.let { it.subSequence(element.start.coerceAtMost(it.length), element.end.coerceAtMost(it.length)).toString() }.orEmpty()

    /** Draws the window's pictures that are not cached yet, formulas in batches. */
    private suspend fun loadPictures() {
        val layout = parsed ?: return
        val visible = visibleRange() ?: window
        val pending = layout.elements.filter {
            it.kind != "steps" && it.end > window.first && it.start < window.last && Pictures.cached(pictureKey(it)) == null
        }
        if (pending.isEmpty()) return
        // Each restyle re-lays out every paragraph whose spans change, so
        // pictures are drawn first and restyled in few passes: once for what is
        // on screen, once for the rest of the window.
        val (onScreen, offScreen) = pending.partition { it.end > visible.first && it.start < visible.last }
        for (group in listOf(onScreen, offScreen)) {
            val formulas = group.filter { it.kind == "formula" }
            if (formulas.isNotEmpty()) Pictures.formulas(formulas.map { it.data.getString(3) to it.data.getBoolean(4) }, pxPerPt, look.ink)
            group.filter { it.kind != "formula" && it.kind != "steps" }.forEach { element -> drawElement(element) }
            if (group.isNotEmpty()) restyle(force = true)
        }
    }

    /** Draws one picture, table or diagram off the main thread and caches it. */
    private suspend fun drawElement(element: Element) {
        val column = column; val textSize = textSize; val look = look; val density = resources.displayMetrics.density; val pxPerPt = pxPerPt
        // The editor's text is read here, on the main thread; only drawing moves off it.
        val table = if (element.kind == "table") tableSource(element) else null
        val drawn = withContext(Dispatchers.Default) { runCatching {
                if (table != null) {
                    val source = table
                    val tex = tableFormulas(source)
                    val maths = tex.zip(Pictures.formulas(tex.map { it to false }, pxPerPt, look.ink)).mapNotNull { (t, d) -> d?.let { t to it } }.toMap()
                    drawTable(source, column, textSize, look, density, maths)
                }
                else if (element.kind == "diagram") Pictures.vector(element.data.getString(3), element.data.getBoolean(4), look.dark, column)
                    ?.let { Drawn(look.adapt(it.bitmap, true), it.baseline) }
                else openAsset(element.data.getString(3))?.let { asset ->
                    Pictures.image(asset.fingerprint, column, asset.mime.contains("svg"), asset.open)
                        ?.let { Drawn(look.adapt(it.bitmap, asset.mime.contains("svg")), it.baseline) }
                }
            }.getOrNull() } ?: return
        Pictures.store(pictureKey(element), drawn)
    }

    private class PropertiesTitle(val label: String, val look: LiveLook) : ReplacementSpan(), LiveMark {
        override val key = "properties:$label:$look"

        override fun getSize(paint: Paint, text: CharSequence, start: Int, end: Int, fm: Paint.FontMetricsInt?): Int =
            TextPaint(paint).apply { typeface = Typeface.DEFAULT_BOLD }.measureText(label).toInt() + 1

        override fun draw(canvas: Canvas, text: CharSequence, start: Int, end: Int, x: Float,
            top: Int, y: Int, bottom: Int, paint: Paint) {
            canvas.drawText(label, x, y.toFloat(), TextPaint(paint).apply {
                typeface = Typeface.DEFAULT_BOLD
                color = look.ink
            })
        }
    }

    private class StepPreview(val title: String, val counter: String, val width: Int, val look: LiveLook) :
        ReplacementSpan(), LiveMark {
        override val key = "step:$title:$counter:$width:$look"

        override fun getSize(paint: Paint, text: CharSequence, start: Int, end: Int, fm: Paint.FontMetricsInt?): Int {
            val height = (paint.textSize * 2.8f).toInt()
            fm?.apply { ascent = -height; top = ascent; descent = 0; bottom = 0 }
            return width
        }

        override fun draw(canvas: Canvas, text: CharSequence, start: Int, end: Int, x: Float,
            top: Int, y: Int, bottom: Int, paint: Paint) {
            val drawing = TextPaint(paint)
            val inset = drawing.textSize * 0.65f
            drawing.color = look.surface
            canvas.drawRoundRect(x, top.toFloat(), x + width, bottom.toFloat(), inset, inset, drawing)
            drawing.color = look.ink
            val fitted = android.text.TextUtils.ellipsize(title, drawing, (width - 2 * inset).coerceAtLeast(0f),
                android.text.TextUtils.TruncateAt.END)
            canvas.drawText(fitted.toString(), x + inset, top + drawing.textSize * 1.15f, drawing)
            drawing.color = look.accent
            drawing.textSize *= 0.82f
            canvas.drawText(counter, x + inset, top + paint.textSize * 2.15f, drawing)
        }
    }

    /** One class for character styles keeps the span count low. */
    /** Markdown marks in Source: shown, in the theme's faint ink. */
    private class Faint(val color: Int) : android.text.style.CharacterStyle(), LiveMark {
        override val key = "f$color"
        override fun updateDrawState(paint: TextPaint) { paint.color = color }
    }

    private class Style(val kind: String, val level: Int, val look: LiveLook, val source: Boolean = false) : MetricAffectingSpan(), LiveMark {
        override val key = "s$kind$level$source${look.hashCode()}"
        override fun updateMeasureState(paint: TextPaint) = style(paint)
        override fun updateDrawState(paint: TextPaint) {
            style(paint)
            when (kind) {
                "heading" -> if (source) paint.color = look.accent
                "link" -> { paint.color = look.accent; paint.isUnderlineText = true }
                "math", "calloutTitle" -> paint.color = look.accent
                "code" -> if (level == 0) paint.bgColor = look.surface
                "properties" -> paint.color = look.faint
            }
        }
        private fun style(paint: TextPaint) {
            when (kind) {
                "heading" -> {
                    // Source keeps one size, so the text stays aligned to type in.
                    if (!source) paint.textSize *= floatArrayOf(2f, 1.5f, 1.17f, 1f, 0.83f, 0.67f)[(level - 1).coerceIn(0, 5)]
                    paint.typeface = if (source) Typeface.create(paint.typeface ?: Typeface.MONOSPACE, Typeface.BOLD) else BOLD
                }
                "bold", "calloutTitle" -> paint.typeface = if (source) Typeface.create(paint.typeface ?: Typeface.MONOSPACE, if (paint.typeface?.isItalic == true) Typeface.BOLD_ITALIC else Typeface.BOLD)
                    else if (paint.typeface?.isItalic == true) BOLD_ITALIC else BOLD
                "italic" -> paint.typeface = if (source) Typeface.create(paint.typeface ?: Typeface.MONOSPACE, if (paint.typeface?.isBold == true) Typeface.BOLD_ITALIC else Typeface.ITALIC)
                    else if (paint.typeface?.isBold == true) BOLD_ITALIC else ITALIC
                "strike" -> paint.isStrikeThruText = true
                "properties" -> paint.textSize *= 0.88f
                "code", "math" -> paint.typeface = Typeface.MONOSPACE
            }
        }
    }

    /** List nesting and quote bars; bullets come from the Markdown marker itself. */
    private class Indent(val depth: Int, val margin: Int, val look: LiveLook, val bar: Boolean = false, val bullet: Boolean = false) : LeadingMarginSpan, LiveMark {
        override val key = "i$depth$margin$bar$bullet${look.hashCode()}"
        override fun getLeadingMargin(first: Boolean) = margin
        override fun drawLeadingMargin(c: Canvas, p: Paint, x: Int, dir: Int, top: Int, baseline: Int, bottom: Int,
                                       text: CharSequence, start: Int, end: Int, first: Boolean, layout: Layout?) {
            val color = p.color
            // [x] is the paragraph's leading edge: the right edge when [dir] is -1 (RTL).
            if (bar) {
                p.color = look.accent
                val edge = x + dir * margin * 0.22f
                c.drawRect(minOf(x.toFloat(), edge), top.toFloat(), maxOf(x.toFloat(), edge), bottom.toFloat(), p)
            } else if (bullet && first && text is Spanned && text.getSpans(start, minOf(end, start + depth * 4 + 2), Hidden::class.java).isNotEmpty()) {
                // The "- " marker is hidden here, so draw the bullet in its place.
                p.color = look.ink
                c.drawCircle(x + dir * (margin - p.textSize * 0.55f), (top + baseline) / 2f + p.textSize * 0.12f, p.textSize * 0.16f, p)
            }
            p.color = color
        }
    }

    /** Callout boxes: a tinted band behind their lines. */
    private class Tint(val color: Int) : LineBackgroundSpan, LiveMark {
        override val key = "t$color"
        override fun drawBackground(c: Canvas, p: Paint, left: Int, right: Int, top: Int, baseline: Int, bottom: Int,
                                    text: CharSequence, start: Int, end: Int, line: Int) {
            val previous = p.color
            p.color = color
            c.drawRect(left.toFloat(), top.toFloat(), right.toFloat(), bottom.toFloat(), p)
            p.color = previous
        }
    }

    /** Empty lines between blocks are half height, as the reader's margins. */
    private class Blank : LineHeightSpan, LiveMark {
        override val key = "b"
        override fun chooseHeight(text: CharSequence, start: Int, end: Int, spanstartv: Int, lineHeight: Int, fm: Paint.FontMetricsInt) {
            fm.descent = fm.ascent + (fm.descent - fm.ascent) / 2
            fm.bottom = fm.descent
        }
    }

    /** A thematic break drawn as a hairline when the caret is elsewhere. */
    private class Rule(val look: LiveLook) : ReplacementSpan(), LiveMark {
        override val key = "r${look.hashCode()}"
        override fun getSize(paint: Paint, text: CharSequence, start: Int, end: Int, fm: Paint.FontMetricsInt?) = 0
        override fun draw(c: Canvas, text: CharSequence, start: Int, end: Int, x: Float, top: Int, y: Int, bottom: Int, paint: Paint) {
            val previous = paint.color
            paint.color = look.faint
            c.drawRect(x, (top + bottom) / 2f, c.width.toFloat(), (top + bottom) / 2f + 2f, paint)
            paint.color = previous
        }
    }

    /** Markdown syntax away from the caret; [fold] also collapses the line. */
    private class Hidden(val fold: Boolean = false) : ReplacementSpan(), LineHeightSpan, LiveMark {
        override val key = if (fold) "hf" else "h"
        override fun getSize(paint: Paint, text: CharSequence, start: Int, end: Int, fm: Paint.FontMetricsInt?) = 0
        override fun draw(c: Canvas, text: CharSequence, start: Int, end: Int, x: Float, top: Int, y: Int, bottom: Int, paint: Paint) = Unit
        override fun chooseHeight(text: CharSequence, start: Int, end: Int, spanstartv: Int, lineHeight: Int, fm: Paint.FontMetricsInt) {
            if (fold) { fm.ascent = 0; fm.descent = 0; fm.top = 0; fm.bottom = 0 }
        }
    }

    /** A formula, picture or diagram over its source: inline maths sits on the
     *  baseline; display pictures are centred and fitted to the column. */
    private class Picture(val drawn: Drawn, val display: Boolean, val column: Int) : ReplacementSpan(), LiveMark {
        override val key = "p${System.identityHashCode(drawn)}$display$column"
        private val scale = if (display) minOf(1f, column.toFloat() / drawn.bitmap.width) else 1f
        private val height = (drawn.bitmap.height * scale).toInt()
        // Style spans inside the source split Android's text run; only the
        // piece where the picture starts measures and draws it.
        private fun first(text: CharSequence, start: Int) = text !is Spanned || text.getSpanStart(this) == start
        override fun getSize(paint: Paint, text: CharSequence, start: Int, end: Int, fm: Paint.FontMetricsInt?): Int {
            if (!first(text, start)) return 0
            if (fm != null) {
                val above = if (display) height else drawn.baseline.toInt()
                fm.ascent = minOf(fm.ascent, -above)
                fm.top = fm.ascent
                fm.descent = maxOf(fm.descent, height - above)
                fm.bottom = fm.descent
            }
            return if (display) column else drawn.bitmap.width
        }
        override fun draw(c: Canvas, text: CharSequence, start: Int, end: Int, x: Float, top: Int, y: Int, bottom: Int, paint: Paint) {
            if (drawn.bitmap.isRecycled || !first(text, start)) return
            if (!display) return c.drawBitmap(drawn.bitmap, x, y - drawn.baseline, null)
            val width = drawn.bitmap.width * scale
            val left = x + (column - width) / 2
            c.drawBitmap(drawn.bitmap, null, RectF(left, (y - height).toFloat(), left + width, y.toFloat()), paint)
        }
    }

    /** Live writes in the reading font; Source stays monospaced. */
    fun useReadingFont(face: Typeface) {
        if (sourceMode || typeface === face) return
        setBase(face)
        typeface = face
        restyle(force = true)
    }

    companion object {
        /** Works out Live's layout for [source] off the main thread, ready for the switch. */
        suspend fun prefetch(source: String) {
            if (source.length < 4_000 || LiveLayouts.get(source) != null) return
            withContext(Dispatchers.Default) {
                runCatching { parseStatic(JSONObject(NativeRender.live(source))) }.getOrNull()?.let { LiveLayouts.put(source, it) }
            }
        }
        private fun parseStatic(layout: JSONObject): Parsed {
            val styles = ArrayList<Item>()
            val markers = ArrayList<Item>()
            fun items(name: String, into: (Item) -> Unit) {
                val list = layout.getJSONArray(name)
                for (index in 0 until list.length()) {
                    val item = list.getJSONArray(index)
                    if (item.getInt(0) < item.getInt(1)) into(Item(item.getInt(0), item.getInt(1), item.getString(2), item.optInt(3), item.optInt(4)))
                }
            }
            items("spans") { if (it.kind == "marker") markers += it else styles += it }
            items("decorations") { if (it.kind == "rule" || it.kind == "callout") styles += it }
            val list = layout.getJSONArray("elements")
            val elements = List(list.length()) { val item = list.getJSONArray(it); Element(item.getInt(0), item.getInt(1), item.getString(2), item) }
            return Parsed(styles, markers, elements)
        }
        /** Characters with pictures beyond each edge of the screen. */
        const val MARGIN = 6_000
        /** What Source colours; the rest (indents, rules, pictures) belongs to Live. */
        val SOURCE_STYLES = setOf("heading", "bold", "italic", "strike", "code", "math", "link", "calloutTitle")
        // Measuring calls style spans constantly; create each face once.
        var BOLD: Typeface = Typeface.create(Typeface.DEFAULT, Typeface.BOLD); private set
        var ITALIC: Typeface = Typeface.create(Typeface.DEFAULT, Typeface.ITALIC); private set
        var BOLD_ITALIC: Typeface = Typeface.create(Typeface.DEFAULT, Typeface.BOLD_ITALIC); private set
        private var base: Typeface = Typeface.DEFAULT
        private fun setBase(face: Typeface) {
            if (face === base) return
            base = face
            BOLD = Typeface.create(face, Typeface.BOLD); ITALIC = Typeface.create(face, Typeface.ITALIC)
            BOLD_ITALIC = Typeface.create(face, Typeface.BOLD_ITALIC)
        }
        private val faces = HashMap<String, Typeface>()
        /** The Android face for the reading font setting (Manrope by default), as Read uses. */
        fun readingTypeface(context: android.content.Context, font: String, imported: (String) -> java.io.File?): Typeface = faces.getOrPut(font) {
            when (font) {
                "Manrope", "sans", "" -> androidx.core.content.res.ResourcesCompat.getFont(context, dev.agichaos.reze.R.font.manrope)
                "mono" -> androidx.core.content.res.ResourcesCompat.getFont(context, dev.agichaos.reze.R.font.jetbrains_mono)
                "serif" -> Typeface.SERIF
                "roboto", "noto" -> Typeface.SANS_SERIF
                "system" -> Typeface.DEFAULT
                else -> imported(font)?.let { runCatching { Typeface.createFromFile(it) }.getOrNull() }
            } ?: Typeface.DEFAULT
        }
    }
}

/** The last note's Live layout, keyed by its exact text (one entry). */
internal object LiveLayouts {
    @Volatile private var entry: Pair<String, Any>? = null
    fun get(source: String): Any? = entry?.takeIf { it.first == source }?.second
    fun put(source: String, layout: Any) { entry = source to layout }
}
