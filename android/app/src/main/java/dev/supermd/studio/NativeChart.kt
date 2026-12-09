package dev.supermd.studio

import dev.agichaos.reze.R

import androidx.compose.foundation.Canvas
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Slider
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.mutableStateMapOf
import androidx.compose.runtime.remember
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.clipToBounds
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.Path
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import org.json.JSONObject
import java.util.Locale
import kotlin.math.pow

private typealias Evaluator = (Map<String, Double>) -> Double

/**
 * The `smd-chart` expression language (a port of the desktop's
 * mathExpression.ts): numbers, x and slider names, + - * / % ^ **, unary
 * signs, pi, e and a fixed set of Math functions. Nothing else runs.
 */
internal fun compileChartExpression(source: String): Evaluator {
    require(source.length <= 4096) { "Chart expression is too long" }
    val normalized = Regex("""\bMath\.(PI|E|[A-Za-z_]\w*)""").replace(source) { if (it.groupValues[1] == "PI") "pi" else if (it.groupValues[1] == "E") "e" else it.groupValues[1] }
    val tokens = Regex("""(\d+(\.\d*)?|\.\d+)([eE][+-]?\d+)?|[A-Za-z_]\w*|\*\*|[()+*/^%,-]|\S""").findAll(normalized).map { it.value }.toList()
    require(tokens.size <= 512) { "Chart expression is too complex" }
    var index = 0
    fun peek() = tokens.getOrNull(index)
    fun take() = tokens.getOrNull(index++) ?: throw IllegalArgumentException("Incomplete chart expression")
    lateinit var additive: () -> Evaluator
    fun primary(): Evaluator {
        val token = take()
        if (token == "(") return additive().also { require(take() == ")") { "Expected )" } }
        token.toDoubleOrNull()?.let { value -> return { value } }
        require(token[0].isLetter() || token[0] == '_') { "Unexpected $token in chart expression" }
        if (peek() == "(") {
            val function = CHART_FUNCTIONS[token] ?: throw IllegalArgumentException("Unsupported chart function: $token")
            take()
            val args = ArrayList<Evaluator>()
            if (peek() != ")") do { args += additive() } while (peek() == "," && take() == ",")
            require(take() == ")") { "Expected )" }
            return { scope -> function(args.map { it(scope) }) }
        }
        if (token == "pi") return { Math.PI }
        if (token == "e") return { Math.E }
        return { scope -> scope[token] ?: Double.NaN }
    }
    fun unary(): Evaluator = when (peek()) {
        "+" -> { take(); unary() }
        "-" -> { take(); val value = unary(); ({ scope -> -value(scope) }) }
        else -> primary().let { left -> if (peek() == "^" || peek() == "**") { take(); val right = unary(); ({ s -> left(s).pow(right(s)) }) } else left }
    }
    fun multiplicative(): Evaluator {
        var left = unary()
        while (peek() == "*" || peek() == "/" || peek() == "%") {
            val operator = take(); val previous = left; val right = unary()
            left = when (operator) { "*" -> ({ s -> previous(s) * right(s) }); "/" -> ({ s -> previous(s) / right(s) }); else -> ({ s -> previous(s) % right(s) }) }
        }
        return left
    }
    additive = {
        var left = multiplicative()
        while (peek() == "+" || peek() == "-") {
            val plus = take() == "+"; val previous = left; val right = multiplicative()
            left = if (plus) ({ s -> previous(s) + right(s) }) else ({ s -> previous(s) - right(s) })
        }
        left
    }
    return additive().also { require(index == tokens.size) { "Unexpected ${peek()} in chart expression" } }
}

private val CHART_FUNCTIONS: Map<String, (List<Double>) -> Double> = mapOf(
    "sin" to { a -> kotlin.math.sin(a[0]) }, "cos" to { a -> kotlin.math.cos(a[0]) }, "tan" to { a -> kotlin.math.tan(a[0]) },
    "asin" to { a -> kotlin.math.asin(a[0]) }, "acos" to { a -> kotlin.math.acos(a[0]) }, "atan" to { a -> kotlin.math.atan(a[0]) },
    "sqrt" to { a -> kotlin.math.sqrt(a[0]) }, "abs" to { a -> kotlin.math.abs(a[0]) }, "exp" to { a -> kotlin.math.exp(a[0]) },
    "ln" to { a -> kotlin.math.ln(a[0]) }, "log" to { a -> kotlin.math.ln(a[0]) }, "log10" to { a -> kotlin.math.log10(a[0]) },
    "floor" to { a -> kotlin.math.floor(a[0]) }, "ceil" to { a -> kotlin.math.ceil(a[0]) }, "round" to { a -> kotlin.math.round(a[0]) },
    "min" to { a -> a.minOrNull() ?: Double.NaN }, "max" to { a -> a.maxOrNull() ?: Double.NaN }, "pow" to { a -> a[0].pow(a[1]) },
)

private class ChartSlider(val name: String, val label: String, val min: Float, val max: Float, val value: Float)
private class ChartSeries(val curve: Evaluator?, val points: List<Pair<Double, Double>>, val color: Color?)
private class Chart(val title: String, val xMin: Double, val xMax: Double, val steps: Int, val yMin: Double?, val yMax: Double?,
                    val series: List<ChartSeries>, val sliders: List<ChartSlider>)

private fun parseChart(source: String): Chart {
    val json = JSONObject(source)
    val x = json.optJSONObject("x"); val y = json.optJSONObject("y")
    val series = json.getJSONArray("series").let { list -> List(minOf(list.length(), 16)) { list.getJSONObject(it) } }.map { item ->
        val points = item.optJSONArray("points")?.let { list -> List(minOf(list.length(), 10_000)) { list.getJSONArray(it).let { p -> p.getDouble(0) to p.getDouble(1) } } }.orEmpty()
        val color = item.optString("color").takeIf { Regex("#[0-9a-fA-F]{6}").matches(it) }?.let { Color(android.graphics.Color.parseColor(it)) }
        ChartSeries(item.optString("expression").takeIf { points.isEmpty() && it.isNotEmpty() }?.let(::compileChartExpression), points, color)
    }
    val sliders = json.optJSONArray("sliders")?.let { list -> List(minOf(list.length(), 16)) { list.getJSONObject(it) } }.orEmpty().map {
        ChartSlider(it.getString("name"), it.optString("label", it.getString("name")), it.getDouble("min").toFloat(), it.getDouble("max").toFloat(), it.getDouble("value").toFloat())
    }
    return Chart(json.optString("title"), x?.optDouble("min", -10.0) ?: -10.0, x?.optDouble("max", 10.0) ?: 10.0,
        (x?.optInt("steps", 240) ?: 240).coerceIn(8, 1000), y?.optDouble("min")?.takeIf { it.isFinite() }, y?.optDouble("max")?.takeIf { it.isFinite() }, series, sliders)
}

/** An `smd-chart` block: curves on a Canvas, one Material slider per parameter. Null if the JSON is invalid. */
@Composable
internal fun ReadChart(source: String, textSize: Float): Boolean {
    val chart = remember(source) { runCatching { parseChart(source) }.getOrNull() } ?: return false
    val values = remember(source) { mutableStateMapOf<String, Float>().apply { chart.sliders.forEach { put(it.name, it.value) } } }
    val palette = MaterialTheme.colorScheme
    val colors = listOf(palette.primary, palette.tertiary, palette.secondary, palette.error)
    Column(Modifier.fillMaxWidth().padding(bottom = 12.dp).clip(RoundedCornerShape(16.dp)).background(palette.surfaceContainer).padding(16.dp)) {
        if (chart.title.isNotEmpty()) Text(chart.title, fontWeight = FontWeight.Bold, fontSize = textSize.sp, color = palette.onSurface)
        val scope = values.mapValues { it.value.toDouble() }
        val samples = chart.series.map { series ->
            series.points.ifEmpty {
                val curve = series.curve ?: return@ifEmpty emptyList()
                List(chart.steps + 1) { step -> val x = chart.xMin + (chart.xMax - chart.xMin) * step / chart.steps; x to curve(scope + ("x" to x)) }
            }
        }
        // As the desktop: the range spans the data and at least -1..1, but
        // poles (tan, 1/x) are ignored when a few samples would flatten the rest.
        val finite = samples.flatten().map { it.second }.filter { it.isFinite() }.sorted()
        val (dataLow, dataHigh) = if (finite.isEmpty()) -1.0 to 1.0 else {
            val q = { f: Double -> finite[((finite.size - 1) * f).toInt()] }
            if (finite.last() - finite.first() > 8 * (q(0.98) - q(0.02))) q(0.02) - (q(0.98) - q(0.02)) * 0.2 to q(0.98) + (q(0.98) - q(0.02)) * 0.2
            else finite.first() to finite.last()
        }
        val low = chart.yMin ?: minOf(dataLow, -1.0)
        val high = (chart.yMax ?: maxOf(dataHigh, 1.0)).let { if (it > low) it else low + 2 }
        val description = androidx.compose.ui.res.stringResource(R.string.diagram_description, chart.title.ifEmpty { source.trim() })
        Canvas(Modifier.padding(top = 8.dp).fillMaxWidth().height(220.dp).clipToBounds().semantics { contentDescription = description }) {
            val px = { x: Double -> ((x - chart.xMin) / (chart.xMax - chart.xMin) * size.width).toFloat() }
            val py = { y: Double -> (size.height - (y - low) / (high - low).coerceAtLeast(1e-12) * size.height).toFloat() }
            if (low < 0 && high > 0) drawLine(palette.outline, Offset(0f, py(0.0)), Offset(size.width, py(0.0)))
            if (chart.xMin < 0 && chart.xMax > 0) drawLine(palette.outline, Offset(px(0.0), 0f), Offset(px(0.0), size.height))
            samples.forEachIndexed { index, points ->
                val path = Path()
                var open = false
                points.forEach { (x, y) ->
                    // Break the line at gaps and poles (tan, 1/x) instead of joining across them.
                    if (!y.isFinite() || y < low - (high - low) * 4 || y > high + (high - low) * 4) { open = false; return@forEach }
                    if (open) path.lineTo(px(x), py(y)) else path.moveTo(px(x), py(y))
                    open = true
                }
                drawPath(path, chart.series[index].color ?: colors[index % colors.size], style = Stroke(width = 2.5.dp.toPx()))
            }
        }
        chart.sliders.forEach { slider ->
            Row(Modifier.padding(top = 8.dp)) {
                Text("${slider.label} = ${String.format(Locale.ROOT, "%.2f", values[slider.name] ?: slider.value)}", fontSize = (textSize * 0.9f).sp, color = palette.onSurfaceVariant)
            }
            Slider(values[slider.name] ?: slider.value, { values[slider.name] = it }, valueRange = slider.min..slider.max)
        }
    }
    return true
}
