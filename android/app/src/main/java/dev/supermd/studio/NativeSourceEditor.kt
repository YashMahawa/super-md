package dev.supermd.studio

import androidx.compose.foundation.layout.size
import androidx.compose.material.icons.rounded.Check
import dev.agichaos.reze.R

import android.content.Context
import android.graphics.Typeface
import android.text.InputType
import android.text.TextUtils
import android.view.Gravity
import android.widget.EditText
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.ui.unit.dp
import androidx.compose.ui.res.stringResource
import androidx.core.widget.doAfterTextChanged

/** Characters that open an auto-paired pair or Markdown run (see smd_document::editing::type_pair). */
private const val PAIR_OPENERS = "([{\"`$*_~="

/** Android owns IME composition, selection, scrolling and the undo history. */
internal open class NativeSourceEditor(
    context: Context,
    onEdit: (String) -> Unit,
) : EditText(context) {
    private var updating = false

    init {
        background = null
        gravity = Gravity.TOP or Gravity.START
        setHorizontallyScrolling(false)
        // High-quality breaking and hyphenation made a 200 KB note take over a
        // second to lay out; simple breaking reads the same for prose.
        // Same value (0) as LineBreaker.BREAK_STRATEGY_SIMPLE, which needs API 29.
        //noinspection WrongConstant
        breakStrategy = android.text.Layout.BREAK_STRATEGY_SIMPLE
        hyphenationFrequency = android.text.Layout.HYPHENATION_FREQUENCY_NONE
        typeface = Typeface.MONOSPACE
        isVerticalScrollBarEnabled = false
        // Each paragraph takes the direction of its first strong character, so
        // Arabic or Hebrew lines run right to left beside English ones; lines
        // of only Markdown syntax or numbers stay left to right.
        textDirection = TEXT_DIRECTION_FIRST_STRONG_LTR
        textAlignment = TEXT_ALIGNMENT_GRAVITY
        // Kinsoku: CJK closing punctuation and small kana never start a line.
        if (android.os.Build.VERSION.SDK_INT >= 33) lineBreakStyle = android.graphics.text.LineBreakConfig.LINE_BREAK_STYLE_STRICT
        // While a long note is still arriving, typing waits (a few frames):
        // an edit then would save the note without its unloaded end.
        filters = filters + android.text.InputFilter { source, _, _, dest, dstart, dend ->
            if (loading != null && !updating) dest.subSequence(dstart, dend) else null
        }
    }

    private val settings = context.getSharedPreferences("studio", 0)
    private var spellCheck = false
    private var grammarCheck = false
    /** Settings › Writing › Typewriter scrolling: the caret's line stays mid-screen. */
    private var typewriter = false

    /**
     * Settings › Writing, read again on every bind so a change applies to
     * open notes at once. Spell check turns the keyboard's suggestions and
     * the system spell checker on; off, the keyboard stays literal.
     */
    private fun readWritingSettings(force: Boolean = false) {
        val spell = settings.getBoolean("spellCheck", false)
        if (force || spell != spellCheck) {
            spellCheck = spell
            val start = selectionStart; val end = selectionEnd
            inputType = InputType.TYPE_CLASS_TEXT or InputType.TYPE_TEXT_FLAG_MULTI_LINE or
                if (spell) InputType.TYPE_TEXT_FLAG_AUTO_CORRECT else InputType.TYPE_TEXT_FLAG_NO_SUGGESTIONS
            if (!force && start >= 0) setSelection(start.coerceAtMost(length()), end.coerceAtMost(length()))
        }
        val grammar = settings.getBoolean("grammarCheck", false)
        if (force || grammar != grammarCheck) { grammarCheck = grammar; scheduleGrammar() }
        typewriter = settings.getBoolean("typewriterScroll", false)
    }

    private fun centreCaret(offset: Int): Boolean {
        if (!typewriter || !hasFocus() || loading != null || height == 0) return false
        val layout = layout ?: return false
        val line = layout.getLineForOffset(offset.coerceIn(0, length()))
        val middle = totalPaddingTop + (layout.getLineTop(line) + layout.getLineBottom(line)) / 2
        // The band the person sees: below the toolbar's inset (the top
        // padding) and above the keyboard, which covers this view's foot.
        val window = IntArray(2).also { getLocationInWindow(it) }
        val keyboard = rootWindowInsets?.let {
            androidx.core.view.WindowInsetsCompat.toWindowInsetsCompat(it, this)
                .getInsets(androidx.core.view.WindowInsetsCompat.Type.ime() or androidx.core.view.WindowInsetsCompat.Type.navigationBars()).bottom
        } ?: 0
        val shown = minOf(height, rootView.height - keyboard - window[1])
        val centre = (paddingTop + shown) / 2
        // Past the end too, so the last lines also reach the middle: TextView
        // clips its text to the padding, so no bottom inset can make that room.
        val target = (middle - centre).coerceAtLeast(0)
        if (target != scrollY) scrollTo(scrollX, target)
        return true
    }

    override fun bringPointIntoView(offset: Int): Boolean = centreCaret(offset) || super.bringPointIntoView(offset)
    override fun bringPointIntoView(offset: Int, requestRectWithoutFocus: Boolean): Boolean =
        centreCaret(offset) || super.bringPointIntoView(offset, requestRectWithoutFocus)

    /** Settings › Writing › Grammar check: the desktop's offline hints, as the system's grammar underline. */
    private val grammarMarks = ArrayList<Pair<android.text.style.SuggestionSpan, GrammarCheck.Issue>>()
    private val grammarPass = Runnable { markGrammar() }
    private fun scheduleGrammar() {
        removeCallbacks(grammarPass)
        postDelayed(grammarPass, 700)
    }
    private fun markGrammar() {
        val editable = text ?: return
        if (loading != null) { scheduleGrammar(); return }
        val wanted = if (grammarCheck && editable.length < 400_000 && GrammarCheck.english(editable)) GrammarCheck.issues(editable) else emptyList()
        // Only the difference: re-marking every hint re-lays out its lines.
        val kept = HashSet<GrammarCheck.Issue>()
        grammarMarks.removeAll { (span, issue) ->
            val start = editable.getSpanStart(span)
            val current = issue.copy(start = start, end = editable.getSpanEnd(span))
            val keep = start >= 0 && current in wanted
            if (keep) kept += current else editable.removeSpan(span)
            !keep
        }
        val flag = if (android.os.Build.VERSION.SDK_INT >= 31) android.text.style.SuggestionSpan.FLAG_GRAMMAR_ERROR
            else android.text.style.SuggestionSpan.FLAG_EASY_CORRECT
        for (issue in wanted) {
            if (issue in kept) continue
            val span = android.text.style.SuggestionSpan(context, arrayOf(issue.fix), flag)
            editable.setSpan(span, issue.start, issue.end, android.text.Spanned.SPAN_EXCLUSIVE_EXCLUSIVE)
            grammarMarks += span to issue
        }
    }

    // After the settings' fields above exist (an earlier init block runs first).
    init { readWritingSettings(force = true) }

    /** Lists continue, brackets pair and pastes convert, as in the desktop editor. */
    var smartEditing = true
    /** Pasted YouTube links become thumbnail cards. */
    var youtubeCards = true
    /** LaTeX repairs on pasted text (the reading font's autofix setting). */
    var repairPastes = true
    /** A pasted or shared picture to store with the note and insert at the caret. */
    var onPasteImage: ((android.net.Uri, String) -> Unit)? = null
    /** Typed `/` at a line start or `[[`: the caret offset, for the command and link menus. */
    var onTrigger: ((kind: String, at: Int) -> Unit)? = null
    /** A long-pressed link's target (wikilink, relative note or URL), for the preview card. */
    var onPeekLink: ((String) -> Unit)? = null

    private var touchX = 0f
    private var touchY = 0f
    private var touchTime = 0L
    private var touchMoved = false
    private var peekTarget: String? = null
    private var peeked = false
    private val peek = Runnable {
        val target = peekTarget ?: return@Runnable
        peeked = true
        // Stop the editor's own long press (word selection) under the card.
        val cancel = android.view.MotionEvent.obtain(touchTime, android.os.SystemClock.uptimeMillis(), android.view.MotionEvent.ACTION_CANCEL, touchX, touchY, 0)
        super.onTouchEvent(cancel)
        cancel.recycle()
        cancelLongPress()
        performHapticFeedback(android.view.HapticFeedbackConstants.LONG_PRESS)
        onPeekLink?.invoke(target)
    }

    /** The text offset under a touch, or -1 off the text (past a line's end, below the last line). */
    protected fun offsetAt(x: Float, y: Float): Int {
        val layout = layout ?: return -1
        val localY = y - totalPaddingTop + scrollY
        if (localY < 0 || localY > layout.height) return -1
        val line = layout.getLineForVertical(localY.toInt())
        val localX = x - totalPaddingLeft + scrollX
        if (localX < layout.getLineLeft(line) - 8 || localX > layout.getLineRight(line) + 8) return -1
        return layout.getOffsetForHorizontal(line, localX)
    }

    private fun linkUnder(x: Float, y: Float): String? {
        val content = text ?: return null
        val offset = offsetAt(x, y).takeIf { it >= 0 } ?: return null
        val start = content.lastIndexOf('\n', (offset - 1).coerceAtLeast(0)).let { if (offset == 0 || it < 0) 0 else it + 1 }
        val end = content.indexOf('\n', offset).let { if (it < 0) content.length else it }
        if (end - start > 4000) return null
        return linkTargetAt(content.subSequence(start, end).toString(), offset - start)
    }

    /** A tap (not a drag or long press) at a point: true when handled, so the caret stays put. */
    protected open fun tappedAt(x: Float, y: Float): Boolean = false

    override fun onTouchEvent(event: android.view.MotionEvent): Boolean {
        when (event.actionMasked) {
            android.view.MotionEvent.ACTION_DOWN -> {
                touchX = event.x; touchY = event.y; touchTime = event.downTime; touchMoved = false; peeked = false
                removeCallbacks(peek)
                peekTarget = if (onPeekLink != null) linkUnder(event.x, event.y) else null
                if (peekTarget != null) postDelayed(peek, (android.view.ViewConfiguration.getLongPressTimeout() * 0.8f).toLong())
            }
            android.view.MotionEvent.ACTION_MOVE -> {
                val slop = android.view.ViewConfiguration.get(context).scaledTouchSlop
                if (!touchMoved && kotlin.math.hypot(event.x - touchX, event.y - touchY) > slop) { touchMoved = true; removeCallbacks(peek) }
            }
            android.view.MotionEvent.ACTION_POINTER_DOWN -> { touchMoved = true; removeCallbacks(peek) }
            android.view.MotionEvent.ACTION_UP -> {
                removeCallbacks(peek)
                if (peeked) { peeked = false; return true }
                val tap = !touchMoved && event.eventTime - touchTime < android.view.ViewConfiguration.getLongPressTimeout()
                if (tap && tappedAt(event.x, event.y)) {
                    val cancel = android.view.MotionEvent.obtain(event).apply { action = android.view.MotionEvent.ACTION_CANCEL }
                    super.onTouchEvent(cancel)
                    cancel.recycle()
                    return true
                }
            }
            android.view.MotionEvent.ACTION_CANCEL -> { removeCallbacks(peek); peeked = false }
        }
        if (peeked) return true
        return super.onTouchEvent(event)
    }

    private var smartBusy = false
    private val smartTyping = object : android.text.TextWatcher {
        private var start = -1
        private var removed = 0
        private var added = 0
        private var markerLine: Pair<Int, String>? = null
        private var emptyPair: Pair<Int, Int>? = null
        override fun beforeTextChanged(text: CharSequence, start: Int, count: Int, after: Int) {
            markerLine = null
            emptyPair = null
            // A single Backspace right after a list marker takes the whole marker.
            if (!updating && !smartBusy && !replaying && smartEditing && count == 1 && after == 0) {
                val lineStart = text.lastIndexOf('\n', start - 1) + 1
                val lineEnd = text.indexOf('\n', start).let { if (it < 0) text.length else it }
                if (start + 1 <= lineEnd) markerLine = lineStart to text.subSequence(lineStart, lineEnd).toString()
                // Backspace (caret just after the character) in an empty pair takes both halves.
                if (selectionStart == start + 1 && selectionEnd == start + 1 && text[start] in PAIR_OPENERS)
                    emptyPair = MarkdownEditing.backspacePair(text.substring(0, start + 1), afterContext(text, start + 1))
            }
        }
        override fun onTextChanged(text: CharSequence, start: Int, before: Int, count: Int) {
            this.start = start; removed = before; added = count
        }
        override fun afterTextChanged(editable: android.text.Editable) {
            if (updating || smartBusy || replaying || !smartEditing) return
            smartBusy = true
            smartChanging = true
            try {
                val deleted = markerLine
                val pair = emptyPair
                if (removed == 1 && added == 0 && deleted != null && backspaceMarker(editable, deleted.first, deleted.second, start)) Unit
                else if (removed == 1 && added == 0 && pair != null) {
                    val from = (start - (pair.first - 1)).coerceAtLeast(0)
                    val to = (start + pair.second).coerceAtMost(editable.length)
                    if (from < to) editable.delete(from, to)
                    setSelection(from)
                } else if (removed == 0 && added == 1 && start in editable.indices) typed(editable, start, editable[start])
            } finally {
                smartBusy = false
                smartChanging = false
            }
        }
    }

    init { addTextChangedListener(smartTyping) }

    /**
     * Smart typing's own changes (a closer, a list marker) happen inside the
     * keystroke's change; reporting only once it is done, after smart
     * typing, makes keystroke and smart edit one undo step.
     */
    private var smartChanging = false
    init { doAfterTextChanged { if (!updating && !smartChanging && it != null) { onEdit(it.toString()); onTextEdited() } } }

    /** Source wraps list items, quotes and indented lines under their text, not their marker (as Obsidian). */
    protected open val hangingIndents: Boolean get() = true
    private class HangingIndent(rest: Int) : android.text.style.LeadingMarginSpan.Standard(0, rest)
    private var dirtyFrom = -1
    private var dirtyTo = -1
    private val indentWatcher = object : android.text.TextWatcher {
        override fun beforeTextChanged(s: CharSequence?, start: Int, count: Int, after: Int) {}
        override fun onTextChanged(s: CharSequence?, start: Int, before: Int, count: Int) {
            dirtyFrom = if (dirtyFrom < 0) start else minOf(dirtyFrom, start)
            dirtyTo = maxOf(dirtyTo, start + count)
        }
        override fun afterTextChanged(s: android.text.Editable?) {
            if (grammarCheck) scheduleGrammar()
            if (s == null || dirtyFrom < 0 || !hangingIndents) { dirtyFrom = -1; dirtyTo = -1; return }
            val from = dirtyFrom; val to = dirtyTo
            dirtyFrom = -1; dirtyTo = -1
            applyHangingIndents(s, from, to)
        }
    }
    init { addTextChangedListener(indentWatcher) }

    /** Re-marks the lines touching [from]..[to] with their hanging indent. */
    private fun applyHangingIndents(text: android.text.Editable, from: Int, to: Int) {
        val length = text.length
        var start = text.lastIndexOf('\n', (from - 1).coerceIn(-1, length - 1)).let { if (from <= 0) 0 else it + 1 }
        val end = text.indexOf('\n', to.coerceIn(0, length)).let { if (it < 0) length else it }
        while (start <= end && start <= length) {
            val lineEnd = text.indexOf('\n', start).let { if (it < 0) length else it }
            val spanEnd = if (lineEnd < length) lineEnd + 1 else lineEnd
            // Only this line's own mark: the previous line's ends where this one starts.
            for (old in text.getSpans(start, lineEnd, HangingIndent::class.java)) if (text.getSpanStart(old) == start) text.removeSpan(old)
            val prefix = MarkdownEditing.hangingPrefix(text, start, lineEnd)
            if (prefix > 0 && spanEnd > start) {
                val width = paint.measureText(text, start, start + prefix).toInt()
                text.setSpan(HangingIndent(width), start, spanEnd, android.text.Spanned.SPAN_PARAGRAPH)
            }
            if (lineEnd >= length) break
            start = lineEnd + 1
        }
    }

    /** Whether the Backspace took a whole list marker. */
    private fun backspaceMarker(editable: android.text.Editable, lineStart: Int, line: String, deletedAt: Int): Boolean {
        val caret = deletedAt + 1 - lineStart
        val units = MarkdownEditing.backspace(line, caret) ?: return false
        val from = (lineStart + caret - units).coerceAtLeast(lineStart)
        if (units > 1 && from < deletedAt) {
            editable.delete(from, deletedAt)
            setSelection(from)
            return true
        }
        return false
    }

    /** The text from [at] to the end of the line after [at]'s, as auto-pairing reads it. */
    private fun afterContext(text: CharSequence, at: Int): String {
        val lineEnd = text.indexOf('\n', at).let { if (it < 0) text.length else it }
        val nextEnd = if (lineEnd >= text.length) lineEnd else text.indexOf('\n', lineEnd + 1).let { if (it < 0) text.length else it }
        return text.subSequence(at, nextEnd).toString()
    }

    private fun typed(editable: android.text.Editable, at: Int, character: Char) {
        if (character == '\n') {
            val lineStart = editable.lastIndexOf('\n', at - 1) + 1
            val lineEnd = editable.indexOf('\n', at + 1).let { if (it < 0) editable.length else it }
            val line = editable.substring(lineStart, at) + editable.substring(at + 1, lineEnd)
            when (val enter = MarkdownEditing.enter(line, at - lineStart)) {
                is MarkdownEditing.Enter.Insert -> {
                    editable.replace(at, at + 1, enter.text)
                    setSelection(at + enter.text.length)
                }
                is MarkdownEditing.Enter.Replace -> {
                    // An empty item ends the list (or steps out a level): no new line.
                    editable.delete(at, at + 1)
                    editable.replace(lineStart, (lineStart + enter.length).coerceAtMost(editable.length), enter.with)
                    setSelection((lineStart + enter.with.length).coerceAtMost(editable.length))
                }
                null -> Unit
            }
            return
        }
        val before = editable.getOrNull(at - 1)
        if (character == '/' && (before == null || before == '\n')) onTrigger?.invoke("slash", at + 1)
        if (character == '[' && before == '[') onTrigger?.invoke("wikilink", at + 1)
        if (character.code < 32 || character.isLetterOrDigit() || character == ' ') return
        if (character !in PAIR_OPENERS && character !in ")]}") return
        val pair = MarkdownEditing.typePair(character, editable.substring(0, at), afterContext(editable, at + 1)) ?: return
        val from = (at - pair.deleteBefore).coerceAtLeast(0)
        val to = (at + 1 + pair.deleteAfter).coerceAtMost(editable.length)
        editable.replace(from, to, pair.insert)
        setSelection((from + pair.caret).coerceAtMost(editable.length))
    }

    override fun onKeyDown(keyCode: Int, event: android.view.KeyEvent): Boolean {
        // Tab and Shift+Tab indent or outdent the caret's line.
        if (keyCode == android.view.KeyEvent.KEYCODE_TAB && smartEditing && !event.isCtrlPressed && !event.isAltPressed) {
            val editable = text ?: return super.onKeyDown(keyCode, event)
            val caret = selectionStart.coerceAtLeast(0)
            val lineStart = editable.lastIndexOf('\n', caret - 1) + 1
            val lineEnd = editable.indexOf('\n', caret).let { if (it < 0) editable.length else it }
            val line = editable.substring(lineStart, lineEnd)
            if (event.isShiftPressed || MarkdownEditing.listed(line)) {
                val (width, indent) = MarkdownEditing.indent(line, event.isShiftPressed) ?: return true
                smartBusy = true
                try { editable.replace(lineStart, lineStart + width, indent) } finally { smartBusy = false }
                setSelection((caret + indent.length - width).coerceIn(lineStart, editable.length))
                return true
            }
        }
        return super.onKeyDown(keyCode, event)
    }

    override fun onTextContextMenuItem(id: Int): Boolean {
        if (id == android.R.id.paste && smartPaste()) return true
        return super.onTextContextMenuItem(id)
    }

    /**
     * Paste as the desktop does: a picture is stored with the note, a URL
     * over a selection links it, a YouTube URL becomes a card, rich HTML
     * becomes clean Markdown and LaTeX is repaired. "Paste as plain text"
     * stays verbatim.
     */
    private fun smartPaste(): Boolean {
        if (!smartEditing) return false
        val clipboard = context.getSystemService(android.content.ClipboardManager::class.java) ?: return false
        val clip = clipboard.primaryClip?.takeIf { it.itemCount > 0 } ?: return false
        val item = clip.getItemAt(0)
        val description = clip.description
        val imageType = (0 until description.mimeTypeCount).map { description.getMimeType(it) }.firstOrNull { it.startsWith("image/") }
        if (item.uri != null && imageType != null && onPasteImage != null) {
            onPasteImage?.invoke(item.uri, imageType)
            return true
        }
        val editable = text ?: return false
        val start = minOf(selectionStart, selectionEnd).coerceAtLeast(0)
        val end = maxOf(selectionStart, selectionEnd).coerceIn(start, editable.length)
        val plain = item.text?.toString() ?: item.coerceToText(context)?.toString() ?: return false
        val before = editable.substring(maxOf(0, start - 16_384), start)
        val selected = editable.substring(start, end)
        val insert = MarkdownEditing.paste(plain, selected, before, youtubeCards)
            ?: item.htmlText?.takeIf { !MarkdownEditing.inCode(before) }?.let { MarkdownEditing.htmlToMarkdown(it) }
                ?.takeIf { it.isNotEmpty() && it != plain.trim() }
            ?: if (repairPastes) MarkdownEditing.repairPaste(plain, before) else plain
        editable.replace(start, end, insert)
        setSelection((start + insert.length).coerceAtMost(editable.length))
        return true
    }

    /** The most leading this editor uses: Source caps it; Live follows Read. */
    protected open val maxLeading: Float get() = 1.45f

    fun bind(content: String, ink: Int, size: Float, lineSpacing: Float, top: Int, gutter: Int) {
        readWritingSettings()
        if (currentTextColor != ink) setTextColor(ink)
        if (textSize != size) setTextSize(android.util.TypedValue.COMPLEX_UNIT_PX, size)
        // A fixed extra, not a multiplier: a multiplier would grow with every
        // larger font, spreading heading lines in Live far apart.
        // The line is the chosen leading times the size, as in Read; the
        // font's own spacing already gives about 1.17 em, so only the rest is
        // added (it was stacked on top: 1.65 became about 1.93 em). Source
        // stays a little tighter so Markdown reads as a block, not a list.
        val extra = (size * minOf(lineSpacing, maxLeading) - paint.fontSpacing).coerceAtLeast(0f)
        if (lineSpacingExtra != extra || lineSpacingMultiplier != 1f) setLineSpacing(extra, 1f)
        if (paddingTop != top || paddingStart != gutter) {
            // TextView clips its text at the top padding once scrolled, so the
            // inset follows the toolbar: when the toolbar hides, the page uses
            // that space. Scrolling by the change keeps the text where it was.
            val moved = top - paddingTop
            setPaddingRelative(gutter, top, gutter, gutter)
            if (scrollY > 0 && moved != 0) scrollTo(scrollX, (scrollY + moved).coerceAtLeast(0))
        }
        if (!TextUtils.equals(loading ?: text, content)) bindText(content)
    }

    /** Replaces the selection with [markdown] as the person's own edit. */
    fun insertAtCaret(markdown: String) {
        val editable = text ?: return
        val start = maxOf(0, minOf(selectionStart, selectionEnd))
        val end = maxOf(selectionStart, selectionEnd).coerceIn(start, editable.length)
        val before = if (start > 0 && editable[start - 1] != '\n') "\n\n" else ""
        editable.replace(start, end, before + markdown + "\n")
    }

    /** The characters (UTF-16) laid out on screen, or null before layout. */
    fun visibleRange(): IntRange? {
        val layout = layout ?: return null
        return layout.getLineStart(layout.getLineForVertical(scrollY)) until layout.getLineEnd(layout.getLineForVertical(scrollY + height))
    }

    var onReadingOffsetChanged: ((Int) -> Unit)? = null
    var initialReadingOffset: Int? = null
    private var followingReader = false

    private var laidOutWidth = 0

    override fun onLayout(changed: Boolean, left: Int, top: Int, right: Int, bottom: Int) {
        // Only a new width reflows the text and needs the reading place kept.
        // A height change is the keyboard opening or closing: EditText already
        // keeps the caret in view, and re-anchoring as well made the two
        // scrolls fight, so a tap jumped the page.
        val reflowed = changed && right - left != laidOutWidth
        laidOutWidth = right - left
        val anchor = initialReadingOffset ?: visibleRange()?.first?.takeIf { reflowed }
        super.onLayout(changed, left, top, right, bottom)
        if (anchor != null && anchor <= (text?.length ?: 0)) {
            initialReadingOffset = null
            scrollToSource(anchor, paddingTop)
            onReadingOffsetChanged?.invoke(anchor)
        }
    }

    /** The scrollbar's feed: scroll position, content height and visible height. */
    var onScrollMetrics: ((Int, Int, Int) -> Unit)? = null
    fun reportScroll() = onScrollMetrics?.invoke(scrollY, computeVerticalScrollRange(), computeVerticalScrollExtent())
    /** Scrolls to [fraction] of the note (0 top, 1 end), for the scrollbar's drag. */
    fun scrollToFraction(fraction: Float) {
        val range = (computeVerticalScrollRange() - computeVerticalScrollExtent()).coerceAtLeast(0)
        scrollTo(0, (fraction.coerceIn(0f, 1f) * range).toInt())
    }

    override fun onSizeChanged(w: Int, h: Int, oldw: Int, oldh: Int) {
        super.onSizeChanged(w, h, oldw, oldh)
        post { reportScroll() }
    }

    override fun onScrollChanged(horizontal: Int, vertical: Int, oldHorizontal: Int, oldVertical: Int) {
        super.onScrollChanged(horizontal, vertical, oldHorizontal, oldVertical)
        reportScroll()
        if (initialReadingOffset == null && !followingReader) visibleRange()?.first?.let { onReadingOffsetChanged?.invoke(it) }
    }

    fun followReadingOffset(offset: Int) {
        if (layout == null || offset > (text?.length ?: 0)) {
            initialReadingOffset = offset
            return
        }
        followingReader = true
        try {
            scrollToSource(offset.coerceAtLeast(0), paddingTop)
        } finally {
            followingReader = false
        }
    }

    /** Puts the caret at [offset] and scrolls its line to the top, below [top] pixels of chrome. */
    fun jumpTo(offset: Int, top: Int = paddingTop) {
        val editable = text ?: return
        val at = offset.coerceIn(0, editable.length)
        setSelection(at)
        scrollToSource(at, top)
    }

    private fun scrollToSource(offset: Int, top: Int) {
        val layout = layout ?: return
        val line = layout.getLineForOffset(offset)
        val bottom = maxOf(0, layout.height + paddingTop + paddingBottom - height)
        scrollTo(0, (layout.getLineTop(line) + paddingTop - top).coerceIn(0, bottom))
    }

    /** Called after the person changes the text (not after [bindText]). */
    protected open fun onTextEdited() = Unit

    /** Replaces the text from the model, keeping the selection where it can. */
    protected open fun bindText(content: String) = setQuietly(content)

    /** True while an undo or redo step is applied: smart typing must not rewrite it. */
    private var replaying = false

    /**
     * Applies an undo or redo step as an edit, caret after it. It is still
     * reported (the note changes) but never auto-paired, list-continued or
     * menu-triggered, so redo survives and the text is exactly the step's.
     */
    fun apply(change: TextChange) {
        val editable = text ?: return
        val start = change.at.coerceIn(0, editable.length)
        replaying = true
        try {
            editable.replace(start, (start + change.length).coerceAtMost(editable.length), change.text)
        } finally {
            replaying = false
        }
        setSelection((start + change.text.length).coerceAtMost(editable.length))
        bringPointIntoView(selectionStart)
    }

    /** The text being loaded in pieces, until it is all in the editor. */
    private var loading: CharSequence? = null
    private var loadStep: Runnable? = null
    /** The whole note, even while a long one is still being loaded in pieces. */
    protected fun fullText(): String = (loading ?: text)?.toString().orEmpty()
    /** Called once a long note has been loaded in full. */
    protected open fun onLoaded() = Unit

    /**
     * Sets text (plain or styled) without reporting it as an edit. A long
     * note is laid out in pieces: the first screenful at once, the rest a
     * slice per frame, because EditText measures all of its text when it is
     * set (half a second for a 200 kB note, frozen).
     */
    protected fun setQuietly(content: CharSequence) {
        loadStep?.let { removeCallbacks(it) }
        loadStep = null
        loading = null
        val oldStart = selectionStart.coerceIn(0, content.length)
        val oldEnd = selectionEnd.coerceIn(0, content.length)
        val top = scrollY
        if (content.length <= LOAD_FIRST * 2) {
            updating = true
            try {
                setText(content)
                setSelection(oldStart, oldEnd)
                scrollTo(0, top)
            } finally {
                updating = false
            }
            return
        }
        fun cut(at: Int): Int {
            if (at >= content.length) return content.length
            val line = TextUtils.indexOf(content, '\n', at)
            return if (line < 0 || line - at > 4_000) at else line + 1
        }
        var at = cut(maxOf(LOAD_FIRST, oldEnd))
        loading = content
        updating = true
        try {
            setText(content.subSequence(0, at))
            setSelection(minOf(oldStart, at), minOf(oldEnd, at))
            scrollTo(0, top)
        } finally {
            updating = false
        }
        val step = object : Runnable {
            override fun run() {
                val editable = text ?: return
                if (loading !== content) return
                val next = cut(at + LOAD_SLICE)
                updating = true
                try { editable.append(content, at, next) } finally { updating = false }
                at = next
                if (at < content.length) { postOnAnimation(this); return }
                loading = null
                loadStep = null
                updating = true
                try { setSelection(oldStart, oldEnd); scrollTo(0, top) } finally { updating = false }
                onLoaded()
            }
        }
        loadStep = step
        postOnAnimation(step)
    }

    /** The formatting bar and shortcuts, through the shared core's toggles. */
    fun format(action: String) {
        val source = text ?: return
        val start = minOf(selectionStart, selectionEnd).coerceAtLeast(0)
        val end = maxOf(selectionStart, selectionEnd).coerceAtLeast(0)
        val lineStart = source.lastIndexOf('\n', start - 1) + 1
        val lineEnd = source.indexOf('\n', start).let { if (it < 0) source.length else it }
        val line = source.substring(lineStart, lineEnd)
        fun apply(edit: TextEdit?) {
            edit ?: return
            source.replace(edit.start, edit.end, edit.text)
            setSelection(edit.selectStart.coerceIn(0, source.length), edit.selectEnd.coerceIn(0, source.length))
        }
        fun replaceLine(with: String?) {
            with ?: return
            val caret = start - lineStart
            source.replace(lineStart, lineEnd, with)
            setSelection((lineStart + caret + with.length - line.length).coerceIn(lineStart, lineStart + with.length))
        }
        fun prefix(marker: String) {
            if (source.startsWith(marker, lineStart)) source.delete(lineStart, lineStart + marker.length) else source.insert(lineStart, marker)
        }
        // The transforms work on a window around the selection: fast in long notes.
        val windowStart = maxOf(0, source.lastIndexOf('\n', maxOf(0, start - 2000)).coerceAtLeast(0))
        val windowEnd = minOf(source.length, end + 2000)
        val window = source.substring(windowStart, windowEnd)
        fun toggle(marker: String) = apply(MarkdownEditing.toggle(window, start - windowStart, end - windowStart, marker)?.let {
            TextEdit(it.start + windowStart, it.end + windowStart, it.text, it.selectStart + windowStart, it.selectEnd + windowStart)
        })
        requestFocus()
        when (action) {
            "bold" -> toggle("**")
            "italic" -> toggle("*")
            "strike" -> toggle("~~")
            "highlight" -> toggle("==")
            "inline_code" -> toggle("`")
            "inline_math" -> toggle("$")
            "link" -> apply(MarkdownEditing.link(window, start - windowStart, end - windowStart)?.let {
                TextEdit(it.start + windowStart, it.end + windowStart, it.text, it.selectStart + windowStart, it.selectEnd + windowStart)
            })
            "heading" -> replaceLine(MarkdownEditing.heading(line, (line.takeWhile { it == '#' }.length % 6) + 1))
            "task" -> replaceLine(MarkdownEditing.task(line))
            "list" -> prefix("- ")
            "numbered" -> prefix("1. ")
            "quote" -> prefix("> ")
            "wikilink" -> {
                source.replace(start, end, "[[" + source.substring(start, end) + "]]")
                setSelection(start + 2, end + 2)
                if (start == end) onTrigger?.invoke("wikilink", start + 2)
            }
        }
    }

    fun find(query: String, direction: Int): Boolean {
        val source = text ?: return false
        val all = findMatches(source, findPattern(query))
        if (all.isEmpty()) return false
        val match = if (direction < 0) {
            val before = minOf(selectionStart, selectionEnd)
            all.lastOrNull { it.first < before } ?: all.last()
        } else {
            val after = maxOf(0, selectionStart, selectionEnd)
            all.firstOrNull { it.first >= after } ?: all.first()
        }
        requestFocus()
        setSelection(match.first, match.last + 1)
        return true
    }

    private val findMark = android.text.style.BackgroundColorSpan(0x99F6C945.toInt())
    private var findAt = -1
    private var findLength = 0

    /**
     * The find bar's step: marks the next (or previous) match with a
     * highlighter tint and scrolls to it, leaving focus in the find field so
     * typing keeps searching. Returns (match number, total), (0, 0) for none.
     */
    fun findInBar(query: String, direction: Int): Pair<Int, Int> {
        val source = text ?: return 0 to 0
        source.removeSpan(findMark)
        val ranges = findMatches(source, findPattern(query))
        if (ranges.isEmpty()) { findAt = -1; findLength = 0; return 0 to 0 }
        val all = ranges.map { it.first }
        val from = if (findAt >= 0) findAt else scrollY.let { y -> layout?.let { it.getLineStart(it.getLineForVertical(y)) } ?: 0 }
        val index = when {
            direction == 0 -> all.indexOfFirst { it >= from }.let { if (it < 0) 0 else it }
            direction > 0 -> all.indexOfFirst { it > from }.let { if (it < 0) 0 else it }
            else -> all.indexOfLast { it < from }.let { if (it < 0) all.lastIndex else it }
        }
        findAt = all[index]
        findLength = ranges[index].last + 1 - findAt
        source.setSpan(findMark, findAt, findAt + findLength, android.text.Spanned.SPAN_EXCLUSIVE_EXCLUSIVE)
        layout?.let { l ->
            val line = l.getLineForOffset(findAt)
            // Just under the toolbar, clear of the keyboard and the find bar.
            scrollTo(0, (l.getLineTop(line) - (48 * resources.displayMetrics.density).toInt()).coerceAtLeast(0))
        }
        return index + 1 to all.size
    }

    /** Clears the find bar's mark, leaving the caret at the last match. */
    fun endFind(query: String) {
        text?.removeSpan(findMark)
        // A caret after the match, not a selected range: a selection left
        // behind showed as a faded accent-tinted box (pink with rose or
        // System accents), most visibly at the top of fullscreen.
        if (findAt >= 0 && query.isNotEmpty()) setSelection((findAt + findLength).coerceAtMost(text?.length ?: 0))
        findAt = -1
    }

    fun replaceMatch(query: String, replacement: String): Boolean {
        val source = text ?: return false
        val pattern = findPattern(query) ?: return false
        val left = minOf(selectionStart, selectionEnd)
        val right = maxOf(selectionStart, selectionEnd)
        val selected = findMatches(source, pattern).any { it.first == left && it.last + 1 == right }
        if (!selected && !find(query, 1)) return false
        val start = minOf(selectionStart, selectionEnd)
        val end = maxOf(selectionStart, selectionEnd)
        val with = replacementFor(source.substring(start, end), pattern, replacement)
        source.replace(start, end, with)
        setSelection(start + with.length)
        return true
    }

    /** Replaces every match as one edit (one undo step); returns how many. */
    fun replaceAll(query: String, replacement: String): Int {
        val source = text ?: return 0
        val pattern = findPattern(query) ?: return 0
        val all = findMatches(source, pattern, limit = Int.MAX_VALUE)
        if (all.isEmpty()) return 0
        val result = StringBuilder(source.length)
        var last = 0
        for (range in all) {
            result.append(source, last, range.first)
            result.append(replacementFor(source.substring(range.first, range.last + 1), pattern, replacement))
            last = range.last + 1
        }
        result.append(source, last, source.length)
        source.replace(0, source.length, result)
        setSelection(minOf(all.first().first, source.length))
        return all.size
    }
}

@Composable
internal fun NativeSourceFindDialog(
    query: String,
    onQuery: (String) -> Unit,
    replace: Boolean,
    onFind: () -> Boolean,
    onReplace: (String) -> Boolean,
    onReplaceAll: (String) -> Int = { 0 },
    onDismiss: () -> Unit,
) {
    var replacement by rememberSaveable { mutableStateOf("") }
    var noMatch by rememberSaveable { mutableStateOf(false) }
    AlertDialog(
        title = { Text(stringResource(if (replace) R.string.find_and_replace else R.string.find_in_note)) },
        text = {
            Column(verticalArrangement = Arrangement.spacedBy(12.dp)) {
                OutlinedTextField(query, { onQuery(it); noMatch = false }, label = { Text(stringResource(R.string.find)) },
                    supportingText = if (noMatch) ({ Text(stringResource(R.string.no_matches)) }) else null, singleLine = true)
                if (replace) {
                    OutlinedTextField(replacement, { replacement = it }, label = { Text(stringResource(R.string.replace_with)) }, singleLine = true)
                }
                // Match case, whole word and regex, shared with the find bar.
                androidx.compose.foundation.layout.FlowRow(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                    listOf(
                        Triple(R.string.match_case, FindOptions.matchCase) { v: Boolean -> FindOptions.matchCase = v },
                        Triple(R.string.whole_word, FindOptions.wholeWord) { v: Boolean -> FindOptions.wholeWord = v },
                        Triple(R.string.use_regex, FindOptions.regex) { v: Boolean -> FindOptions.regex = v },
                    ).forEach { (label, checked, set) ->
                        androidx.compose.material3.FilterChip(checked, { set(!checked); noMatch = false }, label = { Text(stringResource(label)) },
                            leadingIcon = if (checked) ({ androidx.compose.material3.Icon(androidx.compose.material.icons.Icons.Rounded.Check, null, androidx.compose.ui.Modifier.size(18.dp)) }) else null)
                    }
                }
            }
        },
        confirmButton = {
            TextButton(enabled = query.isNotEmpty(), onClick = {
                val found = if (replace) onReplace(replacement) else onFind()
                if (found) onDismiss() else noMatch = true
            }) { Text(stringResource(if (replace) R.string.replace else R.string.find_next)) }
        },
        dismissButton = {
            androidx.compose.foundation.layout.Row {
                if (replace) TextButton(enabled = query.isNotEmpty(), onClick = {
                    if (onReplaceAll(replacement) > 0) onDismiss() else noMatch = true
                }) { Text(stringResource(R.string.replace_all)) }
                TextButton(onClick = onDismiss) { Text(stringResource(R.string.close)) }
            }
        },
        onDismissRequest = onDismiss,
    )
}

/** Characters laid out at once when a long note is set, then per frame. */
private const val LOAD_FIRST = 24_000
private const val LOAD_SLICE = 12_000
