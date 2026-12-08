package dev.supermd.studio

import dev.agichaos.reze.R

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.FilledTonalButton
import androidx.compose.material3.LinearProgressIndicator
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.ui.Modifier
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.paneTitle
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.window.Dialog

/** A long-pressed link's preview: the linked note's opening, or the section a fragment names. */
internal data class LinkPeek(
    val target: String,
    val title: String,
    /** The excerpt; null while it loads. */
    val excerpt: String?,
    val external: Boolean = false,
    val missing: Boolean = false,
)

private val wikiLink = Regex("""!?\[\[([^\[\]\n]+)]]""")
private val inlineLink = Regex("""!?\[[^\]\n]*]\(\s*<?([^)\s>]+)>?(?:\s+"[^"]*")?\s*\)""")
private val autoLink = Regex("""<((?:https?|mailto):[^>\s]+)>|\bhttps?://[^\s)<>\]]+""")

/**
 * The link target under [column] of a source [line]: `[[Note#Heading|alias]]`
 * gives `Note#Heading`, `[text](target)` its target, bare and `<>` URLs
 * themselves. Embeds (`![...]`) are pictures, not links.
 */
internal fun linkTargetAt(line: String, column: Int): String? {
    fun hit(match: MatchResult) = column >= match.range.first && column <= match.range.last + 1
    wikiLink.findAll(line).firstOrNull(::hit)?.let { match ->
        if (match.value.startsWith("!")) return null
        return match.groupValues[1].substringBefore('|').trim().takeIf { it.isNotEmpty() }
    }
    inlineLink.findAll(line).firstOrNull(::hit)?.let { match ->
        if (match.value.startsWith("!")) return null
        return match.groupValues[1].takeIf { it.isNotEmpty() }
    }
    return autoLink.findAll(line).firstOrNull(::hit)?.let { match -> match.groups[1]?.value ?: match.value }
}

/**
 * The opening of [markdown] for a preview card: from the heading or `^block`
 * that [fragment] names (to the next heading at the same level or above),
 * else from the top without front matter. At most [maxLines] and [maxChars].
 */
internal fun linkPeekExcerpt(markdown: String, fragment: String, maxLines: Int = 14, maxChars: Int = 900, anchor: (String, String) -> Int? = ::sourceAnchorOffset): String {
    var start = 0
    var level = 0
    if (fragment.isNotBlank()) {
        anchor(markdown, fragment)?.let { offset ->
            start = markdown.lastIndexOf('\n', (offset - 1).coerceAtLeast(0)).let { if (it < 0 || offset == 0) 0 else it + 1 }
            level = markdown.substring(start).takeWhile { it == '#' }.length.takeIf { it in 1..6 && markdown.getOrNull(start + it) == ' ' } ?: 0
        }
    } else if (markdown.startsWith("---\n") || markdown.startsWith("---\r\n")) {
        val end = Regex("""\r?\n(---|\.\.\.)\s*(\r?\n|$)""").find(markdown, 3)
        if (end != null) start = end.range.last + 1
    }
    val lines = markdown.substring(start.coerceAtMost(markdown.length)).lines()
    val out = ArrayList<String>()
    var chars = 0
    var fence = false
    for ((index, line) in lines.withIndex()) {
        if (line.trimStart().startsWith("```") || line.trimStart().startsWith("~~~")) fence = !fence
        if (index > 0 && level > 0 && !fence) {
            val hashes = line.takeWhile { it == '#' }.length
            if (hashes in 1..level && line.getOrNull(hashes) == ' ') break
        }
        if (out.isEmpty() && line.isBlank()) continue
        out += line
        chars += line.length + 1
        if (out.size >= maxLines || chars >= maxChars) break
    }
    while (out.isNotEmpty() && out.last().isBlank()) out.removeAt(out.lastIndex)
    val text = out.joinToString("\n")
    return if (text.length > maxChars) text.take(maxChars).trimEnd() + "…" else text
}

@Composable
internal fun LinkPeekCard(peek: LinkPeek, onOpen: () -> Unit, onDismiss: () -> Unit) {
    val title = stringResource(R.string.link_preview)
    Dialog(onDismissRequest = onDismiss) {
        Surface(
            Modifier.widthIn(max = 520.dp).fillMaxWidth().semantics { paneTitle = title },
            shape = RoundedCornerShape(28.dp),
            color = MaterialTheme.colorScheme.surfaceContainerHigh,
            tonalElevation = 6.dp,
        ) {
            Column(Modifier.padding(start = 24.dp, end = 24.dp, top = 22.dp, bottom = 14.dp)) {
                Text(peek.title, style = MaterialTheme.typography.titleLarge, maxLines = 2, overflow = TextOverflow.Ellipsis)
                if (peek.title != peek.target) Text(peek.target, style = MaterialTheme.typography.bodySmall,
                    color = MaterialTheme.colorScheme.onSurfaceVariant, maxLines = 1, overflow = TextOverflow.Ellipsis)
                when {
                    peek.excerpt == null -> LinearProgressIndicator(Modifier.fillMaxWidth().padding(vertical = 20.dp))
                    peek.missing -> Text(stringResource(R.string.link_preview_missing), Modifier.padding(top = 14.dp),
                        color = MaterialTheme.colorScheme.onSurfaceVariant)
                    peek.external -> Unit
                    peek.excerpt.isNotEmpty() -> ReadExcerpt(peek.excerpt,
                        Modifier.padding(top = 14.dp).heightIn(max = 340.dp).verticalScroll(rememberScrollState()))
                }
                Row(Modifier.fillMaxWidth().padding(top = 12.dp), horizontalArrangement = Arrangement.spacedBy(8.dp, androidx.compose.ui.Alignment.End)) {
                    TextButton(onClick = onDismiss) { Text(stringResource(R.string.close)) }
                    if (!peek.missing) FilledTonalButton(onClick = onOpen) {
                        Text(stringResource(if (peek.external) R.string.link_preview_open_browser else R.string.link_preview_open))
                    }
                }
            }
        }
    }
}
