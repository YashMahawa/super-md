package dev.supermd.studio

import dev.agichaos.reze.R

import androidx.annotation.StringRes
import androidx.compose.animation.AnimatedVisibility
import androidx.compose.animation.fadeIn
import androidx.compose.animation.fadeOut
import androidx.compose.animation.core.tween
import androidx.compose.animation.slideInVertically
import androidx.compose.animation.slideOutVertically
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.rounded.FormatListBulleted
import androidx.compose.material.icons.automirrored.rounded.Notes
import androidx.compose.material.icons.rounded.AccountTree
import androidx.compose.material.icons.rounded.Add
import androidx.compose.material.icons.rounded.CheckBox
import androidx.compose.material.icons.rounded.Code
import androidx.compose.material.icons.rounded.FormatListNumbered
import androidx.compose.material.icons.rounded.FormatQuote
import androidx.compose.material.icons.rounded.Functions
import androidx.compose.material.icons.rounded.HorizontalRule
import androidx.compose.material.icons.rounded.Image
import androidx.compose.material.icons.rounded.Info
import androidx.compose.material.icons.rounded.Link
import androidx.compose.material.icons.rounded.TableChart
import androidx.compose.material.icons.rounded.Title
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.focus.focusProperties
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import java.util.Locale

/** A `/` command or `[[` link menu, opened at [anchor] (just after the trigger). */
internal data class EditorMenuRequest(val kind: String, val anchor: Int)

/** One `/` command: [insert] replaces `/query`; the caret lands [caretBack] characters before its end. */
internal data class SlashCommand(val id: String, @StringRes val label: Int, val icon: ImageVector, val insert: String, val caretBack: Int = 0, val level: Int = 0)

internal val SLASH_COMMANDS = listOf(
    SlashCommand("h1", R.string.slash_heading, Icons.Rounded.Title, "# ", level = 1),
    SlashCommand("h2", R.string.slash_heading, Icons.Rounded.Title, "## ", level = 2),
    SlashCommand("h3", R.string.slash_heading, Icons.Rounded.Title, "### ", level = 3),
    SlashCommand("bullets", R.string.slash_bullets, Icons.AutoMirrored.Rounded.FormatListBulleted, "- "),
    SlashCommand("numbers", R.string.slash_numbers, Icons.Rounded.FormatListNumbered, "1. "),
    SlashCommand("tasks", R.string.slash_tasks, Icons.Rounded.CheckBox, "- [ ] "),
    SlashCommand("quote", R.string.slash_quote, Icons.Rounded.FormatQuote, "> "),
    SlashCommand("callout", R.string.slash_callout, Icons.Rounded.Info, "> [!note]\n> ", 0),
    SlashCommand("code", R.string.slash_code, Icons.Rounded.Code, "```\n\n```", 4),
    SlashCommand("maths", R.string.slash_maths, Icons.Rounded.Functions, "$$\n\n$$", 3),
    SlashCommand("table", R.string.slash_table, Icons.Rounded.TableChart, "| Column | Column |\n| --- | --- |\n|  |  |", 5),
    SlashCommand("diagram", R.string.slash_diagram, Icons.Rounded.AccountTree, "```mermaid\nflowchart LR\n  A --> B\n```", 4),
    SlashCommand("divider", R.string.slash_divider, Icons.Rounded.HorizontalRule, "---\n"),
    SlashCommand("wikilink", R.string.slash_wikilink, Icons.Rounded.Link, "[[]]", 2),
    SlashCommand("picture", R.string.slash_picture, Icons.Rounded.Image, ""),
)

/** Commands whose id or shown label starts with (then contains) [query]. */
internal fun slashMatches(query: String, label: (SlashCommand) -> String): List<SlashCommand> {
    val q = query.trim().lowercase(Locale.ROOT)
    if (q.isEmpty()) return SLASH_COMMANDS
    val scored = SLASH_COMMANDS.mapNotNull { command ->
        val name = label(command).lowercase(Locale.ROOT)
        when {
            command.id.startsWith(q) || name.startsWith(q) -> 0 to command
            name.split(' ').any { it.startsWith(q) } -> 1 to command
            command.id.contains(q) || name.contains(q) -> 2 to command
            else -> null
        }
    }
    return scored.sortedBy { it.first }.map { it.second }
}

/**
 * The text typed after a menu's trigger, or null when the menu should close
 * (the caret left it, or the query cannot be a command or note name).
 */
internal fun editorMenuQuery(text: CharSequence, request: EditorMenuRequest, caret: Int): String? {
    val anchor = request.anchor
    if (anchor < 0 || anchor > text.length || caret < anchor || caret - anchor > 80) return null
    val query = text.subSequence(anchor, caret).toString()
    return when (request.kind) {
        "slash" -> query.takeIf { anchor > 0 && text[anchor - 1] == '/' && query.none { it.isWhitespace() } && query.length <= 24 }
        else -> query.takeIf { anchor >= 2 && text.substring(anchor - 2, anchor) == "[[" && '\n' !in query && '[' !in query && ']' !in query }
    }
}

/** A suggestion row in the floating menu. */
internal data class EditorSuggestion(val key: String, val title: String, val detail: String?, val icon: ImageVector)

/** Ranks note names for `[[query`, best first. */
internal fun wikilinkSuggestions(query: String, notes: List<Pair<String, String>>, score: (String, List<String>) -> List<Int?>, limit: Int = 8): List<Pair<String, String>> {
    val unique = notes.distinctBy { it.first.lowercase(Locale.ROOT) }
    if (query.isBlank()) return unique.take(limit)
    val scores = score(query, unique.map { it.first })
    return unique.indices.filter { scores.getOrNull(it) != null }.sortedByDescending { scores[it]!! }.take(limit).map { unique[it] }
}

/** The floating, frosted suggestion card above the keyboard. */
@Composable
internal fun EditorSuggestionMenu(visible: Boolean, items: List<EditorSuggestion>, motion: Boolean, onPick: (EditorSuggestion) -> Unit, modifier: Modifier = Modifier) {
    val palette = MaterialTheme.colorScheme
    val label = stringResource(R.string.editor_suggestions)
    AnimatedVisibility(visible && items.isNotEmpty(), modifier,
        enter = fadeIn(tween(if (motion) 120 else 0)) + slideInVertically(tween(if (motion) 160 else 0)) { it / 4 },
        exit = fadeOut(tween(if (motion) 100 else 0)) + slideOutVertically(tween(if (motion) 120 else 0)) { it / 4 }) {
        Surface(Modifier.padding(horizontal = 12.dp, vertical = 8.dp).widthIn(max = 520.dp).fillMaxWidth()
            .focusProperties { canFocus = false }.semantics { contentDescription = label }.testTag("editorSuggestions"),
            shape = RoundedCornerShape(24.dp), color = palette.surfaceContainerHigh.copy(alpha = 0.97f), contentColor = palette.onSurface,
            tonalElevation = 4.dp, shadowElevation = 10.dp) {
            LazyColumn(Modifier.heightIn(max = 280.dp).padding(vertical = 6.dp)) {
                items(items, key = { it.key }) { item ->
                    Row(Modifier.fillMaxWidth().heightIn(min = 48.dp).focusProperties { canFocus = false }.clickable { onPick(item) }
                        .padding(horizontal = 16.dp, vertical = 8.dp), verticalAlignment = Alignment.CenterVertically,
                        horizontalArrangement = Arrangement.spacedBy(14.dp)) {
                        Icon(item.icon, null, Modifier.size(20.dp), tint = palette.primary)
                        Column(Modifier.weight(1f)) {
                            Text(item.title, style = MaterialTheme.typography.bodyLarge, maxLines = 1, overflow = TextOverflow.Ellipsis)
                            item.detail?.let { Text(it, style = MaterialTheme.typography.bodySmall, color = palette.onSurfaceVariant, maxLines = 1, overflow = TextOverflow.Ellipsis) }
                        }
                    }
                }
            }
        }
    }
}

internal val WIKILINK_NOTE_ICON: ImageVector get() = Icons.AutoMirrored.Rounded.Notes
internal val WIKILINK_CREATE_ICON: ImageVector get() = Icons.Rounded.Add
