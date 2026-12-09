package dev.supermd.studio

import androidx.compose.material3.ColorScheme
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.toArgb
import kotlin.math.PI
import kotlin.math.abs
import kotlin.math.atan2
import kotlin.math.cbrt
import kotlin.math.ceil
import kotlin.math.cos
import kotlin.math.floor
import kotlin.math.hypot
import kotlin.math.max
import kotlin.math.min
import kotlin.math.pow
import kotlin.math.roundToInt
import kotlin.math.sign
import kotlin.math.sin
import kotlin.math.sqrt

/**
 * HCT (CAM16 hue and chroma, L* tone): a port of Google's Material Color
 * Utilities Cam16 and HctSolver under the default viewing conditions, so a
 * custom seed gives the same tonal palettes as Material on every platform.
 */
internal data class Hct(val hue: Double, val chroma: Double, val tone: Double) {
    val argb: Int get() = solve(hue, chroma, tone)

    companion object {
        fun of(argb: Int): Hct {
            val (r, g, b) = Triple(linear(argb shr 16 and 255), linear(argb shr 8 and 255), linear(argb and 255))
            val x = 0.41233895 * r + 0.35762064 * g + 0.18051042 * b
            val y = 0.2126 * r + 0.7152 * g + 0.0722 * b
            val z = 0.01932141 * r + 0.11916382 * g + 0.95034478 * b
            val rA = adapt(RGB_D[0] * (0.401288 * x + 0.650173 * y - 0.051461 * z))
            val gA = adapt(RGB_D[1] * (-0.250268 * x + 1.204414 * y + 0.045854 * z))
            val bA = adapt(RGB_D[2] * (-0.002079 * x + 0.048952 * y + 0.953127 * z))
            val a = (11 * rA - 12 * gA + bA) / 11
            val bb = (rA + gA - 2 * bA) / 9
            val u = (20 * rA + 20 * gA + 21 * bA) / 20
            val p2 = (40 * rA + 20 * gA + bA) / 20
            val hue = (Math.toDegrees(atan2(bb, a)) + 360) % 360
            val j = 100 * (p2 * NBB / AW).pow(C * Z)
            val eHue = 0.25 * (cos(Math.toRadians(if (hue < 20.14) hue + 360 else hue) + 2) + 3.8)
            val t = 50000.0 / 13 * eHue * NC * NBB * hypot(a, bb) / (u + 0.305)
            val chroma = t.pow(0.9) * (1.64 - 0.29.pow(N)).pow(0.73) * sqrt(j / 100)
            return Hct(hue, chroma, lstarFromY(y))
        }

        /** Material's HctSolver.solveToInt: the exact colour, or the most chromatic in sRGB. */
        fun solve(hueDegrees: Double, chroma: Double, tone: Double): Int {
            if (chroma < 0.0001 || tone < 0.0001 || tone > 99.9999) return gray(tone)
            val hue = Math.toRadians(((hueDegrees % 360) + 360) % 360)
            val y = yFromLstar(tone)
            return byJ(hue, chroma, y).takeIf { it != 0 } ?: argbOf(bisectToLimit(y, hue))
        }

        // Default viewing conditions (D65, 200/π·Y(50)/100 lux, L* 50 background, average surround).
        private const val N = 0.18418651851244416
        private const val AW = 29.980997194447333
        private const val NBB = 1.0169191804458755
        private const val C = 0.69
        private const val NC = 1.0
        private const val FL = 0.3884814537800353
        private const val Z = 1.909169568483652
        private val RGB_D = doubleArrayOf(1.02117770275752, 0.9863077294280124, 0.9339605082802299)
        private val SCALED_FROM_LINRGB = arrayOf(
            doubleArrayOf(0.001200833568784504, 0.002389694492170889, 0.0002795742885861124),
            doubleArrayOf(0.0005891086651375999, 0.0029785502573438758, 0.0003270666104008398),
            doubleArrayOf(0.00010146692491640572, 0.0005364214359186694, 0.0032979401770712076))
        private val LINRGB_FROM_SCALED = arrayOf(
            doubleArrayOf(1373.2198709594231, -1100.4251190754821, -7.278681089101213),
            doubleArrayOf(-271.815969077903, 559.6580465940733, -32.46047482791194),
            doubleArrayOf(1.9622899599665666, -57.173814538844006, 308.7233197812385))
        private val K = doubleArrayOf(0.2126, 0.7152, 0.0722)
        private val PLANES = DoubleArray(255) { linear(it + 0.5) }

        private fun adapt(component: Double): Double {
            val f = (FL * abs(component) / 100).pow(0.42)
            return sign(component) * 400 * f / (f + 27.13)
        }
        private fun mul(v: DoubleArray, m: Array<DoubleArray>) = DoubleArray(3) { m[it][0] * v[0] + m[it][1] * v[1] + m[it][2] * v[2] }

        private fun byJ(hue: Double, chroma: Double, y: Double): Int {
            var j = sqrt(y) * 11
            val tInner = 1 / (1.64 - 0.29.pow(N)).pow(0.73)
            val p1 = 0.25 * (cos(hue + 2) + 3.8) * (50000.0 / 13) * NC * NBB
            val hSin = sin(hue); val hCos = cos(hue)
            repeat(5) { round ->
                val jn = j / 100
                val alpha = if (chroma == 0.0 || j == 0.0) 0.0 else chroma / sqrt(jn)
                val t = (alpha * tInner).pow(1 / 0.9)
                val p2 = AW * jn.pow(1 / C / Z) / NBB
                val gamma = 23 * (p2 + 0.305) * t / (23 * p1 + 11 * t * hCos + 108 * t * hSin)
                val a = gamma * hCos; val b = gamma * hSin
                val scaled = doubleArrayOf((460 * p2 + 451 * a + 288 * b) / 1403, (460 * p2 - 891 * a - 261 * b) / 1403, (460 * p2 - 220 * a - 6300 * b) / 1403)
                    .map { val v = abs(it); sign(it) * max(0.0, 27.13 * v / (400 - v)).pow(1 / 0.42) }.toDoubleArray()
                val lin = mul(scaled, LINRGB_FROM_SCALED)
                if (lin.any { it < 0 }) return 0
                val fnj = K[0] * lin[0] + K[1] * lin[1] + K[2] * lin[2]
                if (fnj <= 0) return 0
                if (round == 4 || abs(fnj - y) < 0.002) return if (lin.any { it > 100.01 }) 0 else argbOf(lin)
                j -= (fnj - y) * j / (2 * fnj)
            }
            return 0
        }

        private fun hueOf(lin: DoubleArray): Double {
            val s = mul(lin, SCALED_FROM_LINRGB)
            val r = adaptScaled(s[0]); val g = adaptScaled(s[1]); val b = adaptScaled(s[2])
            return atan2((r + g - 2 * b) / 9, (11 * r - 12 * g + b) / 11)
        }
        private fun adaptScaled(c: Double): Double { val f = abs(c).pow(0.42); return sign(c) * 400 * f / (f + 27.13) }
        private fun radians(a: Double) = (a + PI * 8) % (PI * 2)
        private fun cyclic(a: Double, b: Double, c: Double) = radians(b - a) < radians(c - a)
        private fun vertex(y: Double, n: Int): DoubleArray? {
            val p = if (n % 4 <= 1) 0.0 else 100.0
            val q = if (n % 2 == 0) 0.0 else 100.0
            val v = when {
                n < 4 -> doubleArrayOf((y - p * K[1] - q * K[2]) / K[0], p, q)
                n < 8 -> doubleArrayOf(q, (y - q * K[0] - p * K[2]) / K[1], p)
                else -> doubleArrayOf(p, q, (y - p * K[0] - q * K[1]) / K[2])
            }
            return v.takeIf { it.all { c -> c in 0.0..100.0 } }
        }
        private fun lerp(a: DoubleArray, t: Double, b: DoubleArray) = DoubleArray(3) { a[it] + (b[it] - a[it]) * t }

        private fun bisectToLimit(y: Double, target: Double): DoubleArray {
            var left: DoubleArray? = null; var right: DoubleArray? = null
            var leftHue = 0.0; var rightHue = 0.0; var uncut = true
            for (n in 0 until 12) {
                val mid = vertex(y, n) ?: continue
                val midHue = hueOf(mid)
                if (left == null) { left = mid; right = mid; leftHue = midHue; rightHue = midHue; continue }
                if (uncut || cyclic(leftHue, midHue, rightHue)) {
                    uncut = false
                    if (cyclic(leftHue, target, midHue)) { right = mid; rightHue = midHue } else { left = mid; leftHue = midHue }
                }
            }
            var l = left!!; var r = right!!
            for (axis in 0 until 3) {
                if (l[axis] == r[axis]) continue
                var lPlane: Int; var rPlane: Int
                if (l[axis] < r[axis]) { lPlane = floor(delinear(l[axis]) - 0.5).toInt(); rPlane = ceil(delinear(r[axis]) - 0.5).toInt() }
                else { lPlane = ceil(delinear(l[axis]) - 0.5).toInt(); rPlane = floor(delinear(r[axis]) - 0.5).toInt() }
                repeat(8) {
                    if (abs(rPlane - lPlane) <= 1) return@repeat
                    val mPlane = floor((lPlane + rPlane) / 2.0).toInt()
                    val mid = lerp(l, (PLANES[mPlane] - l[axis]) / (r[axis] - l[axis]), r)
                    val midHue = hueOf(mid)
                    if (cyclic(leftHue, target, midHue)) { r = mid; rPlane = mPlane } else { l = mid; leftHue = midHue; lPlane = mPlane }
                }
            }
            return DoubleArray(3) { (l[it] + r[it]) / 2 }
        }

        private fun linear(c: Number): Double { val n = c.toDouble() / 255; return (if (n <= 0.040449936) n / 12.92 else ((n + 0.055) / 1.055).pow(2.4)) * 100 }
        private fun delinear(c: Double): Double { val n = c / 100; return (if (n <= 0.0031308) n * 12.92 else 1.055 * n.pow(1 / 2.4) - 0.055) * 255 }
        private fun channel(c: Double) = delinear(c).roundToInt().coerceIn(0, 255)
        private fun argbOf(lin: DoubleArray) = (0xff shl 24) or (channel(lin[0]) shl 16) or (channel(lin[1]) shl 8) or channel(lin[2])
        private fun gray(tone: Double) = channel(yFromLstar(tone)).let { (0xff shl 24) or (it shl 16) or (it shl 8) or it }
    }
}

internal fun yFromLstar(l: Double): Double { val ft = (l + 16) / 116; val ft3 = ft * ft * ft; return 100 * (if (ft3 > 216.0 / 24389) ft3 else (116 * ft - 16) / (24389.0 / 27)) }
internal fun lstarFromY(y: Double): Double { val t = y / 100; return 116 * (if (t > 216.0 / 24389) cbrt(t) else (24389.0 / 27 * t + 16) / 116) - 16 }
/** WCAG contrast between two tones. */
internal fun toneContrast(a: Double, b: Double): Double { val ya = yFromLstar(a); val yb = yFromLstar(b); return (max(ya, yb) + 5) / (min(ya, yb) + 5) }

/** "#rrggbb" seed accent, or null for named accents. */
internal fun seedOf(accent: String): Int? =
    accent.takeIf { it.length == 7 && it[0] == '#' }?.substring(1)?.toIntOrNull(16)?.let { it or (0xff shl 24) }
internal fun seedHex(argb: Int) = "#%06x".format(argb and 0xffffff)

/**
 * Light and dark schemes from a seed, as Material's TonalSpot (2021 spec) does
 * when the seed has chroma 36 and tone 40: the same tones for every role. The
 * seed's own chroma scales every palette (light primary containers stay at
 * TonalSpot's 36 at most) and its tone sets the primary, which
 * moves only as far as 4.5:1 text on the surfaces and on-primary allows.
 * The desktop builds share these rules, so a seed looks the same everywhere.
 */
internal fun seedScheme(seed: Hct, dark: Boolean): ColorScheme {
    val h = seed.hue; val c = seed.chroma; val k = c / 36
    // Secondary turns a little off the seed, as Material's Vibrant scheme
    // does, so it reads as a partner colour, not a paler copy (as on Linux).
    val palettes = mapOf('P' to (h to c), 'S' to ((h + secondaryTurn(h)).mod(360.0) to min(20 * k, 32.0)), 'T' to ((h + 60).mod(360.0) to min(28 * k, 40.0)),
        'N' to (h to min(6.0, c / 6)), 'V' to (h to min(8.0, c * 2 / 9)), 'E' to (25.0 to 84.0))
    val light = seedPrimaryTone(seed.tone, false); val night = seedPrimaryTone(seed.tone, true)
    val primary = if (dark) night else light
    val roles = (if (dark) DARK_ROLES else LIGHT_ROLES).split(' ').mapIndexed { index, role ->
        val tone = when (index) { 0, 19 -> primary; 4 -> if (dark) light else night; else -> role.substring(1).toDouble() }
        val (hue, chroma) = palettes.getValue(role[0])
        // Light primary containers stay as soft as TonalSpot's.
        var chroma2 = if (role[0] == 'P' && tone >= 70 && index !in setOf(0, 4, 19)) min(chroma, 36.0) else chroma
        // Material's 2025 spec lifts the chroma of surface containers a little
        // (low x1.25, container x1.4, high x1.5), so panels carry the hue
        // without tinting the reading page.
        if (role[0] == 'N') chroma2 *= when (index) { 34 -> 1.25; 31 -> 1.4; 32 -> 1.5; else -> 1.0 }
        Color(Hct.solve(hue, chroma2, tone))
    }
    return schemeOfRoles(dark, roles)
}

/** Material's Vibrant secondary hue rotation (SchemeVibrant): degrees to turn for a seed hue in each band. */
internal fun secondaryTurn(hue: Double): Double {
    val hues = doubleArrayOf(0.0, 41.0, 61.0, 101.0, 131.0, 181.0, 251.0, 301.0, 360.0)
    val turns = doubleArrayOf(18.0, 15.0, 10.0, 12.0, 15.0, 18.0, 15.0, 12.0, 12.0)
    val h = hue.mod(360.0)
    for (i in 0 until hues.size - 1) if (h >= hues[i] && h < hues[i + 1]) return turns[i]
    return turns.last()
}

/** The named accents as seeds, the same hues as Linux; Reze red is the fallback. */
internal val NAMED_SEEDS = mapOf("red" to "#c42424", "blue" to "#386aaf", "green" to "#386a57", "violet" to "#7255a5", "rose" to "#a34569", "amber" to "#996300")
internal const val DEFAULT_SEED = "#c42424"
/** First-run accent: the Reze red palette, not the wallpaper (System stays a choice). */
internal const val DEFAULT_ACCENT = "red"
internal fun namedSeed(accent: String): Int? = seedOf(accent) ?: NAMED_SEEDS[accent]?.let(::seedOf)

/** Seed tone moved toward legibility: light primaries against tone 90 surfaces, dark against tone 22. */
internal fun seedPrimaryTone(tone: Double, dark: Boolean): Double {
    if (!dark) { var t = tone.coerceIn(10.0, 60.0); while (toneContrast(t, 90.0) < 4.5) t -= 0.5; return t }
    var t = (tone + 40).coerceIn(60.0, 95.0); while (toneContrast(t, 22.0) < 4.5 || toneContrast(t, 20.0) < 4.5) t += 0.5; return t
}

/** Keeps a seed's primary and on-primary at 4.5:1 on every surface. */
internal fun keepSeedReadable(scheme: ColorScheme, dark: Boolean): ColorScheme {
    val surfaces = listOf(scheme.surface, scheme.surfaceContainerLow, scheme.surfaceContainerHigh, scheme.surfaceContainerHighest)
    var primary = scheme.primary
    var hct = Hct.of(primary.toArgb())
    var tone = hct.tone
    while (surfaces.any { contrast(primary, it) < 4.5f } && tone in 1.0..99.0) { tone += if (dark) 1 else -1; primary = Color(Hct.solve(hct.hue, hct.chroma, tone)) }
    val onPrimary = if (contrast(scheme.onPrimary, primary) >= 4.5f) scheme.onPrimary else listOf(Color.White, Color(0xff111111)).maxBy { contrast(it, primary) }
    return scheme.copy(primary = primary, surfaceTint = primary, onPrimary = onPrimary)
}

// Role order of schemeOfRoles; palette letter and tone per role (TonalSpot, contrast 0).
private const val LIGHT_ROLES = "P40 P100 P90 P30 P80 S40 S100 S90 S30 T40 T100 T90 T30 N98 N10 N98 N10 V90 V30 P40 N20 N95 E40 E100 E90 E30 V50 V80 N0 N98 N87 N94 N92 N90 N96 N100 P90 P80 P10 P30 S90 S80 S10 S30 T90 T80 T10 T30"
private const val DARK_ROLES = "P80 P20 P30 P90 P40 S80 S20 S30 S90 T80 T20 T30 T90 N6 N90 N6 N90 V30 V80 P80 N90 N20 E80 E20 E30 E90 V60 V30 N0 N24 N6 N12 N17 N22 N10 N4 P90 P80 P10 P30 S90 S80 S10 S30 T90 T80 T10 T30"
