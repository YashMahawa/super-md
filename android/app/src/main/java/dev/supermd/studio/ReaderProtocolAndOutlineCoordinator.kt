package dev.supermd.studio

import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import org.json.JSONArray

internal class ReaderProtocolAndOutlineCoordinator(
    private val readState: () -> StudioState,
    private val changeState: ((StudioState) -> StudioState) -> Unit,
    private val editNote: (String, String) -> Unit,
) {
    private val outlineMutable = MutableStateFlow<List<OutlineHeading>>(emptyList())
    val headings: StateFlow<List<OutlineHeading>> = outlineMutable.asStateFlow()
    private val imageMutable = MutableStateFlow(false)
    val imageOverlay: StateFlow<Boolean> = imageMutable.asStateFlow()
    @Volatile var lastOutlineNoteId: String = ""
        private set

    fun setImageOverlay(visible: Boolean) {
        imageMutable.value = visible
    }

    fun outline(id: String, entries: JSONArray, autoTitle: Boolean = true) {
        if (id != readState().active.id) return
        val parsed = (0 until minOf(entries.length(), 2000)).map { index ->
            val entry = entries.getJSONObject(index)
            OutlineHeading(
                entry.getString("id"),
                entry.getString("title"),
                entry.getInt("level").coerceIn(1, 6),
                entry.getInt("offset").coerceAtLeast(0),
            )
        }
        if (id != readState().active.id) return
        outlineMutable.value = parsed
        lastOutlineNoteId = id
        val note = readState().tabs.firstOrNull { it.id == id } ?: return
        if (autoTitle && note.uri == null && note.name.startsWith("Untitled") && parsed.isNotEmpty()) {
            val title = parsed.first().title.filter { it.code >= 32 && it !in "/\\:*?\"<>|" }.trim().trim('.').take(120)
            if (title.isNotEmpty()) {
                changeState { s ->
                    s.copy(
                        tabs = s.tabs.map {
                            if (it.id == id && it.uri == null && it.name.startsWith("Untitled")) {
                                it.copy(name = title + if (it.portable) ".reze" else ".md")
                            } else it
                        },
                    )
                }
            }
        }
    }

    /** An edit from a native editor; it is already the note's current text. */
    fun readerEdit(id: String, content: String) {
        if (readState().tabs.none { it.id == id }) return
        editNote(id, content)
    }
}
