package dev.supermd.studio

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.LazyListState
import androidx.compose.foundation.lazy.itemsIndexed
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.selection.SelectionContainer
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.produceState
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.text.LinkAnnotation
import androidx.compose.ui.text.SpanStyle
import androidx.compose.ui.text.TextLinkStyles
import androidx.compose.ui.text.buildAnnotatedString
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontStyle
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextDecoration
import androidx.compose.ui.text.withStyle
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext
import org.json.JSONArray
import org.json.JSONObject
import java.text.Normalizer
import java.util.Locale

internal data class NativeReadRun(val text: String, val kind: String, val marks: Int, val target: String?)
internal data class NativeReadBlock(
    val kind: String,
    val level: Int,
    val quoteDepth: Int,
    val listDepth: Int,
    val runs: List<NativeReadRun>,
) {
    val plainText get() = runs.joinToString(separator = "") { it.text }
}

internal fun decodeNativeDocument(payload: String): List<NativeReadBlock> {
    val blocks = JSONArray(payload)
    return List(blocks.length()) { index ->
        val block = blocks.getJSONObject(index)
        val runs = block.getJSONArray("runs")
        NativeReadBlock(block.getString("kind"), block.getInt("level"), block.getInt("quoteDepth"), block.getInt("listDepth"),
            List(runs.length()) { runIndex ->
                val run = runs.getJSONObject(runIndex)
                NativeReadRun(run.getString("text"), run.getString("kind"), run.getInt("marks"),
                    if (run.has("target")) run.getString("target") else null)
            })
    }
}

private val needsRichReader = Regex("""[\$<>]|!\[|\[\[|%%|==|:::|^[ \t]*(?:`{3,}|~{3,})[ \t]*(?:mermaid|vega|chart|python)\b""",
    setOf(RegexOption.MULTILINE, RegexOption.IGNORE_CASE))
private val headingPunctuation = Regex("""[^\p{L}\p{N}_\s-]""")
private val headingSpacing = Regex("""\s+""")

private fun nativeHeadingSlug(title: String): String =
    Normalizer.normalize(title, Normalizer.Form.NFKC).lowercase(Locale.ROOT)
        .replace(headingPunctuation, "").trim().replace(headingSpacing, "-")

internal fun canOpenNativeAndroidRead(note: Note): Boolean =
    note.id.isNotEmpty() && !note.portable && note.content.length <= 240_000 &&
        !needsRichReader.containsMatchIn(note.content)

@Composable
internal fun NativeDocumentRead(
    note: Note,
    chromeHeight: Dp,
    size: Float,
    lineHeight: Float,
    query: String,
    searchRequest: Int,
    searchDirection: Int,
    jump: Int?,
    anchor: String?,
    onJumped: () -> Unit,
    onOutline: (JSONArray) -> Unit,
    onLink: (String) -> Unit,
) {
    val result by produceState<Result<List<NativeReadBlock>>?>(null, note.id, note.content) {
        value = null
        value = withContext(Dispatchers.Default) {
            try {
                Result.success(decodeNativeDocument(PdfEngine.documentPresentation(note.content)))
            } catch (error: CancellationException) {
                throw error
            } catch (error: Exception) {
                Result.failure(error)
            } catch (error: LinkageError) {
                Result.failure(error)
            }
        }
    }
    val blocks = result?.getOrNull()
    if (blocks == null) {
        Box(Modifier.fillMaxSize().padding(top = chromeHeight), contentAlignment = Alignment.Center) {
            if (result == null) androidx.compose.material3.CircularProgressIndicator()
            else Text("Could not open this note in the native reader.")
        }
        return
    }
    val list: LazyListState = rememberLazyListState()
    LaunchedEffect(blocks) {
        onOutline(JSONArray().apply {
            blocks.forEachIndexed { index, block ->
                if (block.kind == "heading") put(JSONObject()
                    .put("id", "native:$index").put("title", block.plainText)
                    .put("level", block.level).put("offset", index))
            }
        })
    }
    LaunchedEffect(jump, anchor, blocks) {
        if (jump == null && anchor == null) return@LaunchedEffect
        val resolved = jump ?: blocks.indexOfFirst {
            it.kind == "heading" && nativeHeadingSlug(it.plainText) == nativeHeadingSlug(anchor.orEmpty())
        }
        if (resolved in blocks.indices) list.scrollToItem(resolved)
        onJumped()
    }
    LaunchedEffect(searchRequest, query, blocks) {
        if (query.isNotBlank() && blocks.isNotEmpty()) {
            val direction = searchDirection
            val start = if (searchRequest == 0) 0 else list.firstVisibleItemIndex + direction
            val offset = blocks.indices.firstOrNull { step ->
                blocks[Math.floorMod(start + step * direction, blocks.size)].plainText.contains(query, ignoreCase = true)
            }
            if (offset != null) list.scrollToItem(Math.floorMod(start + offset * direction, blocks.size))
        }
    }
    val palette = MaterialTheme.colorScheme
    val openLink by rememberUpdatedState(onLink)
    SelectionContainer {
        LazyColumn(
            state = list,
            modifier = Modifier.fillMaxSize().background(palette.surface),
            contentPadding = PaddingValues(start = 20.dp, end = 20.dp, top = chromeHeight + 18.dp, bottom = 52.dp),
        ) {
            itemsIndexed(blocks) { _, block ->
                if (block.kind == "rule") {
                    HorizontalDivider(Modifier.padding(vertical = 12.dp))
                } else {
                    val heading = block.kind == "heading"
                    val code = block.kind == "code"
                    val rendered = remember(block, palette.primary) {
                        buildAnnotatedString {
                            block.runs.forEach { run ->
                                val style = SpanStyle(
                                    fontWeight = FontWeight.Bold.takeIf { run.marks and 1 != 0 },
                                    fontStyle = FontStyle.Italic.takeIf { run.marks and 2 != 0 },
                                    textDecoration = TextDecoration.LineThrough.takeIf { run.marks and 4 != 0 },
                                    fontFamily = FontFamily.Monospace.takeIf { run.kind == "code" },
                                )
                                withStyle(style) {
                                    if (run.target != null && run.kind == "text") {
                                        pushLink(LinkAnnotation.Clickable(run.target, TextLinkStyles(style = SpanStyle(
                                            color = palette.primary, textDecoration = TextDecoration.Underline,
                                        ))) { openLink(run.target) })
                                        append(run.text)
                                        pop()
                                    } else append(run.text)
                                }
                            }
                        }
                    }
                    val fontSize = if (heading) size * (1.5f - (block.level - 1) * 0.08f) else size
                    val surface = if (code || block.quoteDepth > 0) Modifier.background(palette.surfaceContainer, RoundedCornerShape(16.dp)) else Modifier
                    Text(
                        rendered,
                        modifier = Modifier.fillMaxWidth().padding(
                            start = (block.listDepth.coerceAtMost(6) * 10).dp,
                            top = if (heading) 12.dp else 2.dp, bottom = 10.dp,
                        ).then(surface).padding(if (code || block.quoteDepth > 0) 12.dp else 0.dp),
                        fontSize = fontSize.sp,
                        lineHeight = (fontSize * if (heading) 1.25f else lineHeight).sp,
                        fontWeight = if (heading) FontWeight.Bold else FontWeight.Normal,
                        fontFamily = if (code) FontFamily.Monospace else null,
                    )
                }
            }
        }
    }
}

@Composable
internal fun NativeReadFindDialog(query: String, onQuery: (String) -> Unit, onFind: () -> Unit, onDismiss: () -> Unit) {
    AlertDialog(
        onDismissRequest = onDismiss,
        title = { Text("Find in note") },
        text = { OutlinedTextField(query, onQuery, singleLine = true, label = { Text("Search text") }) },
        confirmButton = { TextButton(onClick = onFind, enabled = query.isNotBlank()) { Text("Find next") } },
        dismissButton = { TextButton(onClick = onDismiss) { Text("Close") } },
    )
}
