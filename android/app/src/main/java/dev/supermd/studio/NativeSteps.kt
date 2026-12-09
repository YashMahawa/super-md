package dev.supermd.studio

import dev.agichaos.reze.R

import androidx.activity.compose.BackHandler
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.safeDrawingPadding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.pager.HorizontalPager
import androidx.compose.foundation.pager.rememberPagerState
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.filled.ArrowBack
import androidx.compose.material.icons.automirrored.filled.ArrowForward
import androidx.compose.material.icons.filled.Close
import androidx.compose.material3.FilledTonalIconButton
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.key
import androidx.compose.runtime.produceState
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.text.intl.LocaleList
import androidx.compose.ui.text.toUpperCase
import androidx.compose.material.icons.filled.Fullscreen
import androidx.compose.ui.draw.clip
import androidx.compose.ui.platform.LocalView
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.dp
import androidx.core.view.WindowCompat
import androidx.core.view.WindowInsetsCompat
import androidx.core.view.WindowInsetsControllerCompat
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import org.json.JSONObject

internal data class DeckStep(val label: String, val body: String)

internal data class StepDeck(val title: String, val intro: String, val steps: List<DeckStep>)

internal fun decodeStepDeck(deck: JSONObject): StepDeck? {
    val steps = deck.getJSONArray("steps")
    if (steps.length() == 0) return null
    return StepDeck(deck.getString("title"), deck.getString("intro"), List(steps.length()) { index ->
        val step = steps.getJSONObject(index)
        DeckStep(step.getString("label"), step.getString("body"))
    })
}

internal data class StepPresentation(val deck: StepDeck, val page: Int, val context: ReadContext)

@Composable
internal fun ReadStepFence(source: String, context: ReadContext, fallback: @Composable () -> Unit) {
    val deck = key(source) { produceState<Result<StepDeck?>?>(null) {
        value = withContext(Dispatchers.Default) {
            val result = NativeRender.edit(JSONObject().put("op", "steps").put("text", source).toString())
            Result.success(if (result == "null") null else decodeStepDeck(JSONObject(result)))
        }
    } }
    val result = deck.value
    if (result != null) {
        val parsed = result.getOrNull()
        if (parsed == null) fallback() else StepDeckContent(parsed, context, motion = context.motion)
    }
}

@Composable
internal fun StepPresenter(request: StepPresentation, motion: Boolean, onClose: () -> Unit) {
    val view = LocalView.current
    DisposableEffect(view) {
        val activity = view.context as? android.app.Activity
        val controller = activity?.let { WindowCompat.getInsetsController(it.window, view) }
        controller?.systemBarsBehavior = WindowInsetsControllerCompat.BEHAVIOR_SHOW_TRANSIENT_BARS_BY_SWIPE
        controller?.hide(WindowInsetsCompat.Type.systemBars())
        onDispose { controller?.show(WindowInsetsCompat.Type.systemBars()) }
    }
    BackHandler(onBack = onClose)
    val context = remember(request.context, motion) { request.context.copy(motion = request.context.motion && motion) }
    Surface(Modifier.fillMaxSize(), color = MaterialTheme.colorScheme.surface) {
        StepDeckContent(request.deck, context, request.page, onClose, motion)
    }
}

@Composable
private fun StepDeckContent(
    deck: StepDeck,
    context: ReadContext,
    initialPage: Int = 0,
    onClose: (() -> Unit)? = null,
    motion: Boolean = true,
) {
    val presenting = onClose != null
    val pager = rememberPagerState(initialPage = initialPage) { deck.steps.size }
    val scope = rememberCoroutineScope()
    val colors = MaterialTheme.colorScheme
    val modifier = if (presenting) Modifier.fillMaxSize().safeDrawingPadding() else Modifier.fillMaxWidth().padding(bottom = 12.dp)
    Surface(modifier, shape = if (presenting) MaterialTheme.shapes.extraSmall else androidx.compose.foundation.shape.RoundedCornerShape(16.dp),
        color = if (presenting) colors.surface else colors.surfaceContainerLow,
        border = if (presenting) null else androidx.compose.foundation.BorderStroke(1.dp, colors.outlineVariant)) {
        Column(Modifier.padding(if (presenting) 16.dp else 12.dp), verticalArrangement = Arrangement.spacedBy(10.dp)) {
            Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.SpaceBetween, verticalAlignment = Alignment.CenterVertically) {
                Text(deck.title, Modifier.weight(1f).semantics { heading() },
                    style = if (presenting) MaterialTheme.typography.titleLarge else MaterialTheme.typography.titleMedium,
                    fontWeight = androidx.compose.ui.text.font.FontWeight.SemiBold)
                Text(stringResource(R.string.step_counter, pager.currentPage + 1, deck.steps.size),
                    Modifier.clip(CircleShape).background(colors.primaryContainer).padding(horizontal = 10.dp, vertical = 3.dp),
                    style = MaterialTheme.typography.labelLarge, color = colors.onPrimaryContainer)
                if (onClose != null) FilledTonalIconButton(onClick = onClose) {
                    Icon(Icons.Filled.Close, stringResource(R.string.close))
                } else context.presentSteps?.let { present ->
                    androidx.compose.material3.IconButton(onClick = { present(StepPresentation(deck, pager.currentPage, context)) }) {
                        Icon(Icons.Filled.Fullscreen, stringResource(R.string.present_steps))
                    }
                }
            }
            if (!presenting && deck.intro.isNotEmpty()) ReadStepMarkdown(deck.intro, context)
            HorizontalPager(
                state = pager,
                modifier = if (presenting) Modifier.weight(1f) else Modifier.heightIn(max = 560.dp),
                verticalAlignment = Alignment.Top,
            ) { index ->
                val step = deck.steps[index]
                Column(Modifier.fillMaxWidth().then(if (presenting) Modifier.fillMaxSize() else Modifier)
                    .verticalScroll(rememberScrollState()).padding(vertical = 4.dp)) {
                    // As on Linux: a small accent "STEP n" over the step's title.
                    Text(stringResource(R.string.step_label, index + 1).toUpperCase(LocaleList.current),
                        style = MaterialTheme.typography.labelMedium, color = colors.primary,
                        letterSpacing = androidx.compose.ui.unit.TextUnit(1.2f, androidx.compose.ui.unit.TextUnitType.Sp))
                    if (step.label.isNotBlank()) Text(step.label, Modifier.semantics { heading() }.padding(top = 2.dp, bottom = 8.dp),
                        style = MaterialTheme.typography.headlineSmall, color = colors.onSurface)
                    ReadStepMarkdown(step.body, context)
                }
            }
            fun navigate(page: Int) {
                scope.launch { if (motion) pager.animateScrollToPage(page) else pager.scrollToPage(page) }
            }
            Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.SpaceBetween, verticalAlignment = Alignment.CenterVertically) {
                FilledTonalIconButton(onClick = { navigate(pager.currentPage - 1) }, enabled = pager.currentPage > 0) {
                    Icon(Icons.AutoMirrored.Filled.ArrowBack, stringResource(R.string.previous_step))
                }
                Column(horizontalAlignment = Alignment.CenterHorizontally, verticalArrangement = Arrangement.spacedBy(5.dp)) {
                    if (deck.steps.size > 1) Row(horizontalArrangement = Arrangement.spacedBy(4.dp), verticalAlignment = Alignment.CenterVertically) {
                        val firstDot = (pager.currentPage - 4).coerceIn(0, (deck.steps.size - 9).coerceAtLeast(0))
                        repeat(minOf(9, deck.steps.size)) { dot ->
                            val current = firstDot + dot == pager.currentPage
                            Box(Modifier.size(if (current) 8.dp else 6.dp)
                                .background(if (current) colors.primary else colors.outlineVariant, CircleShape))
                        }
                    }
                }
                FilledTonalIconButton(onClick = { navigate(pager.currentPage + 1) }, enabled = pager.currentPage < deck.steps.lastIndex) {
                    Icon(Icons.AutoMirrored.Filled.ArrowForward, stringResource(R.string.next_step))
                }
            }
        }
    }
}
