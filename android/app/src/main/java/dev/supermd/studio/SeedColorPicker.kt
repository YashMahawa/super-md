package dev.supermd.studio

import dev.agichaos.reze.R

import androidx.compose.animation.core.Animatable
import androidx.compose.animation.core.FastOutSlowInEasing
import androidx.compose.animation.core.Spring
import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.animation.core.snap
import androidx.compose.animation.core.spring
import androidx.compose.animation.core.tween
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.interaction.collectIsPressedAsState
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.selection.selectable
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.Check
import androidx.compose.material3.ColorScheme
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Slider
import androidx.compose.material3.SliderState
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.scale
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.luminance
import androidx.compose.ui.graphics.toArgb
import androidx.compose.ui.platform.LocalLayoutDirection
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.stateDescription
import androidx.compose.ui.text.input.KeyboardCapitalization
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.unit.LayoutDirection
import androidx.compose.ui.unit.dp
import kotlin.math.abs
import kotlin.math.roundToInt

/** Seeds offered as one-tap starting points: the built-in accents, then a few more hues. */
internal val SUGGESTED_SEEDS = listOf("#386aaf", "#7255a5", "#a34569", "#996300", "#386a57", "#00696e", "#b3261e", "#6750a4", "#5b6300")

/** The colours a seed gives on screen: TonalSpot roles, the study paper tint in light, and 4.5:1 text. */
internal fun seedColors(seed: Int, dark: Boolean): ColorScheme {
    var scheme = seedScheme(Hct.of(seed), dark)
    if (!dark) scheme = studyLightColors(scheme)
    return keepSeedReadable(scheme, dark)
}

/** A seed near the current theme's primary, at the tone Material uses for light primaries. */
internal fun seedNear(color: Color): String = Hct.of(color.toArgb()).let { seedHex(Hct.solve(it.hue, it.chroma.coerceAtLeast(16.0), 40.0)) }

@Composable internal fun SeedColorPicker(accent: String, motion: Boolean, onApply: (String) -> Unit, onReset: () -> Unit) {
    val seed = seedOf(accent) ?: return
    // Requested values: chroma beyond sRGB stays where the finger put it until release.
    var hct by remember(accent) { mutableStateOf(Hct.of(seed)) }
    val shown = hct.argb
    val commit = { onApply(seedHex(hct.argb)) }
    Column(verticalArrangement = Arrangement.spacedBy(4.dp)) {
        SeedPreview(shown)
        val stopTone = hct.tone.coerceIn(35.0, 75.0); val stopChroma = hct.chroma.coerceAtLeast(30.0)
        SeedSlider(stringResource(R.string.seed_hue), stringResource(R.string.seed_degrees, hct.hue.roundToInt()), hct.hue.toFloat(), 0f..359f,
            List(13) { Color(Hct.solve(it * 30.0, stopChroma, stopTone)) }, Color(shown), motion, { hct = hct.copy(hue = it.toDouble()) }, commit)
        SeedSlider(stringResource(R.string.seed_chroma), "${Hct.of(shown).chroma.roundToInt()}", hct.chroma.toFloat(), 0f..120f,
            List(9) { Color(Hct.solve(hct.hue, it * 15.0, stopTone)) }, Color(shown), motion, { hct = hct.copy(chroma = it.toDouble()) }, commit)
        SeedSlider(stringResource(R.string.seed_tone), "${hct.tone.roundToInt()}", hct.tone.toFloat(), 0f..100f,
            List(11) { Color(Hct.solve(hct.hue, hct.chroma, it * 10.0)) }, Color(shown), motion, { hct = hct.copy(tone = it.toDouble()) }, commit)
        // The hint names the primary tone of the mode on screen: dark primaries start at seed tone + 40 (TonalSpot).
        val dark = MaterialTheme.colorScheme.surface.luminance() < .5f
        val adjusted = seedPrimaryTone(hct.tone, dark)
        if (abs(adjusted - (if (dark) hct.tone + 40 else hct.tone)) >= 1) Text(stringResource(R.string.seed_adjusted, adjusted.roundToInt()), style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant)
        Text(stringResource(R.string.seed_suggestions), style = MaterialTheme.typography.titleSmall, modifier = Modifier.padding(top = 8.dp))
        Row(Modifier.horizontalScroll(rememberScrollState()), horizontalArrangement = Arrangement.spacedBy(4.dp)) {
            SUGGESTED_SEEDS.forEach { hex -> SeedSwatch(hex, selected = accent.equals(hex, true), motion = motion) { onApply(hex) } }
        }
        Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            var text by remember(accent) { mutableStateOf(accent) }
            val valid = seedOf(text.trim().let { if (it.startsWith("#")) it else "#$it" }.lowercase()) != null
            OutlinedTextField(text, { value ->
                text = value.take(7)
                val hex = value.trim().let { if (it.startsWith("#")) it else "#$it" }.lowercase()
                if (seedOf(hex) != null && !hex.equals(accent, true)) onApply(hex)
            }, Modifier.weight(1f), singleLine = true, label = { Text(stringResource(R.string.seed_hex)) }, isError = !valid,
                supportingText = if (valid) null else ({ Text(stringResource(R.string.seed_hex_invalid)) }),
                keyboardOptions = KeyboardOptions(capitalization = KeyboardCapitalization.None, keyboardType = KeyboardType.Ascii, autoCorrectEnabled = false))
            TextButton(onReset, Modifier.height(48.dp)) { Text(stringResource(R.string.seed_reset)) }
        }
    }
}

@Composable private fun SeedPreview(seed: Int) {
    Row(Modifier.fillMaxWidth().semantics(mergeDescendants = true) {}, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
        listOf(false to R.string.theme_light, true to R.string.theme_dark).forEach { (dark, name) ->
            val s = remember(seed, dark) { seedColors(seed, dark) }
            Surface(Modifier.weight(1f), shape = RoundedCornerShape(20.dp), color = s.surface, contentColor = s.onSurface, border = androidx.compose.foundation.BorderStroke(1.dp, s.outlineVariant)) {
                Column(Modifier.padding(12.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
                    Text(stringResource(name), style = MaterialTheme.typography.titleSmall, color = s.onSurface)
                    Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                        Box(Modifier.clip(CircleShape).background(s.primary).padding(horizontal = 14.dp, vertical = 6.dp)) { Text("Aa", color = s.onPrimary, style = MaterialTheme.typography.labelLarge) }
                        Box(Modifier.clip(CircleShape).background(s.secondaryContainer).padding(horizontal = 10.dp, vertical = 6.dp)) { Text("Aa", color = s.onSecondaryContainer, style = MaterialTheme.typography.labelLarge) }
                        Box(Modifier.size(16.dp).clip(CircleShape).background(s.tertiary))
                    }
                    Text("Aa", color = s.primary, style = MaterialTheme.typography.bodyLarge)
                }
            }
        }
    }
}

@OptIn(ExperimentalMaterial3Api::class)
@Composable private fun SeedSlider(label: String, value: String, current: Float, range: ClosedFloatingPointRange<Float>, stops: List<Color>, thumbColor: Color,
                                   motion: Boolean, onChange: (Float) -> Unit, onCommit: () -> Unit) {
    val state = remember(range) { SliderState(current.coerceIn(range), 0, range) }
    LaunchedEffect(current) { if (!state.isDragging) state.value = current.coerceIn(range) }
    val interaction = remember { MutableInteractionSource() }
    val pressed by interaction.collectIsPressedAsState()
    val grow by animateFloatAsState(if (pressed || state.isDragging) 1.35f else 1f,
        if (motion) spring(Spring.DampingRatioMediumBouncy, Spring.StiffnessMedium) else snap(), label = "thumb")
    val rtl = LocalLayoutDirection.current == LayoutDirection.Rtl
    Row(verticalAlignment = Alignment.CenterVertically, modifier = Modifier.padding(top = 4.dp).clearAndSetSemantics {}) {
        Text(label, style = MaterialTheme.typography.labelLarge, modifier = Modifier.weight(1f))
        Text(value, style = MaterialTheme.typography.labelLarge, color = MaterialTheme.colorScheme.onSurfaceVariant)
    }
    Slider(state, { state.value = it; onChange(it) }, Modifier.fillMaxWidth().semantics { contentDescription = label; stateDescription = value },
        onValueChangeFinished = onCommit, interactionSource = interaction,
        thumb = {
            Box(Modifier.size(28.dp).scale(grow).clip(CircleShape).background(thumbColor)
                .border(3.dp, MaterialTheme.colorScheme.surface, CircleShape).border(1.dp, MaterialTheme.colorScheme.outline, CircleShape))
        },
        track = { Box(Modifier.fillMaxWidth().height(14.dp).clip(CircleShape).background(Brush.horizontalGradient(if (rtl) stops.reversed() else stops))) })
}

@Composable private fun SeedSwatch(hex: String, selected: Boolean, motion: Boolean, onClick: () -> Unit) {
    val color = Color(seedOf(hex)!!)
    val ring by animateFloatAsState(if (selected) 0.78f else 1f, if (motion) spring(Spring.DampingRatioMediumBouncy, Spring.StiffnessMedium) else snap(), label = "swatch")
    val description = stringResource(R.string.seed_swatch, hex)
    Box(Modifier.size(48.dp).clip(CircleShape).selectable(selected, role = Role.RadioButton, onClick = onClick).semantics { contentDescription = description },
        contentAlignment = Alignment.Center) {
        if (selected) Box(Modifier.size(40.dp).border(2.dp, MaterialTheme.colorScheme.onSurface, CircleShape))
        Box(Modifier.size(40.dp).scale(ring).clip(CircleShape).background(color), contentAlignment = Alignment.Center) {
            if (selected) Icon(Icons.Filled.Check, null, tint = if (contrast(Color.White, color) >= 4.5f) Color.White else Color.Black, modifier = Modifier.size(20.dp))
        }
    }
}

/** Fades from the previous scheme to the new one when the accent changes, so there is no flash. */
@Composable internal fun fadedScheme(target: ColorScheme, accent: String, dark: Boolean, motion: Boolean): ColorScheme {
    val fade = remember { SchemeFade(target, target, accent) }
    if (target !== fade.to) {
        if (accent != fade.accent && motion) { fade.from = fade.shown; fade.generation++ } else fade.from = target
        fade.to = target; fade.accent = accent
    }
    val progress = remember(fade.generation) { Animatable(if (fade.generation == 0) 1f else 0f) }
    LaunchedEffect(progress) { progress.animateTo(1f, tween(400, easing = FastOutSlowInEasing)) }
    val p = progress.value
    fade.shown = if (p >= 1f) fade.to else lerpScheme(fade.from, fade.to, p, dark)
    return fade.shown
}

private class SchemeFade(var from: ColorScheme, var to: ColorScheme, var accent: String) { var shown: ColorScheme = to; var generation = 0 }
