package dev.supermd.studio

import android.graphics.Bitmap
import android.graphics.Canvas
import android.graphics.Paint
import android.graphics.Typeface
import android.text.Layout
import android.text.SpannableStringBuilder
import android.text.Spanned
import android.text.StaticLayout
import android.text.TextPaint
import android.text.TextDirectionHeuristics
import android.text.style.ReplacementSpan

/** Cells of a Markdown table row, without its outer pipes; `\|` stays text. */
internal fun tableRow(line: String): List<String> {
    val cells = ArrayList<String>()
    val cell = StringBuilder()
    var index = 0
    val body = line.trim().removePrefix("|").let { if (it.endsWith("|") && !it.endsWith("\\|")) it.dropLast(1) else it }
    while (index < body.length) {
        val character = body[index]
        if (character == '\\' && body.getOrNull(index + 1) == '|') { cell.append('|'); index += 2; continue }
        if (character == '|') { cells += cell.toString().trim(); cell.clear() } else cell.append(character)
        index++
    }
    cells += cell.toString().trim()
    return cells
}

private val inlineMath = Regex("""\$([^$\n]+)\$""")

/** The inline formulas in a table's source, to typeset before drawing it. */
internal fun tableFormulas(source: String) = inlineMath.findAll(source).map { it.groupValues[1] }.distinct().toList()

/** A typeset formula inside a table cell, sitting on the text baseline. */
private class CellMath(val drawn: Drawn) : ReplacementSpan() {
    override fun getSize(paint: Paint, text: CharSequence, start: Int, end: Int, fm: Paint.FontMetricsInt?): Int {
        if (fm != null) {
            fm.ascent = minOf(fm.ascent, -drawn.baseline.toInt()); fm.top = fm.ascent
            fm.descent = maxOf(fm.descent, drawn.bitmap.height - drawn.baseline.toInt()); fm.bottom = fm.descent
        }
        return drawn.bitmap.width
    }
    override fun draw(c: Canvas, text: CharSequence, start: Int, end: Int, x: Float, top: Int, y: Int, bottom: Int, paint: Paint) {
        if (!drawn.bitmap.isRecycled) c.drawBitmap(drawn.bitmap, x, y - drawn.baseline, null)
    }
}

private fun cellText(cell: String, maths: Map<String, Drawn>): CharSequence {
    val clean = cell.replace("**", "").replace("`", "")
    if ('$' !in clean || maths.isEmpty()) return clean
    val out = SpannableStringBuilder()
    var last = 0
    inlineMath.findAll(clean).forEach { match ->
        out.append(clean, last, match.range.first)
        val drawn = maths[match.groupValues[1]]
        if (drawn == null) out.append(match.value) else {
            out.append('\uFFFC')
            out.setSpan(CellMath(drawn), out.length - 1, out.length, Spanned.SPAN_EXCLUSIVE_EXCLUSIVE)
        }
        last = match.range.last + 1
    }
    return out.append(clean, last, clean.length)
}

private val delimiter = Regex("""^\s*\|?\s*:?-+:?\s*(\|\s*:?-+:?\s*)*\|?\s*$""")

/**
 * A Live table drawn as a grid fitted to [width]: header row in bold, long
 * cells wrapped. Null when it would pass the bitmap budget, so a very long
 * table stays as (monospace) source instead of costing memory.
 */
internal fun drawTable(source: String, width: Int, textSize: Float, look: LiveLook, density: Float, maths: Map<String, Drawn> = emptyMap()): Drawn? {
    val rows = source.lines().filter { it.isNotBlank() && !delimiter.matches(it) }.map(::tableRow)
    val columns = rows.maxOfOrNull { it.size } ?: return null
    if (columns == 0 || width <= 0) return null
    val pad = 8 * density
    val plain = TextPaint(Paint.ANTI_ALIAS_FLAG).apply { this.textSize = textSize; color = look.ink }
    val bold = TextPaint(plain).apply { typeface = Typeface.create(Typeface.DEFAULT, Typeface.BOLD) }
    val text = { cell: String -> cellText(cell, maths) }
    // Natural widths, shrunk in proportion (never under 3 em) to fit the column.
    val natural = FloatArray(columns) { column ->
        rows.withIndex().maxOf { (row, cells) -> Layout.getDesiredWidth(text(cells.getOrElse(column) { "" }), if (row == 0) bold else plain) } + 2 * pad
    }
    val shrink = minOf(1f, width / natural.sum())
    val widths = natural.map { maxOf(it * shrink, minOf(it, 3 * textSize)).toInt() }
    val layouts = rows.mapIndexed { row, cells ->
        List(columns) { column ->
            val content = text(cells.getOrElse(column) { "" })
            StaticLayout.Builder.obtain(content, 0, content.length, if (row == 0) bold else plain, maxOf(1, widths[column] - (2 * pad).toInt()))
                .setAlignment(Layout.Alignment.ALIGN_NORMAL).setTextDirection(TextDirectionHeuristics.FIRSTSTRONG_LTR).setIncludePad(false).build()
        }
    }
    // A table written in a right-to-left language reads its columns from the right.
    val header = rows.first().joinToString(" ")
    val rtl = TextDirectionHeuristics.FIRSTSTRONG_LTR.isRtl(header, 0, header.length)
    val heights = layouts.map { cells -> cells.maxOf { it.height } + (2 * pad).toInt() }
    val total = minOf(width, widths.sum() + 1)
    val height = heights.sum() + 1
    if (total.toLong() * height * 4 > 16L shl 20) return null
    val bitmap = Bitmap.createBitmap(total, height, Bitmap.Config.ARGB_8888)
    val canvas = Canvas(bitmap)
    val line = Paint().apply { color = look.faint; strokeWidth = maxOf(1f, density) }
    canvas.drawRect(0f, 0f, total.toFloat(), heights[0].toFloat(), Paint().apply { color = look.surface })
    var y = 0f
    layouts.forEachIndexed { row, cells ->
        var x = 0f
        cells.forEachIndexed { column, layout ->
            val left = if (rtl) total - x - widths[column] else x
            canvas.save()
            canvas.clipRect(left, y, left + widths[column], y + heights[row])
            canvas.translate(left + pad, y + pad)
            layout.draw(canvas)
            canvas.restore()
            x += widths[column]
            val edge = if (rtl) total - x else x
            canvas.drawLine(edge, y, edge, y + heights[row], line)
        }
        y += heights[row]
        canvas.drawLine(0f, y, total.toFloat(), y, line)
    }
    canvas.drawLine(0f, 0f, total.toFloat(), 0f, line)
    canvas.drawLine(0f, 0f, 0f, height.toFloat(), line)
    canvas.drawLine(total - 1f, 0f, total - 1f, height.toFloat(), line)
    return Drawn(bitmap, 0f)
}
