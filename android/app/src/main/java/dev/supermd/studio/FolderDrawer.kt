@file:OptIn(
    androidx.compose.foundation.ExperimentalFoundationApi::class,
    androidx.compose.material3.ExperimentalMaterial3Api::class,
)

package dev.supermd.studio

import dev.agichaos.reze.R

import android.net.Uri
import android.provider.DocumentsContract
import androidx.compose.foundation.combinedClickable
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.lazy.LazyListScope
import androidx.compose.foundation.lazy.items
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.rounded.ArrowBack
import androidx.compose.material.icons.automirrored.rounded.MenuBook
import androidx.compose.material.icons.automirrored.rounded.KeyboardArrowRight
import androidx.compose.material.icons.rounded.*
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.stateDescription
import androidx.compose.ui.hapticfeedback.HapticFeedbackType
import androidx.compose.ui.platform.LocalHapticFeedback
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.res.stringResource

internal enum class CreateFolderItemKind { MARKDOWN_NOTE, PORTABLE_NOTE, SUBFOLDER }

internal data class CreateFolderRequest(val parentRelative: String, val initialKind: CreateFolderItemKind)

internal fun friendlyTreeFolderLabel(folderUriRaw: String?): String {
    if (folderUriRaw.isNullOrBlank()) return ""
    val parsed = runCatching { Uri.parse(folderUriRaw) }.getOrNull() ?: return ""
    val treeId = runCatching { DocumentsContract.getTreeDocumentId(parsed) }.getOrNull()
    val candidate = treeId?.substringAfterLast(':')?.trim('/')?.substringAfterLast('/')
        ?: Uri.decode(folderUriRaw.substringAfterLast('/'))
    return candidate.takeIf { it.isNotBlank() }.orEmpty()
}

@Composable
internal fun FolderDrawerHeader(
    folderUriRaw: String,
    folderRelative: String,
    onNavigateRelative: (String) -> Unit,
    onRequestCreate: (CreateFolderRequest) -> Unit,
    onCloseFolder: () -> Unit,
    onCollapseAll: (() -> Unit)? = null,
) {
    var createMenuOpen by remember { mutableStateOf(false) }
    val fallbackLabel = stringResource(R.string.open_folder)
    val rootLabel = remember(folderUriRaw, fallbackLabel) { friendlyTreeFolderLabel(folderUriRaw).ifEmpty { fallbackLabel } }
    val currentTitle = if (folderRelative.isEmpty()) rootLabel else folderRelative.substringAfterLast('/')

    Surface(
        color = MaterialTheme.colorScheme.surfaceContainerHigh,
        shape = MaterialTheme.shapes.medium,
        modifier = Modifier.fillMaxWidth().padding(top = 8.dp, bottom = 4.dp),
    ) {
        Column(Modifier.fillMaxWidth().padding(horizontal = 12.dp, vertical = 8.dp)) {
            Row(verticalAlignment = Alignment.CenterVertically, modifier = Modifier.fillMaxWidth()) {
                if (folderRelative.isNotEmpty()) {
                    IconButton(onClick = { onNavigateRelative(parentRelativePath(folderRelative)) }, modifier = Modifier.size(48.dp)) {
                        Icon(Icons.AutoMirrored.Rounded.ArrowBack, contentDescription = stringResource(R.string.navigate_up))
                    }
                } else {
                    Icon(Icons.Rounded.FolderOpen, contentDescription = null, tint = MaterialTheme.colorScheme.primary, modifier = Modifier.padding(end = 8.dp).size(20.dp))
                }
                Column(Modifier.weight(1f)) {
                    Text(currentTitle, style = MaterialTheme.typography.titleSmall, fontWeight = FontWeight.SemiBold, maxLines = 1, overflow = TextOverflow.Ellipsis)
                    if (folderRelative.isNotEmpty()) {
                        Text("$rootLabel / $folderRelative", style = MaterialTheme.typography.labelSmall, color = MaterialTheme.colorScheme.onSurfaceVariant, maxLines = 1, overflow = TextOverflow.Ellipsis)
                    }
                }
                Box {
                    IconButton(onClick = { createMenuOpen = true }, modifier = Modifier.size(48.dp)) {
                        Icon(Icons.Rounded.Add, contentDescription = stringResource(R.string.create_in_folder))
                    }
                    DropdownMenu(expanded = createMenuOpen, onDismissRequest = { createMenuOpen = false }) {
                        DropdownMenuItem(
                            text = { Text(stringResource(R.string.new_md_note_menu)) },
                            leadingIcon = { Icon(Icons.Rounded.Description, null) },
                            onClick = { createMenuOpen = false; onRequestCreate(CreateFolderRequest(folderRelative, CreateFolderItemKind.MARKDOWN_NOTE)) },
                        )
                        DropdownMenuItem(
                            text = { Text(stringResource(R.string.new_smd_note_menu)) },
                            leadingIcon = { Icon(Icons.Rounded.Inventory2, null) },
                            onClick = { createMenuOpen = false; onRequestCreate(CreateFolderRequest(folderRelative, CreateFolderItemKind.PORTABLE_NOTE)) },
                        )
                        DropdownMenuItem(
                            text = { Text(stringResource(R.string.new_subfolder)) },
                            leadingIcon = { Icon(Icons.Rounded.CreateNewFolder, null) },
                            onClick = { createMenuOpen = false; onRequestCreate(CreateFolderRequest(folderRelative, CreateFolderItemKind.SUBFOLDER)) },
                        )
                    }
                }
                if (onCollapseAll != null) IconButton(onClick = onCollapseAll, modifier = Modifier.size(48.dp)) {
                    Icon(Icons.Rounded.UnfoldLess, contentDescription = stringResource(R.string.collapse_all_folders))
                }
                IconButton(onClick = onCloseFolder, modifier = Modifier.size(48.dp)) {
                    Icon(Icons.Rounded.Close, contentDescription = stringResource(R.string.close_folder))
                }
            }
            if (folderRelative.isNotEmpty()) {
                val parentRel = parentRelativePath(folderRelative)
                Row(horizontalArrangement = Arrangement.spacedBy(8.dp), verticalAlignment = Alignment.CenterVertically) {
                    if (parentRel.isNotEmpty()) {
                        TextButton(
                            onClick = { onNavigateRelative(parentRel) },
                            contentPadding = PaddingValues(horizontal = 4.dp, vertical = 0.dp),
                        ) {
                            Text(stringResource(R.string.up_to, parentRel.substringAfterLast('/')), style = MaterialTheme.typography.labelMedium)
                        }
                    }
                    TextButton(
                        onClick = { onNavigateRelative("") },
                        contentPadding = PaddingValues(horizontal = 4.dp, vertical = 0.dp),
                    ) {
                        Text(stringResource(R.string.folder_root), style = MaterialTheme.typography.labelMedium)
                    }
                }
            }
        }
    }
}

internal fun LazyListScope.folderFileItems(
    rows: List<FolderRow>,
    activeUri: String?,
    onActivate: (FileEntry) -> Unit,
    onCreateInFolder: (CreateFolderRequest) -> Unit,
    onRename: (FileEntry) -> Unit,
    onToggle: (FileEntry) -> Unit,
    onOpenFolder: (FileEntry) -> Unit,
) {
    items(rows, key = { "file:${it.entry.relative}:${it.entry.uri}" }) { row ->
        val entry = row.entry
        var menuExpanded by remember { mutableStateOf(false) }
        val turn by androidx.compose.animation.core.animateFloatAsState(if (row.expanded) 90f else 0f, label = "Folder chevron")
        val haptics = LocalHapticFeedback.current
        val isActive = !entry.directory && activeUri != null && entry.uri.isNotEmpty() && sameDocument(Uri.parse(activeUri), Uri.parse(entry.uri))
        val expandedLabel = stringResource(R.string.folder_expanded)
        val collapsedLabel = stringResource(R.string.folder_collapsed)

        Box(Modifier.fillMaxWidth()) {
            ListItem(
                leadingContent = {
                    Icon(
                        imageVector = if (entry.directory) (if (row.expanded) Icons.Rounded.FolderOpen else Icons.Rounded.Folder) else Icons.Rounded.Description,
                        contentDescription = null,
                        tint = if (isActive || entry.directory) MaterialTheme.colorScheme.primary else MaterialTheme.colorScheme.onSurfaceVariant,
                        // Nesting shows as an indent of the icon, not a shifted row.
                        modifier = Modifier.padding(start = (row.depth * 18).dp),
                    )
                },
                trailingContent = {
                    Row(verticalAlignment = Alignment.CenterVertically) {
                        IconButton(onClick = { menuExpanded = true }, modifier = Modifier.size(48.dp)) {
                            Icon(Icons.Rounded.MoreVert, contentDescription = stringResource(R.string.actions_for, entry.name), modifier = Modifier.size(18.dp))
                        }
                        if (entry.directory) Icon(Icons.AutoMirrored.Rounded.KeyboardArrowRight, contentDescription = null,
                            modifier = Modifier.size(18.dp).graphicsLayer { rotationZ = turn })
                        else Icon(Icons.AutoMirrored.Rounded.MenuBook, contentDescription = null, modifier = Modifier.size(18.dp))
                    }
                },
                colors = ListItemDefaults.colors(containerColor = if (isActive) MaterialTheme.colorScheme.secondaryContainer.copy(alpha = 0.45f) else androidx.compose.ui.graphics.Color.Transparent),
                modifier = Modifier.fillMaxWidth().heightIn(min = 48.dp).clip(MaterialTheme.shapes.large)
                    .semantics { if (entry.directory) stateDescription = if (row.expanded) expandedLabel else collapsedLabel }
                    .combinedClickable(
                    onClick = { if (entry.directory) onToggle(entry) else onActivate(entry) },
                    onLongClick = { haptics.performHapticFeedback(HapticFeedbackType.LongPress); menuExpanded = true },
                ),
            ) {
                Text(entry.name, maxLines = 1, overflow = TextOverflow.Ellipsis, fontWeight = if (isActive) FontWeight.SemiBold else FontWeight.Normal)
            }

            DropdownMenu(expanded = menuExpanded, onDismissRequest = { menuExpanded = false }) {
                DropdownMenuItem(
                    text = { Text(stringResource(if (entry.directory) R.string.open_folder else R.string.open_note)) },
                    leadingIcon = { Icon(if (entry.directory) Icons.Rounded.FolderOpen else Icons.AutoMirrored.Rounded.MenuBook, null) },
                    onClick = { menuExpanded = false; if (entry.directory) onOpenFolder(entry) else onActivate(entry) },
                )
                if (entry.directory) {
                    HorizontalDivider()
                    DropdownMenuItem(
                        text = { Text(stringResource(R.string.new_md_note_menu)) },
                        leadingIcon = { Icon(Icons.Rounded.Description, null) },
                        onClick = { menuExpanded = false; onCreateInFolder(CreateFolderRequest(entry.relative, CreateFolderItemKind.MARKDOWN_NOTE)) },
                    )
                    DropdownMenuItem(
                        text = { Text(stringResource(R.string.new_smd_note_menu)) },
                        leadingIcon = { Icon(Icons.Rounded.Inventory2, null) },
                        onClick = { menuExpanded = false; onCreateInFolder(CreateFolderRequest(entry.relative, CreateFolderItemKind.PORTABLE_NOTE)) },
                    )
                    DropdownMenuItem(
                        text = { Text(stringResource(R.string.new_subfolder)) },
                        leadingIcon = { Icon(Icons.Rounded.CreateNewFolder, null) },
                        onClick = { menuExpanded = false; onCreateInFolder(CreateFolderRequest(entry.relative, CreateFolderItemKind.SUBFOLDER)) },
                    )
                }
                if (entry.uri.isNotEmpty()) {
                    HorizontalDivider()
                    DropdownMenuItem(text = { Text(stringResource(R.string.rename)) }, leadingIcon = { Icon(Icons.Rounded.Edit, null) }, onClick = { menuExpanded = false; onRename(entry) })
                }
            }
        }
    }
}

@Composable
internal fun FolderActionDialogs(
    state: StudioState,
    model: StudioViewModel,
    createRequest: CreateFolderRequest?,
    onDismissCreate: () -> Unit,
    onNoteCreated: () -> Unit,
    renameTarget: FileEntry?,
    onDismissRename: () -> Unit,
) {
    if (createRequest != null) {
        var kind by remember(createRequest) { mutableStateOf(createRequest.initialKind) }
        var rawName by remember(createRequest) { mutableStateOf("") }
        val validation = remember(rawName, kind) {
            if (rawName.isBlank()) null
            else runCatching {
                validateFolderEntryName(
                    rawName = rawName,
                    isDirectory = kind == CreateFolderItemKind.SUBFOLDER,
                    currentExtension = when (kind) {
                        CreateFolderItemKind.PORTABLE_NOTE -> "reze"
                        CreateFolderItemKind.MARKDOWN_NOTE -> "md"
                        CreateFolderItemKind.SUBFOLDER -> ""
                    },
                )
            }
        }
        val targetLabel = createRequest.parentRelative.ifEmpty { friendlyTreeFolderLabel(state.folder).ifEmpty { stringResource(R.string.open_folder) } }

        AlertDialog(
            onDismissRequest = onDismissCreate,
            title = {
                Text(stringResource(when (kind) {
                    CreateFolderItemKind.MARKDOWN_NOTE -> R.string.new_md_note
                    CreateFolderItemKind.PORTABLE_NOTE -> R.string.new_portable_note
                    CreateFolderItemKind.SUBFOLDER -> R.string.new_subfolder
                }))
            },
            text = {
                Column(verticalArrangement = Arrangement.spacedBy(12.dp)) {
                    Text(stringResource(R.string.in_folder, targetLabel), style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant)
                    FlowRow(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                        FilterChip(selected = kind == CreateFolderItemKind.MARKDOWN_NOTE, onClick = { kind = CreateFolderItemKind.MARKDOWN_NOTE }, label = { Text(".md") })
                        FilterChip(selected = kind == CreateFolderItemKind.PORTABLE_NOTE, onClick = { kind = CreateFolderItemKind.PORTABLE_NOTE }, label = { Text(".reze") })
                        FilterChip(selected = kind == CreateFolderItemKind.SUBFOLDER, onClick = { kind = CreateFolderItemKind.SUBFOLDER }, label = { Text(stringResource(R.string.folder)) })
                    }
                    OutlinedTextField(
                        value = rawName,
                        onValueChange = { rawName = it },
                        singleLine = true,
                        isError = validation?.isFailure == true,
                        label = { Text(stringResource(if (kind == CreateFolderItemKind.SUBFOLDER) R.string.folder_name else R.string.note_name)) },
                        supportingText = {
                            val err = validation?.exceptionOrNull()?.message
                            val okName = validation?.getOrNull()
                            when {
                                err != null -> Text(err, color = MaterialTheme.colorScheme.error)
                                okName != null -> Text(stringResource(R.string.will_create, okName))
                            }
                        },
                    )
                }
            },
            confirmButton = {
                TextButton(
                    enabled = validation?.isSuccess == true,
                    onClick = {
                        val req = createRequest
                        onDismissCreate()
                        when (kind) {
                            CreateFolderItemKind.SUBFOLDER -> model.createSubfolder(req.parentRelative, rawName)
                            CreateFolderItemKind.MARKDOWN_NOTE -> model.createFolderNote(req.parentRelative, rawName, portable = false) { if (it != null) onNoteCreated() }
                            CreateFolderItemKind.PORTABLE_NOTE -> model.createFolderNote(req.parentRelative, rawName, portable = true) { if (it != null) onNoteCreated() }
                        }
                    },
                ) { Text(stringResource(R.string.create)) }
            },
            dismissButton = { TextButton(onClick = onDismissCreate) { Text(stringResource(R.string.cancel)) } },
        )
    }

    if (renameTarget != null) {
        val currentExt = if (renameTarget.directory) "" else noteExtension(renameTarget.name)
        val initialText = when {
            renameTarget.directory -> renameTarget.name
            currentExt.isNotEmpty() -> noteStem(renameTarget.name)
            else -> renameTarget.name
        }
        var rawName by remember(renameTarget) { mutableStateOf(initialText) }
        var submitError by remember(renameTarget) { mutableStateOf<String?>(null) }
        var renameBusy by remember(renameTarget) { mutableStateOf(false) }
        val validation = remember(rawName, renameTarget) {
            if (rawName.isBlank()) null
            else runCatching {
                validateFolderEntryName(
                    rawName = rawName,
                    isDirectory = renameTarget.directory,
                    currentExtension = currentExt,
                    hasSavedTarget = !renameTarget.directory,
                )
            }
        }
        val activeError = submitError ?: validation?.exceptionOrNull()?.message
        AlertDialog(
            onDismissRequest = { if (!renameBusy) onDismissRename() },
            title = { Text(stringResource(if (renameTarget.directory) R.string.rename_folder else R.string.rename_note)) },
            text = {
                OutlinedTextField(
                    value = rawName,
                    onValueChange = { rawName = it; submitError = null },
                    enabled = !renameBusy,
                    singleLine = true,
                    isError = activeError != null,
                    label = { Text(stringResource(if (renameTarget.directory) R.string.folder_name else R.string.note_name)) },
                    supportingText = {
                        val okName = validation?.getOrNull()
                        when {
                            activeError != null -> Text(activeError, color = MaterialTheme.colorScheme.error)
                            !renameTarget.directory && okName != null -> Text(stringResource(R.string.saves_as, okName))
                        }
                    },
                )
            },
            confirmButton = {
                TextButton(
                    enabled = !renameBusy && validation?.isSuccess == true,
                    onClick = {
                        val target = renameTarget
                        renameBusy = true
                        submitError = null
                        model.renameFolderEntry(
                            entryUri = Uri.parse(target.uri),
                            entryRelative = target.relative,
                            isDirectory = target.directory,
                            requested = rawName,
                            showGlobalError = false,
                        ) { ok, err ->
                            renameBusy = false
                            if (ok) onDismissRename() else submitError = err
                        }
                    },
                ) { Text(stringResource(R.string.rename)) }
            },
            dismissButton = { TextButton(enabled = !renameBusy, onClick = onDismissRename) { Text(stringResource(R.string.cancel)) } },
        )
    }
}
