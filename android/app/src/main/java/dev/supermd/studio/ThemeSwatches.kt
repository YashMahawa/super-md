package dev.supermd.studio

import android.content.res.AssetManager
import dev.agichaos.reze.R
import androidx.compose.animation.core.Spring
import androidx.compose.animation.core.animateDpAsState
import androidx.compose.animation.core.snap
import androidx.compose.animation.core.spring
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.remember
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.ImageShader
import androidx.compose.ui.graphics.Path
import androidx.compose.ui.graphics.ShaderBrush
import androidx.compose.ui.graphics.StrokeCap
import androidx.compose.ui.graphics.TileMode
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.graphics.drawscope.DrawScope
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.graphics.drawscope.rotate
import androidx.compose.ui.graphics.drawscope.translate
import androidx.compose.ui.graphics.toArgb
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.selected
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.dp
import org.json.JSONObject
import kotlin.math.PI
import kotlin.math.cos
import kotlin.math.hypot
import kotlin.math.sin

/** What a theme colour swatch shows (as Linux ee8f50d8). */
internal enum class SwatchKind { System, Reze, Mono, Multi, Cat, Custom }

internal data class Swatch(val id: String, val label: Int, val kind: SwatchKind)

/** The theme colours, in Settings order, the same as Linux. Palette ids are
 * the files in public/palettes (staged to assets/bundled/palettes). */
internal val SWATCHES = listOf(
    Swatch("system", R.string.swatch_system, SwatchKind.System),
    Swatch("red", R.string.swatch_red, SwatchKind.Reze),
    Swatch("blue", R.string.swatch_blue, SwatchKind.Mono),
    Swatch("green", R.string.swatch_green, SwatchKind.Mono),
    Swatch("violet", R.string.swatch_violet, SwatchKind.Mono),
    Swatch("blueprint", R.string.swatch_blueprint, SwatchKind.Multi),
    Swatch("lagoon", R.string.swatch_lagoon, SwatchKind.Multi),
    Swatch("fuchsia", R.string.swatch_fuchsia, SwatchKind.Multi),
    Swatch("marigold", R.string.swatch_marigold, SwatchKind.Multi),
    Swatch("lazy-sunday", R.string.swatch_lazy_sunday, SwatchKind.Cat),
    Swatch("custom", R.string.swatch_custom, SwatchKind.Custom),
)

internal fun isPalette(accent: String) = SWATCHES.any { it.id == accent && (it.kind == SwatchKind.Multi || it.kind == SwatchKind.Cat) }

private val paletteDocs = HashMap<String, JSONObject?>()

/** A multicolour palette's theme document, read once from the bundled assets. */
@Synchronized internal fun paletteDocument(assets: AssetManager?, accent: String): JSONObject? {
    if (!isPalette(accent) || assets == null) return null
    return paletteDocs.getOrPut(accent) {
        val path = if (accent == "lazy-sunday") "bundled/themes/lazy-sunday-cats.supermd-theme.json" else "bundled/palettes/$accent.json"
        runCatching { JSONObject(assets.open(path).use(::readBoundedThemeStream)) }.getOrNull()
    }
}

/** The custom theme when one is chosen, else the chosen palette's (as Linux). */
internal fun activeThemeDocument(customTheme: String, accent: String, assets: AssetManager?): JSONObject? =
    themeDocument(customTheme) ?: paletteDocument(assets, accent)

/** The seed a theme document or the accent setting gives: a document's own accent or seed wins. */
internal fun themeAccent(theme: JSONObject?, accent: String): String =
    theme?.optString("accent")?.takeIf { it.isNotBlank() } ?: theme?.optString("seed")?.takeIf { seedOf(it) != null } ?: accent

private fun hex(value: String?): Color? = value?.takeIf { Regex("#[0-9a-fA-F]{6}").matches(it) }?.let { Color(android.graphics.Color.parseColor(it)) }

/** The colours a swatch shows for the scheme on screen. */
internal fun swatchColors(swatch: Swatch, dark: Boolean, system: Pair<Color, Color>?, assets: AssetManager?): List<Color> = when (swatch.kind) {
    SwatchKind.Mono -> listOfNotNull(namedSeed(swatch.id)?.let { seedColors(it, dark).primary })
    // Reze red is a whole palette from one seed, shown as four of its tones (as Linux and Windows).
    SwatchKind.Reze -> seedColors(seedOf(DEFAULT_SEED)!!, dark).let { listOf(it.primary, it.secondaryContainer, it.tertiary, it.surfaceContainerHigh) }
    SwatchKind.System -> system?.toList() ?: seedColors(seedOf(DEFAULT_SEED)!!, dark).let { listOf(it.primary, it.primaryContainer) }
    SwatchKind.Multi, SwatchKind.Cat -> {
        val colors = themeVariant(paletteDocument(assets, swatch.id), if (dark) "dark" else "light", dark)?.optJSONObject("colors")
        val roles = if (swatch.kind == SwatchKind.Cat) listOf("primary-container", "on-primary-container") else listOf("primary", "heading", "surface-high")
        roles.mapNotNull { hex(colors?.optString(it)) }
    }
    SwatchKind.Custom -> emptyList()
}

/**
 * The theme colour swatches: a row of round buttons. The chosen one springs
 * into a rounded square, the Material 3 Expressive shape change, and its name
 * and kind show underneath.
 */
@OptIn(ExperimentalLayoutApi::class)
@Composable internal fun ThemeSwatchRow(accent: String, dark: Boolean, motion: Boolean, system: Pair<Color, Color>?, onChoose: (Swatch) -> Unit) {
    val assets = LocalContext.current.assets
    val chosen = SWATCHES.firstOrNull { it.id == accent } ?: if (seedOf(accent) != null) SWATCHES.last() else SWATCHES.first()
    Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
        FlowRow(horizontalArrangement = Arrangement.spacedBy(10.dp), verticalArrangement = Arrangement.spacedBy(10.dp)) {
            SWATCHES.forEach { swatch ->
                val colors = remember(swatch, dark, system) { swatchColors(swatch, dark, system, assets) }
                SwatchButton(swatch, colors, swatch == chosen, dark, motion, stringResource(swatch.label)) { onChoose(swatch) }
            }
        }
        Text(stringResource(chosen.label), style = MaterialTheme.typography.titleSmall)
        Text(stringResource(when (chosen.kind) {
            SwatchKind.System -> R.string.swatch_kind_system; SwatchKind.Reze -> R.string.swatch_kind_reze; SwatchKind.Mono -> R.string.swatch_kind_mono
            SwatchKind.Multi -> R.string.swatch_kind_multi; SwatchKind.Cat -> R.string.swatch_kind_cat; SwatchKind.Custom -> R.string.swatch_kind_custom
        }), style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant)
    }
}

@Composable private fun SwatchButton(swatch: Swatch, colors: List<Color>, chosen: Boolean, dark: Boolean, motion: Boolean, label: String, onClick: () -> Unit) {
    val corner by animateDpAsState(if (chosen) 14.dp else 24.dp, if (motion) spring(Spring.DampingRatioMediumBouncy, Spring.StiffnessMedium) else snap(), label = "swatch")
    val shape = RoundedCornerShape(corner)
    val ring = MaterialTheme.colorScheme.onSurface
    Canvas(Modifier.size(48.dp).clip(shape)
        .border(if (chosen) 3.dp else 1.dp, if (chosen) ring else Color(0x38808080), shape)
        .clickable(role = Role.RadioButton, onClick = onClick)
        .semantics { contentDescription = label; selected = chosen }) {
        drawSwatch(swatch.kind, colors, dark)
    }
}

private fun DrawScope.drawSwatch(kind: SwatchKind, colors: List<Color>, dark: Boolean) {
    val (w, h) = size.width to size.height
    when {
        kind == SwatchKind.Custom -> {
            // A hue wheel.
            val hues = List(13) { Color(android.graphics.Color.HSVToColor(floatArrayOf(it * 30f % 360f, if (dark) .5f else .62f, if (dark) .92f else .84f))) }
            drawRect(Brush.sweepGradient(hues, center))
        }
        kind == SwatchKind.System && colors.size >= 2 -> {
            // Split on the diagonal: the accent and its container.
            drawRect(colors[1])
            drawPath(Path().apply { moveTo(0f, 0f); lineTo(w, 0f); lineTo(0f, h); close() }, colors[0])
        }
        kind == SwatchKind.Multi && colors.size >= 3 -> {
            // Material's palette swatch: a half and two quarters.
            drawRect(colors[2])
            drawRect(colors[0], size = Size(w, h / 2))
            drawRect(colors[1], Offset(0f, h / 2), Size(w / 2, h / 2))
        }
        kind == SwatchKind.Reze && colors.size >= 4 -> {
            // Four tones of one seed, in quarters.
            drawRect(colors[0], Offset.Zero, Size(w / 2, h / 2))
            drawRect(colors[2], Offset(w / 2, 0f), Size(w / 2, h / 2))
            drawRect(colors[1], Offset(0f, h / 2), Size(w / 2, h / 2))
            drawRect(colors[3], Offset(w / 2, h / 2), Size(w / 2, h / 2))
        }
        kind == SwatchKind.Cat && colors.size >= 2 -> {
            drawRect(colors[0]); drawCat(colors[1], colors[0], w / 28f)
        }
        colors.isNotEmpty() -> drawRect(colors[0])
    }
}

/** A sleepy cat face on a 24-unit grid, as Linux draws it. */
private fun DrawScope.drawCat(face: Color, fur: Color, scale: Float) {
    translate(center.x - 12 * scale, center.y - 12 * scale) {
        fun p(x: Double, y: Double) = Offset(x.toFloat() * scale, y.toFloat() * scale)
        for ((base, tip, inner) in listOf(Triple(4.4 to 11.0, 5.0 to 3.4, 10.4 to 7.4), Triple(19.6 to 11.0, 19.0 to 3.4, 13.6 to 7.4)))
            drawPath(Path().apply { p(base.first, base.second).let { moveTo(it.x, it.y) }; p(tip.first, tip.second).let { lineTo(it.x, it.y) }; p(inner.first, inner.second).let { lineTo(it.x, it.y) }; close() }, face)
        drawOval(face, p(12.0 - 8.2, 13.6 - 6.6), Size(16.4f * scale, 13.2f * scale))
        for ((from, to) in listOf((5.0 to 15.2) to (1.4 to 14.4), (5.2 to 16.6) to (1.8 to 17.6), (19.0 to 15.2) to (22.6 to 14.4), (18.8 to 16.6) to (22.2 to 17.6)))
            drawLine(face, p(from.first, from.second), p(to.first, to.second), 0.7f * scale, StrokeCap.Round)
        for (x in listOf(8.6, 15.4)) drawArc(fur, 45f, 90f, false, p(x - 1.7, 12.4 - 1.7), Size(3.4f * scale, 3.4f * scale), style = Stroke(1.2f * scale))
        drawPath(Path().apply { p(11.0, 15.4).let { moveTo(it.x, it.y) }; p(13.0, 15.4).let { lineTo(it.x, it.y) }; p(12.0, 16.6).let { lineTo(it.x, it.y) }; close() }, fur)
    }
}

/** A theme background pattern, drawn as the web edition and Linux draw it
 * (`src/customTheme.ts`): the app's own geometry, never theme-supplied SVG. */
internal data class ThemePattern(val kind: String, val color: Color, val opacity: Float, val spacing: Float, val angle: Float, val size: Float)

internal fun patternOf(background: JSONObject?): ThemePattern? {
    background ?: return null
    val kind = background.optString("pattern")
    if (kind !in setOf("dots", "grid", "diagonal", "gradient", "paws")) return null
    val color = hex(background.optString("color")) ?: return null
    fun number(key: String, fallback: Double, low: Double, high: Double) = background.optDouble(key, fallback).takeIf { it.isFinite() }?.coerceIn(low, high) ?: fallback
    val spacing = Math.round(number("spacing", 24.0, 12.0, 192.0)).toFloat()
    return ThemePattern(kind, color, number("opacity", 0.06, 0.0, 0.25).toFloat(), spacing, number("angle", 0.0, 0.0, 360.0).toFloat(),
        minOf(number("size", 24.0, 8.0, 64.0).toFloat(), spacing * 0.8f))
}

/** The reading background the active theme or palette asks for, with the reader's own overrides. */
@Composable internal fun readingPattern(state: StudioState): ThemePattern? {
    val assets = LocalContext.current.assets
    val systemDark = androidx.compose.foundation.isSystemInDarkTheme()
    val mode = if (state.fullscreen) state.fullscreenTheme else state.theme
    val dark = mode == "dark" || mode == "black" || mode == "system" && systemDark
    return remember(state.customTheme, state.accent, mode, dark, state.patternKind, state.patternOpacity, state.patternSize, state.patternSpacing) {
        val theme = activeThemeDocument(state.customTheme, state.accent, assets)
        val style = themeStyle(theme, if (mode == "black" && themeVariant(theme, "black", true) == null) "dark" else mode, dark,
            state.patternKind, state.patternOpacity, state.patternSize, state.patternSpacing, resolveAssets = false)
        patternOf(style.optJSONObject("background"))
    }
}

/** Draws [pattern] behind the content; tiled patterns are one repeating shader. */
@Composable internal fun Modifier.themePattern(pattern: ThemePattern?): Modifier {
    if (pattern == null) return this
    val density = androidx.compose.ui.platform.LocalDensity.current.density
    val tile = remember(pattern, density) { if (pattern.kind in setOf("dots", "grid", "paws")) patternTile(pattern, density) else null }
    val brush = remember(tile) { tile?.let { ShaderBrush(ImageShader(it.asImageBitmap(), TileMode.Repeated, TileMode.Repeated)) } }
    return drawBehind {
        val ink = pattern.color.copy(alpha = pattern.opacity)
        when (pattern.kind) {
            "dots", "grid", "paws" -> brush?.let { drawRect(it) }
            "diagonal" -> {
                // repeating-linear-gradient(angle): a 1 px line every `spacing` px.
                val angle = if (pattern.angle == 0f) 45f else pattern.angle
                val step = pattern.spacing * density
                val reach = hypot(size.width, size.height)
                rotate(angle - 90f) {
                    var x = -reach
                    while (x < reach) { drawLine(ink, Offset(center.x + x, center.y - reach), Offset(center.x + x, center.y + reach), density); x += step }
                }
            }
            "gradient" -> {
                // CSS linear-gradient(angle, transparent, ink): 0deg runs bottom to top.
                val radians = pattern.angle * PI / 180
                val dx = (sin(radians) * size.width / 2).toFloat(); val dy = (-cos(radians) * size.height / 2).toFloat()
                drawRect(Brush.linearGradient(listOf(Color.Transparent, ink), Offset(center.x - dx, center.y - dy), Offset(center.x + dx, center.y + dy)))
            }
        }
    }
}

private fun patternTile(pattern: ThemePattern, density: Float): android.graphics.Bitmap {
    val side = (pattern.spacing * density).toInt().coerceAtLeast(1)
    val bitmap = android.graphics.Bitmap.createBitmap(side, side, android.graphics.Bitmap.Config.ARGB_8888)
    val canvas = android.graphics.Canvas(bitmap)
    val paint = android.graphics.Paint(android.graphics.Paint.ANTI_ALIAS_FLAG).apply { color = pattern.color.copy(alpha = pattern.opacity).toArgb() }
    when (pattern.kind) {
        // radial-gradient(circle, ink 1.3px, transparent 1.8px), centred in each tile.
        "dots" -> canvas.drawCircle(side / 2f, side / 2f, 1.55f * density, paint)
        // 1 px lines along each tile's top and left edge.
        "grid" -> { canvas.drawRect(0f, 0f, side.toFloat(), density, paint); canvas.drawRect(0f, 0f, density, side.toFloat(), paint) }
        "paws" -> {
            val scale = pattern.size / 32f * density
            canvas.translate(side / 2f, side / 2f); canvas.rotate(pattern.angle); canvas.scale(scale, scale); canvas.translate(-16f, -16f)
            fun toe(cx: Float, cy: Float, rx: Float, ry: Float, turn: Float) { canvas.save(); canvas.rotate(turn, cx, cy); canvas.drawOval(cx - rx, cy - ry, cx + rx, cy + ry, paint); canvas.restore() }
            toe(6f, 12f, 3.6f, 5f, -28f); toe(13f, 6.5f, 3.5f, 4.8f, -9f); toe(21f, 7f, 3.5f, 4.8f, 12f); toe(27f, 13f, 3.5f, 4.8f, 30f)
            // M7.5 24c0-4 5-11 9-11s9 7 9 11c0 6-6 3-9 3s-9 3-9-3Z
            canvas.drawPath(android.graphics.Path().apply {
                moveTo(7.5f, 24f); rCubicTo(0f, -4f, 5f, -11f, 9f, -11f); rCubicTo(4f, 0f, 9f, 7f, 9f, 11f)
                rCubicTo(0f, 6f, -6f, 3f, -9f, 3f); rCubicTo(-3f, 0f, -9f, 3f, -9f, -3f); close()
            }, paint)
        }
    }
    return bitmap
}

/**
 * The Lazy Sunday easter egg: one short meow when the cats arrive, as on
 * Linux and Windows, unless the phone is on silent or vibrate.
 */
internal fun meow(context: android.content.Context) {
    val audio = context.getSystemService(android.media.AudioManager::class.java)
    if (audio?.ringerMode != android.media.AudioManager.RINGER_MODE_NORMAL) return
    runCatching {
        android.media.MediaPlayer.create(context, R.raw.meow, android.media.AudioAttributes.Builder()
            .setUsage(android.media.AudioAttributes.USAGE_ASSISTANCE_SONIFICATION)
            .setContentType(android.media.AudioAttributes.CONTENT_TYPE_SONIFICATION).build(), 0)
            ?.apply { setOnCompletionListener { it.release() }; start() }
    }
}
