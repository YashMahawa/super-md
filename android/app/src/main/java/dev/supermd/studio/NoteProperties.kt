package dev.supermd.studio

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.intl.LocaleList
import androidx.compose.ui.text.toUpperCase
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp

/** One front-matter field: a scalar is a one-item list; lists show as chips. */
internal data class NoteProperty(val key: String, val values: List<String>, val list: Boolean)

/**
 * The YAML front matter of [markdown] as fields, for the Read properties
 * card: `key: value`, inline `[a, b]` lists and `- item` block lists.
 * Nested maps keep their text. Null when the note has no front matter.
 */
internal fun noteProperties(markdown: String): List<NoteProperty>? {
    val text = markdown.removePrefix(0xFEFF.toChar().toString())
    if (!text.startsWith("---\n") && !text.startsWith("---\r\n")) return null
    val lines = text.lines()
    val end = (1 until lines.size).firstOrNull { lines[it].trimEnd() == "---" || lines[it].trimEnd() == "..." } ?: return null
    val out = ArrayList<NoteProperty>()
    var index = 1
    fun clean(value: String) = value.trim().removeSurrounding("\"").removeSurrounding("'").trim()
    while (index < end) {
        val line = lines[index]
        val match = Regex("""^([^\s#:][^:]*):(?:\s+(.*))?$""").find(line.trimEnd())
        if (match == null) { index++; continue }
        val key = match.groupValues[1].trim()
        val value = match.groupValues[2].trim()
        index++
        when {
            value.startsWith("[") && value.endsWith("]") ->
                out += NoteProperty(key, value.drop(1).dropLast(1).split(',').map(::clean).filter { it.isNotEmpty() }, true)
            value.isNotEmpty() && value != "|" && value != ">" -> out += NoteProperty(key, listOf(clean(value)), false)
            else -> {
                val items = ArrayList<String>()
                val nested = StringBuilder()
                while (index < end && (lines[index].startsWith(" ") || lines[index].startsWith("\t") || lines[index].trimStart().startsWith("- "))) {
                    val inner = lines[index].trim()
                    if (inner.startsWith("- ")) items += clean(inner.removePrefix("- ")) else if (inner.isNotEmpty()) nested.append(if (nested.isEmpty()) "" else " ").append(inner)
                    index++
                }
                if (items.isNotEmpty()) out += NoteProperty(key, items.filter { it.isNotEmpty() }, true)
                else if (nested.isNotEmpty()) out += NoteProperty(key, listOf(nested.toString()), false)
            }
        }
    }
    return out.takeIf { it.isNotEmpty() }
}

/** Front matter as a compact card above the note, like the Linux reader. */
@OptIn(ExperimentalLayoutApi::class)
@Composable
internal fun PropertiesCard(properties: List<NoteProperty>, size: Float) {
    val palette = MaterialTheme.colorScheme
    val title = properties.firstOrNull { it.key.equals("title", ignoreCase = true) }?.values?.firstOrNull()
    val rows = properties.filterNot { it.key.equals("title", ignoreCase = true) }
    val shape = RoundedCornerShape(14.dp)
    Column(Modifier.fillMaxWidth().padding(bottom = 16.dp).clip(shape).background(palette.surfaceContainerLow)
        .border(1.dp, palette.outlineVariant, shape).padding(horizontal = 14.dp, vertical = 10.dp)) {
        if (title != null) {
            Text(title, fontWeight = FontWeight.SemiBold, fontSize = (size * 0.95f).sp, color = palette.onSurface)
            if (rows.isNotEmpty()) HorizontalDivider(Modifier.padding(vertical = 8.dp), color = palette.outlineVariant)
        }
        rows.forEach { property ->
            Row(Modifier.fillMaxWidth().padding(vertical = 3.dp), verticalAlignment = Alignment.Top) {
                Text(property.key.toUpperCase(LocaleList.current), Modifier.widthIn(min = 64.dp, max = 120.dp).padding(top = 3.dp, end = 12.dp),
                    style = MaterialTheme.typography.labelSmall, color = palette.onSurfaceVariant)
                if (property.list) FlowRow(horizontalArrangement = Arrangement.spacedBy(6.dp), verticalArrangement = Arrangement.spacedBy(4.dp)) {
                    property.values.forEach { value ->
                        Text(value, Modifier.clip(RoundedCornerShape(50)).background(palette.secondaryContainer).padding(horizontal = 10.dp, vertical = 2.dp),
                            style = MaterialTheme.typography.labelMedium, color = palette.onSecondaryContainer)
                    }
                } else Text(property.values.joinToString(", "), style = MaterialTheme.typography.bodyMedium, color = palette.onSurface)
            }
        }
    }
}
