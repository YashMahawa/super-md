@file:OptIn(androidx.compose.material3.ExperimentalMaterial3Api::class)
package dev.supermd.studio

import dev.agichaos.reze.R

import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material3.ListItem
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.ModalBottomSheet
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.SheetValue
import androidx.compose.material3.Text
import androidx.compose.material3.rememberBottomSheetState
import androidx.compose.foundation.clickable
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.produceState
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.unit.dp
import java.util.Locale
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext

internal data class PaletteEntry(val id: String, val title: String, val detail: String? = null, val run: () -> Unit)

internal fun paletteMatch(query: String, title: String, detail: String?): Int? =
    paletteMatch(query.lowercase(Locale.ROOT).split(Regex("\\s+")).filter(String::isNotEmpty), title, detail)

private fun paletteMatch(tokens: List<String>, title: String, detail: String?): Int? {
    val name = title.lowercase(Locale.ROOT)
    val text = "$name ${detail.orEmpty().lowercase(Locale.ROOT)}"
    var score = 0
    for (token in tokens) {
        val exact = text.indexOf(token)
        if (exact >= 0) {
            score += if (name.startsWith(token)) 100 else 70 - exact.coerceAtMost(30)
            continue
        }
        var previous = -1
        for (letter in token) {
            previous = text.indexOf(letter, previous + 1)
            if (previous < 0) return null
        }
        score += (25 - previous).coerceAtLeast(1)
    }
    return score
}

@Composable
internal fun CommandPalette(entries: List<PaletteEntry>, onDismiss: () -> Unit) {
    var query by remember { mutableStateOf("") }
    val focus = remember { FocusRequester() }
    val results by produceState(entries.take(100), entries, query) {
        value = if (query.isBlank()) entries.take(100) else withContext(Dispatchers.Default) {
            val tokens = query.lowercase(Locale.ROOT).split(Regex("\\s+")).filter(String::isNotEmpty)
            entries.mapNotNull { entry -> paletteMatch(tokens, entry.title, entry.detail)?.let { it to entry } }
                .sortedByDescending { it.first }.take(100).map { it.second }
        }
    }
    fun run(entry: PaletteEntry) {
        onDismiss()
        entry.run()
    }
    ModalBottomSheet(onDismissRequest = onDismiss,
        sheetState = rememberBottomSheetState(initialValue = SheetValue.Hidden,
            enabledValues = setOf(SheetValue.Hidden, SheetValue.Expanded))) {
        Column(Modifier.fillMaxWidth().padding(horizontal = 16.dp)) {
            OutlinedTextField(query, { query = it }, label = { Text(stringResource(R.string.command_palette_search)) },
                modifier = Modifier.fillMaxWidth().focusRequester(focus), singleLine = true,
                keyboardOptions = KeyboardOptions(imeAction = ImeAction.Search),
                keyboardActions = KeyboardActions(onSearch = { results.firstOrNull()?.let(::run) }))
            LaunchedEffect(Unit) { focus.requestFocus() }
            LazyColumn(Modifier.fillMaxWidth().heightIn(max = 420.dp).padding(vertical = 8.dp)) {
                items(results, key = { it.id }) { entry ->
                    ListItem(supportingContent = entry.detail?.let { detail -> { Text(detail) } },
                        modifier = Modifier.clickable { run(entry) }) { Text(entry.title) }
                }
                if (results.isEmpty()) item {
                    Text(stringResource(R.string.command_palette_empty), Modifier.padding(16.dp),
                        color = MaterialTheme.colorScheme.onSurfaceVariant)
                }
            }
        }
    }
}
