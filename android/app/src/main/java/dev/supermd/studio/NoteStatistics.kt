package dev.supermd.studio

internal data class NoteStatistics(val words: Int, val characters: Int) {
    val minutes get() = (words + 199) / 200
}

/** Same whitespace-delimited word count as GTK, including Unicode characters. */
internal fun noteStatistics(source: String): NoteStatistics {
    var words = 0
    var characters = 0
    var hasLetterOrNumber = false
    var offset = 0
    while (offset < source.length) {
        val codePoint = source.codePointAt(offset)
        offset += Character.charCount(codePoint)
        if (codePoint != '\n'.code && codePoint != '\r'.code) characters++
        if (Character.isWhitespace(codePoint) || Character.isSpaceChar(codePoint) || codePoint == 0x85) {
            if (hasLetterOrNumber) words++
            hasLetterOrNumber = false
        } else if (!hasLetterOrNumber) {
            val category = Character.getType(codePoint)
            hasLetterOrNumber = Character.isLetterOrDigit(codePoint) ||
                category == Character.LETTER_NUMBER.toInt() || category == Character.OTHER_NUMBER.toInt()
        }
    }
    return NoteStatistics(words + if (hasLetterOrNumber) 1 else 0, characters)
}
