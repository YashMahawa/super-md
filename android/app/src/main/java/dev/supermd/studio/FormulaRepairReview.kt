package dev.supermd.studio

import dev.agichaos.reze.R

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.selection.toggleable
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Checkbox
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.mutableStateListOf
import androidx.compose.runtime.remember
import androidx.compose.ui.Modifier
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.unit.dp
import org.json.JSONObject

@Composable
internal fun FormulaRepairReview(review: JSONObject, onDismiss: () -> Unit, onApply: (List<Int>) -> Unit) {
    val repairs = remember(review) {
        val items = review.getJSONArray("repairs")
        List(items.length(), items::getJSONObject)
    }
    val selected = remember(review) {
        mutableStateListOf<Int>().apply { addAll(repairs.map { it.getInt("index") }) }
    }
    AlertDialog(
        onDismissRequest = onDismiss,
        title = { Text(stringResource(R.string.repair_review_title)) },
        text = {
            Column(Modifier.heightIn(max = 440.dp).verticalScroll(rememberScrollState()),
                verticalArrangement = Arrangement.spacedBy(12.dp)) {
                repairs.forEach { repair ->
                    val index = repair.getInt("index")
                    val checked = index in selected
                    Row(Modifier.toggleable(value = checked, role = Role.Checkbox) {
                        if (it) selected.add(index) else selected.remove(index)
                    }) {
                        Checkbox(checked, onCheckedChange = null, modifier = Modifier.padding(end = 12.dp))
                        Column {
                            Text(repair.getString("reason"), style = MaterialTheme.typography.labelLarge)
                            Text(repair.getString("before"), fontFamily = FontFamily.Monospace,
                                color = MaterialTheme.colorScheme.onSurfaceVariant)
                            Text(repair.getString("after"), fontFamily = FontFamily.Monospace,
                                color = MaterialTheme.colorScheme.primary)
                        }
                    }
                }
                if (review.optBoolean("truncated")) Text(stringResource(R.string.repair_more_available))
            }
        },
        confirmButton = { TextButton(enabled = selected.isNotEmpty(), onClick = { onApply(selected.toList()) }) {
            Text(stringResource(R.string.repair_apply_selected))
        } },
        dismissButton = { TextButton(onClick = onDismiss) { Text(stringResource(R.string.cancel)) } },
    )
}
