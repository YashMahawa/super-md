package dev.supermd.studio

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

/** Android owns IME composition, selection, scrolling and the undo history. */
internal open class NativeSourceEditor(
    context: Context,
    onEdit: (String) -> Unit,
) : EditText(context) {
    private var updating = false

    init {
        background = null
        gravity = Gravity.TOP or Gravity.START
        inputType = InputType.TYPE_CLASS_TEXT or InputType.TYPE_TEXT_FLAG_MULTI_LINE or
            InputType.TYPE_TEXT_FLAG_NO_SUGGESTIONS
        setHorizontallyScrolling(false)
        // High-quality breaking and hyphenation made a 200 KB note take over a
        // second to lay out; simple breaking reads the same for prose.
        // Same value (0) as LineBreaker.BREAK_STRATEGY_SIMPLE, which needs API 29.
        //noinspection WrongConstant
        breakStrategy = android.text.Layout.BREAK_STRATEGY_SIMPLE
        hyphenationFrequency = android.text.Layout.HYPHENATION_FREQUENCY_NONE
        typeface = Typeface.MONOSPACE
        isVerticalScrollBarEnabled = true
        // Each paragraph takes the direction of its first strong character, so
        // Arabic or Hebrew lines run right to left beside English ones; lines
        // of only Markdown syntax or numbers stay left to right.
        textDirection = TEXT_DIRECTION_FIRST_STRONG_LTR
        textAlignment = TEXT_ALIGNMENT_GRAVITY
        // Kinsoku: CJK closing punctuation and small kana never start a line.
        if (android.os.Build.VERSION.SDK_INT >= 33) lineBreakStyle = android.graphics.text.LineBreakConfig.LINE_BREAK_STYLE_STRICT
        doAfterTextChanged { if (!updating && it != null) { onEdit(it.toString()); onTextEdited() } }
    }

    fun bind(content: String, ink: Int, size: Float, lineSpacing: Float, top: Int, gutter: Int) {
        if (currentTextColor != ink) setTextColor(ink)
        if (textSize != size) setTextSize(android.util.TypedValue.COMPLEX_UNIT_PX, size)
        // A fixed extra, not a multiplier: a multiplier would grow with every
        // larger font, spreading heading lines in Live far apart.
        val extra = paint.fontSpacing * (lineSpacing - 1f)
        if (lineSpacingExtra != extra || lineSpacingMultiplier != 1f) setLineSpacing(extra, 1f)
        if (paddingTop != top || paddingStart != gutter) setPaddingRelative(gutter, top, gutter, gutter)
        if (!TextUtils.equals(text, content)) bindText(content)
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

    /** Puts the caret at [offset] and scrolls its line to the top, below [top] pixels of chrome. */
    fun jumpTo(offset: Int, top: Int = paddingTop) {
        val editable = text ?: return
        val at = offset.coerceIn(0, editable.length)
        setSelection(at)
        val layout = layout ?: return
        val line = layout.getLineForOffset(at)
        val bottom = maxOf(0, layout.height + paddingTop + paddingBottom - height)
        scrollTo(0, (layout.getLineTop(line) + paddingTop - top).coerceIn(0, bottom))
    }

    /** Called after the person changes the text (not after [bindText]). */
    protected open fun onTextEdited() = Unit

    /** Replaces the text from the model, keeping the selection where it can. */
    protected open fun bindText(content: String) = setQuietly(content)

    /** Applies an undo or redo step as an ordinary edit, caret after it. */
    fun apply(change: TextChange) {
        val editable = text ?: return
        val start = change.at.coerceIn(0, editable.length)
        editable.replace(start, (start + change.length).coerceAtMost(editable.length), change.text)
        setSelection((start + change.text.length).coerceAtMost(editable.length))
        bringPointIntoView(selectionStart)
    }

    /** Sets text (plain or styled) without reporting it as an edit. */
    protected fun setQuietly(content: CharSequence) {
        val oldStart = selectionStart.coerceIn(0, content.length)
        val oldEnd = selectionEnd.coerceIn(0, content.length)
        val top = scrollY
        updating = true
        try {
            setText(content)
            setSelection(oldStart, oldEnd)
            scrollTo(0, top)
        } finally {
            updating = false
        }
    }

    /** The formatting bar and shortcuts: wrap the selection or prefix its lines. */
    fun format(action: String) {
        val source = text ?: return
        val start = minOf(selectionStart, selectionEnd).coerceAtLeast(0)
        val end = maxOf(selectionStart, selectionEnd).coerceAtLeast(0)
        fun wrap(before: String, after: String = before) {
            source.insert(end, after)
            source.insert(start, before)
            setSelection(start + before.length, end + before.length)
        }
        fun prefix(marker: String) {
            val line = source.lastIndexOf('\n', start - 1) + 1
            if (source.startsWith(marker, line)) source.delete(line, line + marker.length) else source.insert(line, marker)
        }
        requestFocus()
        when (action) {
            "bold" -> wrap("**")
            "italic" -> wrap("*")
            "inline_code" -> wrap("`")
            "inline_math" -> wrap("$")
            "link" -> wrap("[", "](https://)")
            "heading" -> prefix("# ")
            "list" -> prefix("- ")
            "quote" -> prefix("> ")
        }
    }

    fun find(query: String, direction: Int): Boolean {
        if (query.isEmpty()) return false
        val source = text ?: return false
        val match = if (direction < 0) {
            val before = minOf(selectionStart, selectionEnd) - 1
            val from = if (before >= 0) source.lastIndexOf(query, before, ignoreCase = true) else -1
            from.takeIf { it >= 0 } ?: source.lastIndexOf(query, ignoreCase = true)
        } else {
            val after = maxOf(0, selectionStart, selectionEnd)
            source.indexOf(query, after, ignoreCase = true).takeIf { it >= 0 }
                ?: source.indexOf(query, ignoreCase = true)
        }
        if (match < 0) return false
        requestFocus()
        setSelection(match, match + query.length)
        return true
    }

    fun replaceMatch(query: String, replacement: String): Boolean {
        if (query.isEmpty()) return false
        val source = text ?: return false
        val left = minOf(selectionStart, selectionEnd)
        val right = maxOf(selectionStart, selectionEnd)
        val selected = left >= 0 && right - left == query.length &&
            source.regionMatches(left, query, 0, query.length, ignoreCase = true)
        if (!selected && !find(query, 1)) return false
        val start = minOf(selectionStart, selectionEnd)
        val end = maxOf(selectionStart, selectionEnd)
        source.replace(start, end, replacement)
        setSelection(start + replacement.length)
        return true
    }
}

@Composable
internal fun NativeSourceFindDialog(
    query: String,
    onQuery: (String) -> Unit,
    replace: Boolean,
    onFind: () -> Boolean,
    onReplace: (String) -> Boolean,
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
            }
        },
        confirmButton = {
            TextButton(enabled = query.isNotEmpty(), onClick = {
                val found = if (replace) onReplace(replacement) else onFind()
                if (found) onDismiss() else noMatch = true
            }) { Text(stringResource(if (replace) R.string.replace else R.string.find_next)) }
        },
        dismissButton = { TextButton(onClick = onDismiss) { Text(stringResource(R.string.close)) } },
        onDismissRequest = onDismiss,
    )
}
