package com.xyzterm.settings.keybinds

import androidx.compose.foundation.clickable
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
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.OutlinedTextFieldDefaults
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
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
import androidx.compose.ui.text.TextRange
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.TextFieldValue
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import com.xyzterm.commands.Command
import com.xyzterm.commands.CommandProvider
import com.xyzterm.commands.KeyCombination
import com.xyzterm.commands.KeybindingsManager
import com.xyzterm.components.InfoBlock
import com.xyzterm.components.compose.m3.XyzButton
import com.xyzterm.components.compose.m3.XyzDialog
import com.xyzterm.components.compose.m3.XyzIconButton
import com.xyzterm.components.compose.m3.XyzTextButton
import com.xyzterm.components.compose.preferences.base.PreferenceLayoutLazyColumn
import com.xyzterm.components.compose.preferences.base.PreferenceTemplate
import com.xyzterm.components.compose.utils.XyzShapes
import com.xyzterm.icons.XyzIcon
import com.xyzterm.icons.XyzIcons
import com.xyzterm.resources.strings

@Composable
fun KeybindingsScreen() {
    var editCommandKeybinds by remember { mutableStateOf<Command?>(null) }
    var refreshTrigger by remember { mutableIntStateOf(0) }

    val commands = CommandProvider.commandList
    // ponytail: command list is static — sorting every recomposition is pure waste
    // (this screen re-recomposes on key/theme changes). Sort once.
    val filteredCommands = remember(commands) { commands.sortedBy { it.getLabel() } }

    PreferenceLayoutLazyColumn(
        label = stringResource(id = strings.keybindings),
        subtitle = stringResource(strings.keybindings_desc),
        backArrowVisible = true,
        actions = {
            XyzIconButton(
                icon = XyzIcons.Restore,
                contentDescription = stringResource(strings.reset_all),
                onClick = {
                    KeybindingsManager.resetAllKeys()
                    refreshTrigger++
                },
            )
        },
    ) {
        item {
            InfoBlock(
                text = stringResource(id = strings.keybinds_info),
                icon = XyzIcons.Keyboard,
                horizontalMargin = 12.dp,
                modifier = Modifier.padding(bottom = 12.dp),
            )
        }

        itemsIndexed(filteredCommands, key = { _, command -> command.id }) { index, command ->
            val keyCombination by
                remember(refreshTrigger) { derivedStateOf { KeybindingsManager.getKeyCombinationForCommand(command) } }
            Box(modifier = Modifier.animateItem().padding(horizontal = 12.dp)) {
                KeybindItem(
                    command = command,
                    keyCombination = keyCombination,
                    shape = XyzShapes.segmentedItem(index, filteredCommands.size),
                ) {
                    editCommandKeybinds = it
                }
            }
        }

        item { Spacer(modifier = Modifier.height(24.dp)) }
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
    shape: androidx.compose.ui.graphics.Shape = XyzShapes.ListItem,
    promptKeybinds: (Command) -> Unit,
) {
    PreferenceTemplate(
        modifier = Modifier.clickable(onClick = { promptKeybinds(command) }),
        shape = shape,
        title = {
            Row(verticalAlignment = Alignment.CenterVertically, modifier = Modifier.fillMaxWidth()) {
                command.prefix?.let { Text(text = "$it: ", color = MaterialTheme.colorScheme.primary) }
                Text(
                    text = command.getLabel(),
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                    modifier = Modifier.weight(1f),
                )
            }
        },
        startWidget = {
            Surface(
                modifier = Modifier.size(40.dp),
                shape = XyzShapes.cookieShape(),
                color = MaterialTheme.colorScheme.secondaryContainer,
                contentColor = MaterialTheme.colorScheme.onSecondaryContainer,
            ) {
                Box(contentAlignment = Alignment.Center) {
                    XyzIcon(
                        icon = command.getIcon(),
                        modifier = Modifier.size(20.dp),
                        contentDescription = command.getLabel(),
                        tint = MaterialTheme.colorScheme.onSecondaryContainer,
                    )
                }
            }
        },
        endWidget = {
            if (keyCombination != null) {
                Surface(
                    shape = RoundedCornerShape(10.dp),
                    color = MaterialTheme.colorScheme.primaryContainer,
                    contentColor = MaterialTheme.colorScheme.onPrimaryContainer,
                ) {
                    Box(
                        modifier = Modifier.height(28.dp).padding(horizontal = 10.dp),
                        contentAlignment = Alignment.Center,
                    ) {
                        Text(
                            text = keyCombination.getDisplayName(),
                            fontFamily = FontFamily.Monospace,
                            fontSize = 12.sp,
                            fontWeight = FontWeight.SemiBold,
                            maxLines = 1,
                        )
                    }
                }
            } else {
                Text(
                    text = stringResource(strings.none_set),
                    fontSize = 13.sp,
                    color = MaterialTheme.colorScheme.outline,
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

    XyzDialog(
        onDismissRequest = onDismiss,
        title = command.getLabel(),
        content = {
            Column(verticalArrangement = Arrangement.spacedBy(12.dp)) {
                Text(
                    text = stringResource(strings.press_key),
                    style = MaterialTheme.typography.bodyMedium,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                )
                OutlinedTextField(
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
                        } else {
                            null
                        },
                    label = { Text(stringResource(strings.shortcut)) },
                    onValueChange = {
                        it.text.lastOrNull()?.let { char ->
                            val keyCode = KeyUtils.getKeyCodeFromChar(char)
                            keyCombination =
                                keyCombination?.copy(keyCode = keyCode) ?: KeyCombination(keyCode = keyCode)
                        }
                    },
                    trailingIcon = {
                        Surface(
                            onClick = { keyCombination = null },
                            shape = XyzShapes.Pill,
                            color = Color.Transparent,
                            contentColor = MaterialTheme.colorScheme.onSurfaceVariant,
                            modifier = Modifier.size(40.dp),
                        ) {
                            Box(contentAlignment = Alignment.Center) {
                                Icon(
                                    imageVector = XyzIcons.Close,
                                    contentDescription = stringResource(strings.close),
                                    modifier = Modifier.size(20.dp),
                                )
                            }
                        }
                    },
                    singleLine = true,
                    shape = RoundedCornerShape(16.dp),
                    colors =
                        OutlinedTextFieldDefaults.colors(
                            focusedBorderColor = MaterialTheme.colorScheme.primary,
                            unfocusedBorderColor = MaterialTheme.colorScheme.outline,
                            focusedLabelColor = MaterialTheme.colorScheme.primary,
                            unfocusedLabelColor = MaterialTheme.colorScheme.onSurfaceVariant,
                            focusedContainerColor = Color.Transparent,
                            unfocusedContainerColor = Color.Transparent,
                        ),
                    textStyle = MaterialTheme.typography.bodyLarge.copy(fontFamily = FontFamily.Monospace),
                )

                LaunchedEffect(Unit) { focusRequester.requestFocus() }

                Row(horizontalArrangement = Arrangement.spacedBy(2.dp), modifier = Modifier.fillMaxWidth()) {
                    ModifierKeyButton(
                        label = stringResource(strings.ctrl),
                        selected = keyCombination?.ctrl == true,
                        enabled = keyCombination != null,
                        shape = RoundedCornerShape(24.dp),
                        modifier = Modifier.weight(1f),
                        onClick = { keyCombination = keyCombination?.let { it.copy(ctrl = !it.ctrl) } },
                    )
                    ModifierKeyButton(
                        label = stringResource(strings.shift),
                        selected = keyCombination?.shift == true,
                        enabled = keyCombination != null,
                        shape = RoundedCornerShape(8.dp),
                        modifier = Modifier.weight(1f),
                        onClick = { keyCombination = keyCombination?.let { it.copy(shift = !it.shift) } },
                    )
                    ModifierKeyButton(
                        label = stringResource(strings.alt),
                        selected = keyCombination?.alt == true,
                        enabled = keyCombination != null,
                        shape =
                            RoundedCornerShape(topStart = 8.dp, bottomStart = 8.dp, topEnd = 24.dp, bottomEnd = 24.dp),
                        modifier = Modifier.weight(1f),
                        onClick = { keyCombination = keyCombination?.let { it.copy(alt = !it.alt) } },
                    )
                }
            }
        },
        buttons = {
            XyzTextButton(text = stringResource(strings.cancel), onClick = onDismiss)
            Spacer(modifier = Modifier.width(8.dp))
            XyzButton(
                text = stringResource(strings.save),
                enabled = !hasConflict,
                onClick = {
                    onSubmit(keyCombination)
                    onDismiss()
                },
            )
        },
    )
}

@Composable
private fun ModifierKeyButton(
    label: String,
    selected: Boolean,
    enabled: Boolean,
    shape: androidx.compose.ui.graphics.Shape,
    modifier: Modifier = Modifier,
    onClick: () -> Unit,
) {
    Surface(
        onClick = onClick,
        enabled = enabled,
        modifier = modifier.height(40.dp),
        shape = shape,
        color =
            if (selected) {
                MaterialTheme.colorScheme.primary
            } else {
                MaterialTheme.colorScheme.surfaceContainerHighest
            },
        contentColor =
            if (selected) {
                MaterialTheme.colorScheme.onPrimary
            } else {
                MaterialTheme.colorScheme.onSurface
            },
    ) {
        Row(
            modifier = Modifier.fillMaxWidth(),
            horizontalArrangement = Arrangement.Center,
            verticalAlignment = Alignment.CenterVertically,
        ) {
            if (selected) {
                Icon(
                    imageVector = XyzIcons.Check,
                    contentDescription = null,
                    modifier = Modifier.size(16.dp),
                )
                Spacer(modifier = Modifier.width(6.dp))
            }
            Text(
                text = label,
                fontFamily = FontFamily.Monospace,
                fontSize = 14.sp,
                fontWeight = if (selected) FontWeight.Bold else FontWeight.SemiBold,
            )
        }
    }
}
