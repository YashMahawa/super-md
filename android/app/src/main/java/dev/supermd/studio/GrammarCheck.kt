package dev.supermd.studio

/**
 * Offline grammar hints, the same rules as the desktop editors: a word
 * typed twice ("the the") and "a"/"an" against the next word's sound.
 * Code, maths, links, HTML and front matter are left alone.
 */
internal object GrammarCheck {
    /** A flagged span and the text that would fix it. */
    data class Issue(val start: Int, val end: Int, val fix: String)

    private val word = Regex("\\p{L}[\\p{L}\\p{M}'’]*")
    private val skipped = Regex(
        "`[^`\\n]+`|\\$\\$[\\s\\S]+?\\$\\$|\\$[^$\\n]+\\$|\\\\\\([\\s\\S]+?\\\\\\)|\\\\\\[[\\s\\S]+?\\\\]|]\\([^)\\s]*\\)|<[^>\\n]+>|https?://\\S+|\\[\\[[^\\]]*]]|!\\[[^\\]]*]"
    )

    /** Whether the note is written in English: its front matter `lang:`, else the device's language. */
    fun english(text: CharSequence, deviceLanguage: String = java.util.Locale.getDefault().language): Boolean {
        val front = if (text.startsWith("---\n")) text.substring(4, text.indexOf("\n---", 4).let { if (it < 0) minOf(text.length, 4_000) else it }) else ""
        val declared = front.lineSequence()
            .firstNotNullOfOrNull { line -> line.removePrefix("lang:").takeIf { it != line } ?: line.removePrefix("language:").takeIf { it != line } }
            ?.trim()?.trim('[', ']')?.split(',')?.map { it.trim().trim('"', '\'') }?.filter { it.isNotEmpty() }
            .orEmpty()
        return (declared.ifEmpty { listOf(deviceLanguage) }).any { it.lowercase().startsWith("en") }
    }

    /** Ranges (UTF-16 offsets) that are not prose. */
    private fun protectedRanges(text: CharSequence): List<IntRange> {
        val ranges = ArrayList<IntRange>()
        var offset = 0
        var fence = -1
        var front = false
        var first = true
        for (line in text.split('\n')) {
            val trimmed = line.trim()
            val end = offset + line.length + 1
            if (first && trimmed == "---") front = true
            if (front) {
                ranges += offset until end
                if (!first && (trimmed == "---" || trimmed == "...")) front = false
            } else if (trimmed.startsWith("```") || trimmed.startsWith("~~~")) {
                if (fence < 0) fence = offset else { ranges += fence until end; fence = -1 }
            }
            first = false
            offset = end
        }
        if (fence >= 0) ranges += fence until text.length
        skipped.findAll(text).forEach { ranges += it.range }
        return ranges.sortedBy { it.first }
    }

    fun issues(text: CharSequence): List<Issue> {
        val found = ArrayList<Issue>()
        val skip = protectedRanges(text)
        var skipAt = 0
        var previous: MatchResult? = null
        for (match in word.findAll(text)) {
            while (skipAt < skip.size && skip[skipAt].last < match.range.first) skipAt++
            if (skipAt < skip.size && skip[skipAt].first <= match.range.first) { previous = null; continue }
            val token = match.value.trimEnd('\'', '’')
            val last = previous
            previous = match
            if (last == null || token.length < 2) continue
            val gap = text.subSequence(last.range.last + 1, match.range.first)
            if (gap.isEmpty() || !gap.all { it == ' ' || it == '\t' }) continue
            val before = last.value.trimEnd('\'', '’')
            if (before.equals(token, ignoreCase = true)) {
                found += Issue(last.range.first, match.range.first + token.length, before)
                continue
            }
            val article = before.lowercase()
            if (article != "a" && article != "an") continue
            val lower = token.lowercase()
            fun starts(vararg prefixes: String) = prefixes.any { lower.startsWith(it) }
            val vowelSound = if (lower[0] in "aeiou") !starts("one", "once", "uni", "use", "usu", "uti", "eu", "ewe", "ubiq", "uran", "uro")
            else starts("hour", "honest", "honor", "honour", "heir")
            if ((article == "a") == vowelSound) {
                val fix = if (article == "a") "an" else "a"
                found += Issue(last.range.first, last.range.first + before.length, if (before[0].isUpperCase()) fix.replaceFirstChar { it.uppercase() } else fix)
            }
        }
        return found
    }
}
