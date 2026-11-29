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
import androidx.core.widget.doAfterTextChanged

/** Android owns IME composition, selection, scrolling and the undo history. */
internal class NativeSourceEditor(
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
        typeface = Typeface.MONOSPACE
        isVerticalScrollBarEnabled = true
        doAfterTextChanged { if (!updating && it != null) onEdit(it.toString()) }
    }

    fun bind(content: String, ink: Int, size: Float, lineSpacing: Float, top: Int, gutter: Int) {
        if (currentTextColor != ink) setTextColor(ink)
        if (textSize != size) setTextSize(android.util.TypedValue.COMPLEX_UNIT_PX, size)
        if (lineSpacingMultiplier != lineSpacing) setLineSpacing(0f, lineSpacing)
        if (paddingTop != top || paddingStart != gutter) setPaddingRelative(gutter, top, gutter, gutter)
        if (TextUtils.equals(text, content)) return
        val oldStart = selectionStart.coerceIn(0, content.length)
        val oldEnd = selectionEnd.coerceIn(0, content.length)
        updating = true
        try {
            setText(content)
            setSelection(oldStart, oldEnd)
        } finally {
            updating = false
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
        title = { Text(if (replace) "Find and replace" else "Find in note") },
        text = {
            Column(verticalArrangement = Arrangement.spacedBy(12.dp)) {
                OutlinedTextField(query, { onQuery(it); noMatch = false }, label = { Text("Find") },
                    supportingText = if (noMatch) ({ Text("No matches") }) else null, singleLine = true)
                if (replace) {
                    OutlinedTextField(replacement, { replacement = it }, label = { Text("Replace with") }, singleLine = true)
                }
            }
        },
        confirmButton = {
            TextButton(enabled = query.isNotEmpty(), onClick = {
                val found = if (replace) onReplace(replacement) else onFind()
                if (found) onDismiss() else noMatch = true
            }) { Text(if (replace) "Replace" else "Find next") }
        },
        dismissButton = { TextButton(onClick = onDismiss) { Text("Close") } },
        onDismissRequest = onDismiss,
    )
}
