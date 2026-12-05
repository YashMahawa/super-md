package dev.supermd.studio

import org.json.JSONArray
import org.json.JSONObject

/** One heading in a note's Markdown source; [offset] is its first character (UTF-16). */
internal data class SourceHeading(val title: String, val level: Int, val offset: Int)

private val atxHeading = Regex("""^ {0,3}(#{1,6})(?:[ \t]+(.*?))?(?:[ \t]+#+)?[ \t]*$""")
private val setextUnderline = Regex("""^ {0,3}(=+|-+)[ \t]*$""")
private val fence = Regex("""^ {0,3}(`{3,}|~{3,})""")
private val inlineLink = Regex("""!?\[([^\]]*)]\([^)]*\)""")
private val emphasis = Regex("""(\*\*|__|~~|`)""")

/**
 * The headings of [markdown] for the outline in Live and Source, which edit
 * the source itself: ATX (`# Title`) and setext (`Title` over `===`/`---`)
 * headings outside fenced code and front matter. Linear in the note's size.
 */
internal fun sourceHeadings(markdown: String, limit: Int = 2000): List<SourceHeading> {
    val out = ArrayList<SourceHeading>()
    var fenceMarker: String? = null
    var lineStart = 0
    var previous: Pair<String, Int>? = null
    var index = 0
    var inFrontMatter = markdown.startsWith("---\n") || markdown.startsWith("---\r\n")
    while (lineStart <= markdown.length && out.size < limit) {
        val end = markdown.indexOf('\n', lineStart).let { if (it < 0) markdown.length else it }
        val line = markdown.substring(lineStart, end).trimEnd('\r')
        val open = fenceMarker
        when {
            inFrontMatter -> { if (index > 0 && (line == "---" || line == "...")) inFrontMatter = false; previous = null }
            open != null -> { if (line.trimStart().startsWith(open) && line.trim().all { it == open[0] }) fenceMarker = null; previous = null }
            fence.containsMatchIn(line) -> { fenceMarker = fence.find(line)!!.groupValues[1]; previous = null }
            else -> {
                val atx = atxHeading.matchEntire(line)
                val underline = setextUnderline.matchEntire(line)
                val prior = previous
                if (atx != null) {
                    out += SourceHeading(cleanHeading(atx.groupValues[2]), atx.groupValues[1].length, lineStart)
                    previous = null
                } else if (underline != null && prior != null) {
                    out += SourceHeading(cleanHeading(prior.first), if (underline.groupValues[1][0] == '=') 1 else 2, prior.second)
                    previous = null
                } else {
                    previous = if (line.isBlank() || line.startsWith("    ") || line.trimStart().let { it.startsWith(">") || it.startsWith("|") }) null
                        else line to lineStart
                }
            }
        }
        index++
        lineStart = end + 1
    }
    return out.filter { it.title.isNotEmpty() }
}

private fun cleanHeading(raw: String): String =
    raw.replace(inlineLink) { it.groupValues[1] }.replace(emphasis, "").trim()

/** The outline payload the workspace keeps, as Read reports it. */
internal fun sourceOutlineJson(headings: List<SourceHeading>): JSONArray = JSONArray(headings.map {
    JSONObject().put("id", "source:${it.offset}").put("title", it.title).put("level", it.level).put("offset", it.offset)
})

/** Where a link fragment points in the source: a `^block` id or a heading (by slug or title). */
internal fun sourceAnchorOffset(markdown: String, fragment: String): Int? {
    val wanted = fragment.trim()
    if (wanted.isEmpty()) return null
    if (wanted.startsWith("^")) return MarkdownEditing.blockOffset(markdown, wanted.removePrefix("^"))
    val slug = anchorSlug(wanted)
    return sourceHeadings(markdown).firstOrNull { it.title.equals(wanted, ignoreCase = true) || anchorSlug(it.title) == slug }?.offset
}

/** GitHub-style heading slug: lower case, punctuation dropped, spaces as hyphens. */
internal fun anchorSlug(title: String): String =
    title.trim().lowercase(java.util.Locale.ROOT).filter { it.isLetterOrDigit() || it == ' ' || it == '-' || it == '_' }.replace(' ', '-')
