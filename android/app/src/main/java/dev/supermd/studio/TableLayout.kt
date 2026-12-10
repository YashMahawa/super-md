package dev.supermd.studio

/**
 * Android's copy of smd-document's `table_layout::table_column_widths`, the one
 * column-width rule every Reze reader uses. Keep the two in step; the tests
 * mirror each other.
 */
internal data class ColumnMeasure(val longestWord: Float, val widestObject: Float, val oneLine: Float)

internal fun tableColumnWidths(columns: List<ColumnMeasure>, room: Float, em: Float): Pair<FloatArray, Boolean> {
    if (columns.isEmpty()) return FloatArray(0) to false
    val space = room.coerceAtLeast(0f)
    val least = FloatArray(columns.size) { val c = columns[it]
        maxOf(c.widestObject, c.longestWord.coerceIn(4 * em, 14 * em)).coerceAtMost(maxOf(c.oneLine, c.widestObject)) }
    val most = FloatArray(columns.size) { maxOf(columns[it].oneLine, least[it]) }
    val floor = FloatArray(columns.size) { (most[it] / 4 + 2 * em).coerceIn(least[it], most[it]) }
    val preferred = FloatArray(columns.size) { maxOf(minOf(most[it], 40 * em), floor[it]) }
    val widths = when {
        most.sum() <= space -> most.copyOf()
        floor.sum() <= space -> {
            val span = preferred.sum() - floor.sum()
            val r = if (span > 0) minOf((space - floor.sum()) / span, 1f) else 1f
            FloatArray(columns.size) { floor[it] + (preferred[it] - floor[it]) * r }
        }
        least.sum() <= space -> {
            val span = floor.sum() - least.sum()
            val r = if (span > 0) (space - least.sum()) / span else 0f
            FloatArray(columns.size) { least[it] + (floor[it] - least[it]) * r }
        }
        else -> return least to true
    }
    var left = space - widths.sum()
    if (left > 0.5f) {
        val lack = FloatArray(columns.size) { (most[it] - widths[it]).coerceAtLeast(0f) }
        val total = lack.sum()
        if (total > 0) {
            val give = minOf(left, total)
            for (i in widths.indices) widths[i] += give * lack[i] / total
            left -= give
        }
        val sum = widths.sum()
        if (left > 0.5f && sum > 0) { val scale = (sum + left) / sum; for (i in widths.indices) widths[i] *= scale }
    }
    return widths to false
}

/** Break opportunities in inline code inside table cells: after _ . / ( [ , */
internal fun breakableCode(text: String): String = buildString(text.length + 8) {
    text.forEach { ch -> append(ch); if (ch in "_./([,") append('​') }
}
