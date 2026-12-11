package dev.supermd.studio

import androidx.compose.foundation.Canvas
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Modifier
import androidx.compose.ui.geometry.CornerRadius
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.Path
import androidx.compose.ui.graphics.StrokeCap
import androidx.compose.ui.graphics.StrokeJoin
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.role
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.toggleableState
import androidx.compose.ui.state.ToggleableState
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp

/**
 * A task list item's box, the same on every platform (all sizes from the
 * line's body size `em`): a 0.92 em rounded square, hollow in the muted text
 * colour, or filled with the accent and a check in on-accent.
 */
internal object TaskBoxGeometry {
    const val SIZE = 0.92f
    const val RADIUS = 0.22f
    const val GAP = 0.5f
    /**
     * How far the box's middle sits above the baseline, in em: the middle of a
     * capital letter (Manrope's cap height is 0.72 em). Centred on the
     * x-height (0.26 em) a 0.92 em box hangs a fifth of an em below the
     * baseline and reads low; here it overhangs the capitals evenly.
     */
    const val CENTRE = 0.36f
    /** The check mark, in box units. */
    val CHECK = floatArrayOf(0.26f, 0.53f, 0.43f, 0.70f, 0.76f, 0.33f)

    fun size(em: Float) = SIZE * em
    fun radius(em: Float) = RADIUS * size(em)
    /** The hollow box's border: at least 1.5 px. */
    fun border(em: Float, minimum: Float = 1.5f) = maxOf(minimum, 0.09f * size(em))
    fun checkStroke(em: Float) = 0.13f * size(em)
    /** The marker column: the box and the gap after it. */
    fun column(em: Float) = size(em) + GAP * em

    /** Where the first text line's baseline falls, measured from the box's top. */
    fun baselineFromTop(em: Float) = size(em) / 2f + CENTRE * em
}

/** Draws a task box `em` wide-ish; the glyph stays as invisible selectable text. */
@Composable
internal fun TaskBox(checked: Boolean, glyph: String, em: Float, border: Color, accent: Color, onAccent: Color, modifier: Modifier = Modifier) {
    val g = TaskBoxGeometry
    Box(modifier.width(g.column(em).dp)
        .semantics(mergeDescendants = true) {
            role = Role.Checkbox
            toggleableState = ToggleableState(checked)
        }) {
        // The ballot box glyph stays in the text, so a copied selection keeps it.
        Text(glyph, Modifier.clearAndSetSemantics {}, color = Color.Transparent, fontSize = em.sp, maxLines = 1, softWrap = false)
        Canvas(Modifier.size(g.size(em).dp)) {
            val s = size.width
            val emPx = s / g.SIZE
            val radius = CornerRadius(g.RADIUS * s)
            if (checked) {
                drawRoundRect(accent, cornerRadius = radius)
                val c = g.CHECK
                val path = Path().apply {
                    moveTo(c[0] * s, c[1] * s); lineTo(c[2] * s, c[3] * s); lineTo(c[4] * s, c[5] * s)
                }
                drawPath(path, onAccent, style = Stroke(g.checkStroke(emPx), cap = StrokeCap.Round, join = StrokeJoin.Round))
            } else {
                val w = g.border(emPx, 1.5.dp.toPx())
                // Inset by half the stroke so the border stays inside the box.
                drawRoundRect(border, topLeft = Offset(w / 2, w / 2), size = Size(s - w, s - w),
                    cornerRadius = CornerRadius(maxOf(0f, g.RADIUS * s - w / 2)), style = Stroke(w))
            }
        }
    }
}
