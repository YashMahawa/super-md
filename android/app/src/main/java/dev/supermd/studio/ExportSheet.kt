@file:OptIn(androidx.compose.material3.ExperimentalMaterial3Api::class, androidx.compose.material3.ExperimentalMaterial3ExpressiveApi::class)
package dev.supermd.studio

import dev.agichaos.reze.R

import android.content.Intent
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.Button
import androidx.compose.material3.ButtonDefaults
import androidx.compose.material3.FilterChip
import androidx.compose.material3.Icon
import androidx.compose.material.icons.rounded.Check
import androidx.compose.foundation.layout.size
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Switch
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.unit.dp
import androidx.compose.ui.res.stringResource
import org.json.JSONObject
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.role
import androidx.compose.ui.semantics.semantics

internal class NoteDestination(private val mime: String, private val preferred: () -> String): ActivityResultContracts.CreateDocument(mime) {
    override fun createIntent(context: android.content.Context, input: String): Intent {
        val expected = NativeExportFormat.fromMime(mime)
        val suggested = ExportFilename.suggestedName(input, expected)
        val location = preferred().takeIf { it.isNotBlank() }?.let { tree ->
            val uri=android.net.Uri.parse(tree)
            android.provider.DocumentsContract.buildDocumentUriUsingTree(uri, android.provider.DocumentsContract.getTreeDocumentId(uri))
        } ?: android.net.Uri.parse("content://com.android.externalstorage.documents/document/primary%3ADownload")
        return super.createIntent(context,suggested).putExtra(android.provider.DocumentsContract.EXTRA_INITIAL_URI,location)
    }
}

@Composable private fun PdfOptions(options: JSONObject, fonts: List<String> = emptyList(), update: (String, Any) -> Unit) {
    Choice(stringResource(R.string.paper), options.optString("pageSize", "a4"), listOf("a3" to "A3","a4" to "A4", "a5" to "A5","a6" to "A6","iso-b4" to "B4 (ISO)","iso-b5" to "B5 (ISO)","iso-b6" to "B6 (ISO)", "letter" to "Letter", "legal" to "Legal","tabloid" to "Tabloid","executive" to "Executive")) { update("pageSize", it) }
    FontChoice(stringResource(R.string.document_font), options.optString("fontFamily", "Manrope"), (listOf("Manrope","Roboto","Noto Sans","Noto Serif","JetBrains Mono","Libertinus Serif","New Computer Modern","DejaVu Sans Mono")+fonts).distinct().map {it to it}) { update("fontFamily", it) }
    StudySlider(label = { v -> Text(stringResource(R.string.margins_mm, v.toInt()), Modifier.padding(top = 16.dp)) }, value = options.optDouble("margin",18.0).toFloat(), onCommit = { update("margin", it.toInt()) }, valueRange = 4f..60f)
    StudySlider(label = { v -> Text(stringResource(R.string.font_size_pt, "%.1f".format(v))) }, value = options.optDouble("fontSize",10.0).toFloat(), onCommit = { update("fontSize", (it * 2).toInt() / 2.0) }, valueRange = 5f..24f)
    StudySlider(label = { v -> Text(stringResource(R.string.line_spacing, "%.2f".format(v))) }, value = options.optDouble("lineHeight",1.5).toFloat(), onCommit = { update("lineHeight", it.toDouble()) }, valueRange = .9f..2.2f)
    StudySlider(label = { v -> Text(stringResource(R.string.paragraph_spacing, "%.1f".format(v))) }, value = options.optDouble("paragraphSpacing",1.2).toFloat(), onCommit = { update("paragraphSpacing", it.toDouble()) }, valueRange = 0f..3f)
    SwitchRow(stringResource(R.string.page_numbers), options.optBoolean("pageNumbers",true)) { update("pageNumbers", it) }
    SwitchRow(stringResource(R.string.light_material_theme), options.optBoolean("themed",false)) { update("themed", it) }
    Text(stringResource(R.string.themed_pdf_description), style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant)
}

internal fun exportPrimaryActionLabel(format: String, sharing: Boolean): Int = when {
    sharing -> R.string.prepare_share
    format == "md" -> R.string.export_markdown
    format == "mdzip" || format == "obsidian" -> R.string.export_zip
    else -> R.string.choose_destination_export
}

@Composable internal fun ExportSettings(raw: String, onChange: (String) -> Unit, sharing: Boolean = false, fonts:List<String> = emptyList(), noteLocation: String = "", export: (String) -> Unit) {
    var format by rememberSaveable { mutableStateOf("pdf") }
    var forObsidian by rememberSaveable { mutableStateOf(false) }
    val outputFormat = if (format == "mdzip" && forObsidian) "obsidian" else format
    var options by remember(raw) { mutableStateOf(JSONObject(raw)) }
    fun update(key: String, value: Any) { options = JSONObject(options.toString()).put(key, value); onChange(options.toString()) }
    val directSaveCopy = stringResource(if (noteLocation.isBlank()) R.string.saves_to_downloads else R.string.saves_to_folder)
    Box(Modifier.fillMaxWidth(), contentAlignment = Alignment.TopCenter) {
        Column(Modifier.widthIn(max = 640.dp).fillMaxWidth()) {
            Column(Modifier.weight(1f, fill = false).fillMaxWidth().verticalScroll(rememberScrollState()).padding(horizontal = 24.dp)) {
                Text(stringResource(if (sharing) R.string.share_your_note else R.string.export_your_note), Modifier.semantics { heading() }, style = MaterialTheme.typography.headlineSmall)
                val formats = listOf("pdf" to stringResource(R.string.format_pdf), "md" to stringResource(R.string.format_markdown), "smd" to stringResource(R.string.format_smd), "mdzip" to stringResource(R.string.format_zip))
                Column(Modifier.fillMaxWidth().padding(vertical = 12.dp)) {
                    formats.chunked(2).forEach { row ->
                        Row(Modifier.fillMaxWidth()) {
                            row.forEach { (key, label) ->
                                FilterChip(selected = format == key, onClick = { format = key }, label = { Text(label) },
                                    // The chosen format reads clearly on every palette: filled, with a check.
                                    leadingIcon = if (format == key) ({ Icon(androidx.compose.material.icons.Icons.Rounded.Check, null, Modifier.size(18.dp)) }) else null,
                                    colors = androidx.compose.material3.FilterChipDefaults.filterChipColors(
                                        selectedContainerColor = MaterialTheme.colorScheme.primary,
                                        selectedLabelColor = MaterialTheme.colorScheme.onPrimary,
                                        selectedLeadingIconColor = MaterialTheme.colorScheme.onPrimary,
                                    ),
                                    modifier = Modifier.semantics { role = Role.RadioButton }.weight(1f).padding(horizontal = 4.dp, vertical = 2.dp).heightIn(min = 48.dp))
                            }
                        }
                    }
                }
                if (format == "pdf") {
                    Text(stringResource(R.string.export_pdf_description), style = MaterialTheme.typography.bodyMedium, modifier = Modifier.padding(bottom = 12.dp))
                    PdfOptions(options, fonts, ::update)
                } else if (format == "mdzip") {
                    Text(stringResource(if (forObsidian) R.string.export_obsidian_description else R.string.export_zip_description), style = MaterialTheme.typography.bodyMedium)
                    if (!sharing) Text(directSaveCopy, style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant, modifier = Modifier.padding(top = 8.dp))
                    SwitchRow(stringResource(R.string.format_obsidian_zip), forObsidian) { forObsidian = it }
                } else if (format == "md") {
                    Text(stringResource(R.string.export_md_description), style = MaterialTheme.typography.bodyMedium)
                    if (!sharing) Text(directSaveCopy, style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant, modifier = Modifier.padding(top = 8.dp))
                } else {
                    Text(stringResource(R.string.export_smd_title), style = MaterialTheme.typography.titleMedium)
                    Text(stringResource(R.string.export_smd_description), style = MaterialTheme.typography.bodyMedium, modifier = Modifier.padding(top = 12.dp))
                }
            }
            Button(onClick = { export(outputFormat) }, shapes = ButtonDefaults.shapes(), modifier = Modifier.fillMaxWidth().padding(horizontal = 24.dp, vertical = 16.dp).heightIn(min = 48.dp)) {
                Icon(painterResource(if (sharing) R.drawable.symbol_share else R.drawable.symbol_export), null)
                Text(stringResource(exportPrimaryActionLabel(outputFormat, sharing)), Modifier.padding(start = 8.dp))
            }
        }
    }
}
