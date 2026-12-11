package dev.supermd.studio

import org.json.JSONArray
import org.json.JSONObject

/** A replacement of [start]..[end] with [text], selecting [select] afterwards (UTF-16 offsets). */
internal data class TextEdit(val start: Int, val end: Int, val text: String, val selectStart: Int, val selectEnd: Int)

/**
 * The shared core's editing transforms (smd_document::editing), as GTK uses
 * them: list continuation, inline toggles, pairing, paste conversion,
 * YouTube cards, note keys and fuzzy matching. Each call is one small JSON
 * round trip through JNI; any failure falls back to the plain behaviour.
 */
internal object MarkdownEditing {
    private val HANGING = Regex("""^[ \t]*(?:(?:>[ \t]?)|(?:[-*+][ \t]+(?:\[[ xX]\][ \t]+)?)|(?:\d{1,9}[.)][ \t]+))*""")

    /**
     * How many characters at the start of the line [start]..[end] wrapped
     * lines should hang under: its indent, quote marks, list marker and task
     * box. 0 when the line has none, or is only that prefix.
     */
    fun hangingPrefix(text: CharSequence, start: Int, end: Int): Int {
        if (end <= start) return 0
        val line = text.subSequence(start, minOf(end, start + 200)).toString()
        val match = HANGING.find(line)?.value?.length ?: 0
        return if (match in 1 until line.length) match else 0
    }

    private fun call(request: JSONObject): Any? = runCatching {
        val reply = NativeRender.edit(request.toString())
        if (reply == "null" || reply.isEmpty()) null else JSONArray("[$reply]").get(0).takeIf { it != JSONObject.NULL }
    }.getOrNull()

    private fun request(op: String, vararg fields: Pair<String, Any?>) = JSONObject().put("op", op).apply { fields.forEach { (k, v) -> put(k, v ?: JSONObject.NULL) } }

    private fun edit(value: Any?): TextEdit? = (value as? JSONObject)?.let {
        val select = it.getJSONArray("select")
        TextEdit(it.getInt("start"), it.getInt("end"), it.getString("text"), select.getInt(0), select.getInt(1))
    }

    sealed interface Enter {
        data class Insert(val text: String) : Enter
        data class Replace(val length: Int, val with: String) : Enter
    }

    fun enter(line: String, caret: Int): Enter? = (call(request("enter", "line" to line, "caret" to caret)) as? JSONObject)?.let {
        if (it.has("insert")) Enter.Insert(it.getString("insert")) else Enter.Replace(it.getInt("replace"), it.getString("with"))
    }

    /** UTF-16 units before the caret that Backspace removes with a list marker. */
    fun backspace(line: String, caret: Int): Int? = (call(request("backspace", "line" to line, "caret" to caret)) as? Number)?.toInt()

    fun indent(line: String, outdent: Boolean): Pair<Int, String>? =
        (call(request("indent", "line" to line, "outdent" to outdent)) as? JSONObject)?.let { it.getInt("width") to it.getString("indent") }

    fun listed(line: String): Boolean = call(request("listed", "line" to line)) == true

    fun toggle(text: String, start: Int, end: Int, marker: String): TextEdit? =
        edit(call(request("toggle", "text" to text, "start" to start, "end" to end, "marker" to marker)))

    fun link(text: String, start: Int, end: Int): TextEdit? = edit(call(request("link", "text" to text, "start" to start, "end" to end)))

    fun heading(line: String, level: Int): String? = call(request("heading", "line" to line, "level" to level)) as? String

    fun task(line: String): String? = call(request("task", "line" to line)) as? String

    /** An auto-pair edit around the caret, in UTF-16 units: see smd_document::editing::type_pair. */
    data class PairEdit(val deleteBefore: Int, val deleteAfter: Int, val insert: String, val caret: Int)

    /** What typing [typed] between [before] (the note up to the caret) and [after] (to the next line's end) replaces. */
    fun typePair(typed: Char, before: String, after: String): PairEdit? = (call(request("typePair", "typed" to typed.toString(),
        "before" to before, "after" to after)) as? JSONObject)?.let {
        PairEdit(it.getInt("deleteBefore"), it.getInt("deleteAfter"), it.getString("insert"), it.getInt("caret"))
    }

    /** Units before and after the caret a Backspace in an empty pair removes (`(|)`, `**|**`). */
    fun backspacePair(before: String, after: String): Pair<Int, Int>? =
        (call(request("backspacePair", "before" to before, "after" to after)) as? JSONArray)?.let { it.getInt(0) to it.getInt(1) }

    fun paste(clip: String, selection: String, before: String, cards: Boolean): String? =
        call(request("paste", "clip" to clip, "selection" to selection, "before" to before, "cards" to cards)) as? String

    fun inCode(before: String): Boolean = call(request("inCode", "before" to before)) == true

    fun htmlToMarkdown(html: String): String? = call(request("html", "html" to html)) as? String

    data class YouTube(val id: String, val start: Int?, val thumbnail: String, val markdown: String?)

    fun youtube(url: String, title: String = ""): YouTube? = (call(request("youtube", "url" to url, "title" to title)) as? JSONObject)?.let {
        YouTube(it.getString("id"), if (it.isNull("start")) null else it.getInt("start"), it.getString("thumbnail"), it.optString("markdown").takeIf { m -> m.isNotEmpty() })
    }

    fun youtubeThumbnailId(target: String): String? = call(request("youtubeThumbnail", "target" to target)) as? String

    fun isUrl(text: String): Boolean = call(request("isUrl", "text" to text)) == true

    fun noteKey(name: String): String = call(request("noteKey", "name" to name)) as? String ?: name.lowercase()

    /** Fuzzy scores for each candidate, null where it does not match. */
    fun fuzzy(query: String, candidates: List<String>): List<Int?> {
        val reply = call(request("fuzzy", "query" to query, "candidates" to JSONArray(candidates))) as? JSONArray ?: return candidates.map { null }
        return List(candidates.size) { if (reply.isNull(it)) null else reply.getInt(it) }
    }

    fun blockOffset(text: String, id: String): Int? = (call(request("blockOffset", "text" to text, "id" to id)) as? Number)?.toInt()

    fun assetName(stem: String, stamp: String, extension: String): String =
        call(request("assetName", "stem" to stem, "stamp" to stamp, "extension" to extension)) as? String ?: "$stem-$stamp.$extension"

    fun repairPaste(text: String, before: String): String = call(request("repairPaste", "text" to text, "before" to before)) as? String ?: text
}
