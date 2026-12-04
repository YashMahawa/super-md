package dev.supermd.studio

/**
 * Points every image reference to [source] in [markdown] at [replacement]:
 * inline images `![alt](source "title")`, reference definitions
 * `[id]: source` and HTML `<img src="source">`. Other text, including a
 * link to the same file, is left alone.
 */
internal fun replaceImageSource(markdown: String, source: String, replacement: String): String {
    val quoted = Regex.escape(source)
    var out = Regex("""(!\[(?:[^\]\\]|\\.)*]\(\s*)(<?)$quoted(>?)(?=\s|\))""").replace(markdown) { match ->
        match.groupValues[1] + match.groupValues[2] + replacement + match.groupValues[3]
    }
    out = Regex("""(?m)^( {0,3}\[[^\]\n]+]:[ \t]*)(<?)$quoted(>?)(?=[ \t]|$)""").replace(out) { match ->
        match.groupValues[1] + match.groupValues[2] + replacement + match.groupValues[3]
    }
    out = Regex("""(<img\b[^>]*?\bsrc\s*=\s*)(["']?)$quoted(?=["'\s>])""", RegexOption.IGNORE_CASE).replace(out) { match ->
        match.groupValues[1] + match.groupValues[2] + replacement
    }
    return out
}

/** Whether a .smd embeds [source] itself; remote pictures stay links, as the reader never fetches them unasked. */
internal fun isEmbeddableImageSource(source: String): Boolean {
    val lower = source.trim().lowercase()
    if (lower.isEmpty() || lower.startsWith("#")) return false
    if (lower.startsWith("data:")) return lower.startsWith("data:image/")
    return !Regex("^[a-z][a-z0-9+.-]*:").containsMatchIn(lower)
}

/** `assets/` extension for an embedded picture's MIME type. */
internal fun portableImageExtension(mime: String): String? = when (mime.substringBefore(';').lowercase()) {
    "image/png" -> "png"; "image/jpeg" -> "jpg"; "image/gif" -> "gif"; "image/webp" -> "webp"
    "image/avif" -> "avif"; "image/svg+xml" -> "svg"; else -> null
}
