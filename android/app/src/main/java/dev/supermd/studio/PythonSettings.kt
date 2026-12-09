package dev.supermd.studio

import android.app.Application
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material3.FilterChip
import androidx.compose.material3.FilledTonalButton
import androidx.compose.material3.LinearProgressIndicator
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.unit.dp
import dev.agichaos.reze.R

/** Settings › Python: the packages code blocks can use, added only on request. */
@OptIn(ExperimentalLayoutApi::class)
@Composable internal fun PythonSettings() {
    val app = LocalContext.current.applicationContext as Application
    val state by PythonPackages.state.collectAsState()
    LaunchedEffect(Unit) { PythonPackages.refresh(app) }
    var spec by rememberSaveable { mutableStateOf("") }
    var details by remember { mutableStateOf(false) }
    val busy = state.busy != null
    val muted = MaterialTheme.colorScheme.onSurfaceVariant
    Column(verticalArrangement = Arrangement.spacedBy(10.dp)) {
        Text(stringResource(R.string.python_intro), style = MaterialTheme.typography.bodyMedium)
        Text(stringResource(R.string.python_packages), Modifier.semantics { heading() }, style = MaterialTheme.typography.titleSmall)
        Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            OutlinedTextField(
                spec, { spec = it }, Modifier.weight(1f), singleLine = true, enabled = !busy,
                placeholder = { Text(stringResource(R.string.python_package_hint)) },
                keyboardOptions = KeyboardOptions(imeAction = ImeAction.Done),
                keyboardActions = KeyboardActions(onDone = { PythonPackages.run(app, PythonPackages.Job.Install, spec) }),
            )
            FilledTonalButton(onClick = { PythonPackages.run(app, PythonPackages.Job.Install, spec) }, enabled = !busy && spec.isNotBlank()) {
                Text(stringResource(R.string.python_install))
            }
        }
        Text(stringResource(R.string.python_popular), style = MaterialTheme.typography.labelLarge, color = muted)
        FlowRow(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            PythonPackages.popular.forEach { name ->
                val have = state.packages.any { it.first.equals(name, ignoreCase = true) }
                FilterChip(
                    selected = have, enabled = !busy,
                    onClick = { if (!have) PythonPackages.run(app, PythonPackages.Job.Install, name) },
                    label = { Text(if (have) stringResource(R.string.python_installed_check, name) else name) },
                )
            }
        }
        state.busy?.let { (job, name) ->
            Text(stringResource(when (job) {
                PythonPackages.Job.Install -> R.string.python_installing
                PythonPackages.Job.Update -> R.string.python_updating
                PythonPackages.Job.Remove -> R.string.python_removing
            }, name))
            LinearProgressIndicator(Modifier.fillMaxWidth())
        }
        state.outcome?.let { outcome ->
            Text(
                if (outcome.ok) stringResource(when (outcome.job) {
                    PythonPackages.Job.Install -> R.string.python_installed_done
                    PythonPackages.Job.Update -> R.string.python_updated_done
                    PythonPackages.Job.Remove -> R.string.python_removed_done
                }, outcome.name) else stringResource(R.string.python_install_failed, outcome.name),
                color = if (outcome.ok) MaterialTheme.colorScheme.onSurface else MaterialTheme.colorScheme.error,
            )
            if (outcome.details.isNotBlank()) {
                TextButton(onClick = { details = !details }) {
                    Text(stringResource(if (details) R.string.python_hide_details else R.string.python_show_details))
                }
                if (details) Text(outcome.details, fontFamily = FontFamily.Monospace, style = MaterialTheme.typography.bodySmall, color = muted)
            }
        }
        Text(stringResource(R.string.python_installed, state.packages.size), Modifier.semantics { heading() }, style = MaterialTheme.typography.titleSmall)
        if (state.loaded && state.packages.isEmpty()) Text(stringResource(R.string.python_none_installed), color = muted)
        state.packages.forEach { (name, version) ->
            Row(verticalAlignment = Alignment.CenterVertically) {
                Column(Modifier.weight(1f)) {
                    Text(name, style = MaterialTheme.typography.bodyLarge)
                    Text(version, style = MaterialTheme.typography.bodySmall, color = muted)
                }
                TextButton(onClick = { PythonPackages.run(app, PythonPackages.Job.Update, name) }, enabled = !busy) { Text(stringResource(R.string.python_update)) }
                TextButton(onClick = { PythonPackages.run(app, PythonPackages.Job.Remove, name) }, enabled = !busy) { Text(stringResource(R.string.python_remove)) }
            }
        }
    }
}
