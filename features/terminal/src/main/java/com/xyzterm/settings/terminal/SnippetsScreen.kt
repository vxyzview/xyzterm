package com.xyzterm.settings.terminal

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.itemsIndexed
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.SpanStyle
import androidx.compose.ui.text.buildAnnotatedString
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.text.withStyle
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import com.xyzterm.components.compose.m3.XyzButton
import com.xyzterm.components.compose.m3.XyzDialog
import com.xyzterm.components.compose.m3.XyzIconButton
import com.xyzterm.components.compose.m3.XyzIconTile
import com.xyzterm.components.compose.m3.XyzPressableSurface
import com.xyzterm.components.compose.m3.XyzTextButton
import com.xyzterm.components.compose.m3.XyzTextField
import com.xyzterm.components.compose.m3.XyzTonalButton
import com.xyzterm.components.compose.preferences.base.PreferenceLayoutLazyColumn
import com.xyzterm.components.compose.preferences.base.PreferenceTemplate
import com.xyzterm.components.compose.utils.XyzShapes
import com.xyzterm.icons.XyzIcons
import com.xyzterm.resources.strings
import com.xyzterm.settings.Settings
import com.xyzterm.terminal.Snippet
import com.xyzterm.terminal.SnippetStore
import com.xyzterm.theme.currentTerminalColors
import com.xyzterm.theme.terminalColor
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

    PreferenceLayoutLazyColumn(
        label = stringResource(strings.manage_snippets),
        subtitle = stringResource(strings.manage_snippets_desc),
        backArrowVisible = true,
        verticalArrangement = Arrangement.spacedBy(2.dp),
        fab = {
            if (snippets.isNotEmpty()) {
                XyzPressableSurface(
                    onClick = { showAddDialog = true },
                    shape = RoundedCornerShape(16.dp),
                    pressedShape = RoundedCornerShape(12.dp),
                    color = MaterialTheme.colorScheme.primary,
                    contentColor = MaterialTheme.colorScheme.onPrimary,
                    shadowElevation = 6.dp,
                    modifier = Modifier.height(56.dp),
                ) {
                    Row(
                        modifier = Modifier.padding(start = 20.dp, end = 24.dp),
                        verticalAlignment = Alignment.CenterVertically,
                        horizontalArrangement = Arrangement.spacedBy(10.dp),
                    ) {
                        Icon(imageVector = XyzIcons.Add, contentDescription = null, modifier = Modifier.size(24.dp))
                        Text(
                            text = stringResource(strings.snippet_add),
                            fontSize = 16.sp,
                            fontWeight = FontWeight.ExtraBold,
                        )
                    }
                }
            }
        },
    ) {
        if (snippets.isNotEmpty()) {
            item {
                val palette = currentTerminalColors()
                val promptUser = palette.terminalColor("color2", MaterialTheme.colorScheme.primary)
                val promptPath = palette.terminalColor("color4", MaterialTheme.colorScheme.secondary)
                val foreground = palette.terminalColor("foreground", MaterialTheme.colorScheme.onSurface)
                Column(
                    modifier =
                        Modifier.fillMaxWidth()
                            .padding(start = 12.dp, end = 12.dp, bottom = 12.dp)
                            .clip(RoundedCornerShape(28.dp))
                            .background(MaterialTheme.colorScheme.surface)
                            .border(1.dp, MaterialTheme.colorScheme.outlineVariant, RoundedCornerShape(28.dp))
                            .padding(14.dp),
                    verticalArrangement = Arrangement.spacedBy(10.dp),
                ) {
                    Text(
                        text =
                            buildAnnotatedString {
                                withStyle(SpanStyle(color = promptUser, fontWeight = FontWeight.SemiBold)) {
                                    append("xyz@localhost")
                                }
                                append(":")
                                withStyle(SpanStyle(color = promptPath, fontWeight = FontWeight.SemiBold)) {
                                    append("~")
                                }
                                append(">")
                            },
                        fontFamily = FontFamily.Monospace,
                        fontSize = 13.sp,
                        lineHeight = 20.sp,
                        color = foreground,
                        modifier = Modifier.padding(horizontal = 2.dp),
                    )
                    Row(
                        modifier = Modifier.fillMaxWidth().horizontalScroll(rememberScrollState()),
                        horizontalArrangement = Arrangement.spacedBy(8.dp),
                    ) {
                        snippets.forEach { snippet ->
                            Surface(
                                shape = RoundedCornerShape(12.dp),
                                color = MaterialTheme.colorScheme.surfaceContainerHighest,
                                contentColor = MaterialTheme.colorScheme.onSurface,
                                modifier = Modifier.height(36.dp),
                            ) {
                                Box(
                                    modifier = Modifier.padding(horizontal = 14.dp),
                                    contentAlignment = Alignment.Center,
                                ) {
                                    Text(
                                        text = snippet.label,
                                        fontSize = 13.sp,
                                        fontWeight = FontWeight.SemiBold,
                                        maxLines = 1,
                                    )
                                }
                            }
                        }
                    }
                }
            }
        }

        if (snippets.isEmpty()) {
            item {
                Column(
                    modifier = Modifier.fillMaxWidth().padding(start = 40.dp, end = 40.dp, top = 48.dp),
                    horizontalAlignment = Alignment.CenterHorizontally,
                    verticalArrangement = Arrangement.spacedBy(20.dp),
                ) {
                    XyzIconTile(
                        icon = XyzIcons.Bolt,
                        size = 112.dp,
                        iconSize = 48.dp,
                        shape = XyzShapes.heroShape(),
                    )
                    Text(
                        text = stringResource(strings.snippet_empty),
                        fontSize = 15.sp,
                        lineHeight = 22.sp,
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                        textAlign = TextAlign.Center,
                    )
                    XyzTonalButton(
                        text = stringResource(strings.snippet_add),
                        icon = XyzIcons.Add,
                        height = 56.dp,
                        onClick = { showAddDialog = true },
                    )
                }
            }
        } else {
            itemsIndexed(snippets, key = { _, snippet -> snippet }) { index, snippet ->
                PreferenceTemplate(
                    modifier = Modifier.clickable(onClick = { editIndex = index }),
                    containerModifier = Modifier.padding(horizontal = 12.dp),
                    shape = XyzShapes.segmentedItem(index, snippets.size),
                    title = { Text(text = snippet.label, maxLines = 1, overflow = TextOverflow.Ellipsis) },
                    description = {
                        Text(
                            text = snippet.command,
                            fontFamily = FontFamily.Monospace,
                            fontSize = 12.sp,
                            lineHeight = 18.sp,
                            maxLines = 2,
                            overflow = TextOverflow.Ellipsis,
                        )
                    },
                    startWidget = {
                        XyzIconTile(icon = XyzIcons.Bolt, size = 40.dp, iconSize = 20.dp)
                    },
                    endWidget = {
                        Row(verticalAlignment = Alignment.CenterVertically) {
                            XyzIconButton(
                                icon = XyzIcons.Edit,
                                contentDescription = stringResource(strings.rename),
                                onClick = { editIndex = index },
                                size = 44.dp,
                                iconSize = 22.dp,
                                containerColor = Color.Transparent,
                                contentColor = MaterialTheme.colorScheme.onSurfaceVariant,
                            )
                            XyzIconButton(
                                icon = XyzIcons.Trash,
                                contentDescription = stringResource(strings.delete),
                                onClick = { persist(snippets.toMutableList().apply { removeAt(index) }) },
                                size = 44.dp,
                                iconSize = 22.dp,
                                containerColor = Color.Transparent,
                                contentColor = MaterialTheme.colorScheme.onSurfaceVariant,
                            )
                        }
                    },
                )
            }
        }

        item { Spacer(modifier = Modifier.height(96.dp)) }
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

    XyzDialog(
        onDismissRequest = onDismiss,
        title = stringResource(if (initial == null) strings.snippet_add else strings.snippet_edit),
        content = {
            Column(verticalArrangement = Arrangement.spacedBy(12.dp)) {
                XyzTextField(
                    value = label,
                    onValueChange = { label = it },
                    label = stringResource(strings.snippet_label),
                )
                XyzTextField(
                    value = command,
                    onValueChange = { command = it },
                    label = stringResource(strings.snippet_command),
                    monospace = true,
                )
            }
        },
        buttons = {
            XyzTextButton(text = stringResource(strings.cancel), onClick = onDismiss)
            Spacer(modifier = Modifier.width(8.dp))
            XyzButton(
                text = stringResource(strings.save),
                enabled = label.isNotBlank() && command.isNotBlank(),
                onClick = { onSave(label.trim(), command.trim()) },
            )
        },
    )
}
