package dev.supermd.studio

import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue

/** Find options shared by Read, Live and Source, as on the desktop apps. */
internal object FindOptions {
    var matchCase by mutableStateOf(false)
    var wholeWord by mutableStateOf(false)
    var regex by mutableStateOf(false)
}

/**
 * The pattern for [query] under the find options, or null when it cannot
 * match (empty, or an unfinished regular expression while typing).
 */
internal fun findPattern(
    query: String,
    matchCase: Boolean = FindOptions.matchCase,
    wholeWord: Boolean = FindOptions.wholeWord,
    regex: Boolean = FindOptions.regex,
): Regex? {
    if (query.isEmpty()) return null
    var pattern = if (regex) query else Regex.escape(query)
    if (wholeWord) pattern = "(?<![\\p{L}\\p{N}_])(?:$pattern)(?![\\p{L}\\p{N}_])"
    val options = if (matchCase) emptySet() else setOf(RegexOption.IGNORE_CASE)
    return runCatching { Regex(pattern, options) }.getOrNull()
}

/** Every match of [pattern] in [text] (empty matches skipped), at most [limit]. */
internal fun findMatches(text: CharSequence, pattern: Regex?, limit: Int = 10_000): List<IntRange> {
    if (pattern == null) return emptyList()
    return pattern.findAll(text).filter { it.range.last >= it.range.first }.take(limit).map { it.range }.toList()
}

/** What a match becomes: [replacement] as typed, or with $1 groups when finding by regex. */
internal fun replacementFor(matched: String, pattern: Regex, replacement: String, regex: Boolean = FindOptions.regex): String =
    if (regex) runCatching { pattern.replaceFirst(matched, replacement) }.getOrDefault(replacement) else replacement
