package com.xyzterm.settings.keybinds

import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.Close
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Button
import androidx.compose.material3.FilterChip
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.TextField
import androidx.compose.material3.TextFieldDefaults
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.derivedStateOf
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.input.key.onPreviewKeyEvent
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.text.TextRange
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.text.input.TextFieldValue
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import com.xyzterm.commands.Command
import com.xyzterm.commands.CommandProvider
import com.xyzterm.commands.KeyCombination
import com.xyzterm.commands.KeybindingsManager
import com.xyzterm.components.InfoBlock
import com.xyzterm.components.Keycap
import com.xyzterm.components.ResetButton
import com.xyzterm.components.XyzIconTile
import com.xyzterm.components.compose.preferences.base.PreferenceGroup
import com.xyzterm.components.compose.preferences.base.PreferenceLayout
import com.xyzterm.components.compose.preferences.base.PreferenceTemplate
import com.xyzterm.components.compose.utils.XyzShapes
import com.xyzterm.components.compose.utils.pressScale
import com.xyzterm.icons.XyzIcon
import com.xyzterm.resources.strings

@Composable
fun KeybindingsScreen() {
    var editCommandKeybinds by remember { mutableStateOf<Command?>(null) }
    var refreshTrigger by remember { mutableIntStateOf(0) }

    val commands = CommandProvider.commandList
    // ponytail: command list is static — sorting every recomposition is pure waste
    // (this screen re-recomposes on key/theme changes). Sort once.
    val filteredCommands = remember(commands) { commands.sortedBy { it.getLabel() } }

    PreferenceLayout(
        label = stringResource(id = strings.keybindings),
        backArrowVisible = true,
        actions = {
            ResetButton {
                KeybindingsManager.resetAllKeys()
                refreshTrigger++
            }
        },
    ) {
        InfoBlock(text = stringResource(id = strings.keybinds_info))

        PreferenceGroup(heading = stringResource(id = strings.keybindings)) {
            filteredCommands.forEach { command ->
                val keyCombination by
                    remember(refreshTrigger) {
                        derivedStateOf { KeybindingsManager.getKeyCombinationForCommand(command) }
                    }
                KeybindItem(
                    command = command,
                    keyCombination = keyCombination,
                ) {
                    editCommandKeybinds = it
                }
            }
        }
    }

    editCommandKeybinds?.let { command ->
        EditKeybindsDialog(
            command = command,
            onSubmit = { keyCombination ->
                if (keyCombination == null) {
                    KeybindingsManager.resetCustomKey(command.id)
                    refreshTrigger++
                    return@EditKeybindsDialog
                }
                KeybindingsManager.editCustomKey(command.id, keyCombination)
                refreshTrigger++
            },
            onDismiss = { editCommandKeybinds = null },
        )
    }
}

@Composable
fun KeybindItem(
    command: Command,
    keyCombination: KeyCombination?,
    promptKeybinds: (Command) -> Unit,
) {
    PreferenceTemplate(
        modifier = Modifier.clickable(role = Role.Button) { promptKeybinds(command) }.pressScale(),
        startWidget = {
            XyzIconTile {
                XyzIcon(
                    icon = command.getIcon(),
                    modifier = Modifier.size(22.dp),
                    contentDescription = null,
                    tint = MaterialTheme.colorScheme.onSecondaryContainer,
                )
            }
        },
        title = {
            Row(verticalAlignment = Alignment.CenterVertically, modifier = Modifier.fillMaxWidth()) {
                command.prefix?.let {
                    Text(
                        text = "$it: ",
                        color = MaterialTheme.colorScheme.primary,
                        fontWeight = androidx.compose.ui.text.font.FontWeight.Bold,
                    )
                }
                Text(
                    text = command.getLabel(),
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                    modifier = Modifier.weight(1f),
                )
            }
        },
        endWidget = {
            if (keyCombination != null) {
                Keycap(text = keyCombination.getDisplayName())
            } else {
                Text(
                    text = stringResource(strings.none_set),
                    style = MaterialTheme.typography.labelMedium,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                )
            }
        },
    )
}

@Composable
fun EditKeybindsDialog(command: Command, onSubmit: (KeyCombination?) -> Unit, onDismiss: () -> Unit) {
    val noneSetText = stringResource(strings.none_set)

    val currentKeyCombination = KeybindingsManager.getKeyCombinationForCommand(command)
    var keyCombination by remember { mutableStateOf(currentKeyCombination) }
    val keyCombinationText = keyCombination?.getDisplayName() ?: noneSetText
    val hasConflict = keyCombination?.let { KeybindingsManager.conflictsWithExisting(it, command) } ?: false

    var textFieldValue by
        remember(keyCombinationText) {
            mutableStateOf(TextFieldValue(text = keyCombinationText, selection = TextRange(keyCombinationText.length)))
        }

    val focusRequester = remember { FocusRequester() }

    AlertDialog(
        onDismissRequest = onDismiss,
        shape = XyzShapes.Dialog,
        containerColor = MaterialTheme.colorScheme.surfaceContainerHigh,
        title = { Text(text = command.getLabel(), style = MaterialTheme.typography.headlineSmall) },
        text = {
            Column(verticalArrangement = Arrangement.spacedBy(12.dp)) {
                Text(
                    text = stringResource(strings.press_key),
                    style = MaterialTheme.typography.bodyMedium,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                )
                TextField(
                    modifier =
                        Modifier.fillMaxWidth().focusRequester(focusRequester).onPreviewKeyEvent { keyEvent ->
                            // Do not allow only modifier key as shortcut (Ctrl, Alt and Shift has to be combined)
                            if (KeyUtils.isModifierKey(keyEvent)) {
                                return@onPreviewKeyEvent true
                            }

                            keyCombination = KeyCombination.fromEvent(keyEvent)
                            return@onPreviewKeyEvent true
                        },
                    value = textFieldValue,
                    isError = hasConflict,
                    supportingText =
                        if (hasConflict) {
                            {
                                Text(
                                    text = stringResource(strings.keybindings_conflict_error),
                                    color = MaterialTheme.colorScheme.error,
                                    modifier = Modifier.fillMaxWidth(),
                                )
                            }
                        } else null,
                    onValueChange = {
                        it.text.lastOrNull()?.let { char ->
                            val keyCode = KeyUtils.getKeyCodeFromChar(char)
                            keyCombination =
                                keyCombination?.copy(keyCode = keyCode) ?: KeyCombination(keyCode = keyCode)
                        }
                    },
                    trailingIcon = {
                        IconButton(onClick = { keyCombination = null }) {
                            Icon(
                                imageVector = Icons.Filled.Close,
                                contentDescription = stringResource(strings.close),
                                tint = MaterialTheme.colorScheme.onSurfaceVariant,
                            )
                        }
                    },
                    maxLines = 1,
                    singleLine = true,
                    shape = XyzShapes.Field,
                    keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Ascii),
                    colors =
                        TextFieldDefaults.colors(
                            focusedContainerColor = MaterialTheme.colorScheme.surfaceContainer,
                            unfocusedContainerColor = MaterialTheme.colorScheme.surfaceContainer,
                            focusedIndicatorColor = Color.Transparent,
                            unfocusedIndicatorColor = Color.Transparent,
                        ),
                    textStyle = MaterialTheme.typography.bodyLarge.copy(fontFamily = FontFamily.Monospace),
                )

                LaunchedEffect(Unit) { focusRequester.requestFocus() }

                Row(
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(8.dp),
                ) {
                    ModifierChip(
                        label = stringResource(strings.ctrl),
                        checked = keyCombination?.ctrl == true,
                        enabled = keyCombination != null,
                    ) { checked ->
                        keyCombination = keyCombination?.copy(ctrl = checked)
                    }
                    ModifierChip(
                        label = stringResource(strings.shift),
                        checked = keyCombination?.shift == true,
                        enabled = keyCombination != null,
                    ) { checked ->
                        keyCombination = keyCombination?.copy(shift = checked)
                    }
                    ModifierChip(
                        label = stringResource(strings.alt),
                        checked = keyCombination?.alt == true,
                        enabled = keyCombination != null,
                    ) { checked ->
                        keyCombination = keyCombination?.copy(alt = checked)
                    }
                }
            }
        },
        confirmButton = {
            Button(
                enabled = !hasConflict,
                onClick = {
                    onSubmit(keyCombination)
                    onDismiss()
                },
            ) {
                Text(stringResource(strings.save))
            }
        },
        dismissButton = { TextButton(onClick = onDismiss) { Text(stringResource(strings.cancel)) } },
    )
}

@Composable
private fun ModifierChip(
    label: String,
    checked: Boolean,
    enabled: Boolean,
    onCheckedChange: (Boolean) -> Unit,
) {
    FilterChip(
        selected = checked,
        enabled = enabled,
        onClick = { onCheckedChange(!checked) },
        label = { Text(label, style = MaterialTheme.typography.labelLarge) },
        shape = XyzShapes.Pill,
    )
}
