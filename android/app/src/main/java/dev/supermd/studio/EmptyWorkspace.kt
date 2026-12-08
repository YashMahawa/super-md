@file:OptIn(androidx.compose.material3.ExperimentalMaterial3ExpressiveApi::class)

package dev.supermd.studio

import dev.agichaos.reze.R

import androidx.compose.animation.core.Spring
import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.animation.core.spring
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.rounded.Add
import androidx.compose.material.icons.rounded.Description
import androidx.compose.material.icons.rounded.FolderOpen
import androidx.compose.material3.Button
import androidx.compose.material3.ButtonDefaults
import androidx.compose.material3.FilledTonalButton
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialShapes
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.toShape
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.semantics

/**
 * What the reading pane shows with every tab closed: an expressive shape,
 * one line of guidance and the three ways to start. Static once settled, so
 * it draws nothing while idle.
 */
@Composable
internal fun EmptyWorkspace(chromeHeight: Dp, motion: Boolean, onNew: () -> Unit, onOpen: () -> Unit, onFolder: () -> Unit) {
    val palette = MaterialTheme.colorScheme
    var shown by remember { mutableStateOf(!motion) }
    LaunchedEffect(Unit) { shown = true }
    val scale by animateFloatAsState(if (shown) 1f else .8f, if (motion) spring(Spring.DampingRatioMediumBouncy, Spring.StiffnessLow) else androidx.compose.animation.core.snap(), label = "Empty state")
    Box(Modifier.fillMaxSize().background(palette.surface).verticalScroll(rememberScrollState()).padding(top = chromeHeight), contentAlignment = Alignment.Center) {
        Column(Modifier.widthIn(max = 420.dp).padding(32.dp), horizontalAlignment = Alignment.CenterHorizontally) {
            Box(Modifier.size(120.dp).graphicsLayer { scaleX = scale; scaleY = scale }.clip(MaterialShapes.Cookie9Sided.toShape())
                .background(palette.primary), contentAlignment = Alignment.Center) {
                Icon(Icons.Rounded.Description, null, Modifier.size(52.dp), tint = palette.onPrimary)
            }
            Spacer(Modifier.height(28.dp))
            Text(stringResource(R.string.no_note_open), Modifier.semantics { heading() }, style = MaterialTheme.typography.headlineSmall, color = palette.onSurface)
            Spacer(Modifier.height(8.dp))
            Text(stringResource(R.string.empty_description), style = MaterialTheme.typography.bodyLarge,
                color = palette.onSurfaceVariant, textAlign = TextAlign.Center)
            Spacer(Modifier.height(28.dp))
            Column(verticalArrangement = Arrangement.spacedBy(8.dp), horizontalAlignment = Alignment.CenterHorizontally) {
                Button(onClick = onNew, contentPadding = ButtonDefaults.MediumContentPadding) {
                    Icon(Icons.Rounded.Add, null, Modifier.size(ButtonDefaults.IconSize)); Spacer(Modifier.size(ButtonDefaults.IconSpacing)); Text(stringResource(R.string.new_note))
                }
                FilledTonalButton(onClick = onOpen) {
                    Icon(Icons.Rounded.Description, null, Modifier.size(ButtonDefaults.IconSize)); Spacer(Modifier.size(ButtonDefaults.IconSpacing)); Text(stringResource(R.string.open_file))
                }
                TextButton(onClick = onFolder) {
                    Icon(Icons.Rounded.FolderOpen, null, Modifier.size(ButtonDefaults.IconSize)); Spacer(Modifier.size(ButtonDefaults.IconSpacing)); Text(stringResource(R.string.browse_folders))
                }
            }
        }
    }
}
