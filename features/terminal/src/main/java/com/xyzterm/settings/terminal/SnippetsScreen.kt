package com.xyzterm.settings.terminal

import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.outlined.Add
import androidx.compose.material.icons.outlined.Delete
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Button
import androidx.compose.material3.ExtendedFloatingActionButton
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.vector.rememberVectorPainter
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import com.xyzterm.components.EmptyState
import com.xyzterm.components.InfoBlock
import com.xyzterm.components.OnboardingPromptGlyph
import com.xyzterm.components.XyzIconTile
import com.xyzterm.components.compose.preferences.base.PreferenceGroup
import com.xyzterm.components.compose.preferences.base.PreferenceLayout
import com.xyzterm.components.compose.preferences.base.PreferenceTemplate
import com.xyzterm.components.compose.utils.XyzShapes
import com.xyzterm.components.compose.utils.pressScale
import com.xyzterm.resources.strings
import com.xyzterm.settings.Settings
import com.xyzterm.terminal.Snippet
import com.xyzterm.terminal.SnippetStore
import com.xyzterm.utils.toast

@Composable
fun SnippetsScreen() {
    var refreshTrigger by remember { mutableIntStateOf(0) }
    // Distinct values keep LazyColumn keys safe even when two different snippets
    // happen to concatenate to the same string.
    val snippets =
        remember(refreshTrigger, Settings.terminal_snippets) {
            SnippetStore.decode(Settings.terminal_snippets).distinctBy { it }
        }

    // Index of the snippet being edited, or NO_ADDING sentinel values.
    var editIndex by remember { mutableStateOf<Int?>(null) }
    var showAddDialog by remember { mutableStateOf(false) }

    fun persist(list: List<Snippet>) {
        Settings.terminal_snippets = SnippetStore.encode(list)
        refreshTrigger++
    }

    PreferenceLayout(
        label = stringResource(strings.manage_snippets),
        backArrowVisible = true,
        fab = {
            ExtendedFloatingActionButton(
                onClick = { showAddDialog = true },
                text = { Text(stringResource(strings.snippet_add)) },
                icon = { Icon(imageVector = Icons.Outlined.Add, contentDescription = null) },
            )
        },
    ) {
        InfoBlock(text = stringResource(strings.manage_snippets_desc))

        if (snippets.isEmpty()) {
            EmptyState(
                painter = rememberVectorPainter(Icons.Outlined.Add),
                text = stringResource(strings.snippet_empty),
                actionLabel = stringResource(strings.snippet_add),
                onAction = { showAddDialog = true },
            )
        } else {
            PreferenceGroup(heading = stringResource(strings.manage_snippets)) {
                snippets.forEachIndexed { index, snippet ->
                    PreferenceTemplate(
                        modifier = Modifier.clickable(role = Role.Button) { editIndex = index }.pressScale(),
                        startWidget = {
                            XyzIconTile(contentColor = MaterialTheme.colorScheme.onSecondaryContainer) {
                                OnboardingPromptGlyph(
                                    modifier = Modifier.size(24.dp),
                                    color = MaterialTheme.colorScheme.onSecondaryContainer,
                                )
                            }
                        },
                        title = {
                            Text(text = snippet.label, fontWeight = androidx.compose.ui.text.font.FontWeight.Bold)
                        },
                        description = {
                            Text(
                                text = snippet.command,
                                maxLines = 1,
                                overflow = TextOverflow.Ellipsis,
                                fontFamily = FontFamily.Monospace,
                                style = MaterialTheme.typography.bodySmall,
                            )
                        },
                        endWidget = {
                            IconButton(onClick = { persist(snippets.toMutableList().apply { removeAt(index) }) }) {
                                Icon(
                                    imageVector = Icons.Outlined.Delete,
                                    contentDescription = stringResource(strings.delete),
                                    tint = MaterialTheme.colorScheme.onSurfaceVariant,
                                )
                            }
                        },
                    )
                }
            }
        }
    }

    val editing = editIndex?.let { snippets.getOrNull(it) }
    if (editing != null || showAddDialog) {
        SnippetEditDialog(
            initial = editing,
            onDismiss = {
                editIndex = null
                showAddDialog = false
            },
            onSave = { label, command ->
                val list = snippets.toMutableList()
                // Keep the persisted list free of exact duplicates.
                val isDuplicate =
                    list.withIndex().any { (i, s) -> s.label == label && s.command == command && i != editIndex }
                if (isDuplicate) {
                    toast(strings.failed)
                } else {
                    if (editing != null) {
                        list[editIndex!!] = Snippet(label, command)
                    } else {
                        list.add(Snippet(label, command))
                    }
                    persist(list)
                }
                editIndex = null
                showAddDialog = false
            },
        )
    }
}

@Composable
private fun SnippetEditDialog(initial: Snippet?, onDismiss: () -> Unit, onSave: (String, String) -> Unit) {
    var label by remember(initial) { mutableStateOf(initial?.label.orEmpty()) }
    var command by remember(initial) { mutableStateOf(initial?.command.orEmpty()) }

    AlertDialog(
        onDismissRequest = onDismiss,
        shape = XyzShapes.Dialog,
        containerColor = MaterialTheme.colorScheme.surfaceContainerHigh,
        title = {
            Text(
                text = stringResource(if (initial == null) strings.snippet_add else strings.manage_snippets),
                style = MaterialTheme.typography.headlineSmall,
            )
        },
        text = {
            Column(
                modifier = Modifier.fillMaxWidth().padding(top = 4.dp),
                verticalArrangement = Arrangement.spacedBy(12.dp),
            ) {
                OutlinedTextField(
                    value = label,
                    onValueChange = { label = it },
                    label = { Text(stringResource(strings.snippet_label)) },
                    singleLine = true,
                    shape = XyzShapes.Field,
                    modifier = Modifier.fillMaxWidth(),
                )
                OutlinedTextField(
                    value = command,
                    onValueChange = { command = it },
                    label = { Text(stringResource(strings.snippet_command)) },
                    singleLine = true,
                    shape = XyzShapes.Field,
                    textStyle = MaterialTheme.typography.bodyLarge.copy(fontFamily = FontFamily.Monospace),
                    modifier = Modifier.fillMaxWidth(),
                )
            }
        },
        confirmButton = {
            Button(
                enabled = label.isNotBlank() && command.isNotBlank(),
                onClick = { onSave(label.trim(), command.trim()) },
            ) {
                Text(stringResource(strings.save))
            }
        },
        dismissButton = { TextButton(onClick = onDismiss) { Text(stringResource(strings.cancel)) } },
    )
}
