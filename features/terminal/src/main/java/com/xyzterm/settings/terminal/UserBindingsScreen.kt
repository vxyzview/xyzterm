package com.xyzterm.settings.terminal

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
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
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import com.xyzterm.components.EmptyState
import com.xyzterm.components.InfoBlock
import com.xyzterm.components.XyzIconTile
import com.xyzterm.components.compose.preferences.base.PreferenceGroup
import com.xyzterm.components.compose.preferences.base.PreferenceLayout
import com.xyzterm.components.compose.preferences.base.PreferenceTemplate
import com.xyzterm.components.compose.utils.XyzShapes
import com.xyzterm.exec.Binding
import com.xyzterm.exec.UserBindings
import com.xyzterm.resources.drawables
import com.xyzterm.resources.strings
import com.xyzterm.settings.Settings

@Composable
fun UserBindingsScreen() {
    var refreshTrigger by remember { mutableIntStateOf(0) }
    val bindings = remember(refreshTrigger) { UserBindings.decode(Settings.custom_bindings) }

    var showAddDialog by remember { mutableStateOf(false) }

    fun persist(list: List<Binding>) {
        Settings.custom_bindings = UserBindings.encode(list)
        refreshTrigger++
    }

    PreferenceLayout(
        label = stringResource(strings.custom_binds),
        backArrowVisible = true,
        fab = {
            ExtendedFloatingActionButton(
                onClick = { showAddDialog = true },
                text = { Text(stringResource(strings.bind_add)) },
                icon = { Icon(imageVector = Icons.Outlined.Add, contentDescription = null) },
            )
        },
    ) {
        InfoBlock(text = stringResource(strings.bind_warning), warning = true)

        if (bindings.isEmpty()) {
            EmptyState(
                painter = rememberVectorPainter(Icons.Outlined.Add),
                text = stringResource(strings.custom_binds_empty),
                actionLabel = stringResource(strings.bind_add),
                onAction = { showAddDialog = true },
            )
        } else {
            PreferenceGroup(heading = stringResource(strings.custom_binds)) {
                bindings.forEach { binding ->
                    PreferenceTemplate(
                        startWidget = {
                            XyzIconTile(iconRes = drawables.terminal, contentDescription = null)
                        },
                        title = {
                            Text(
                                text = binding.outside,
                                fontWeight = FontWeight.Bold,
                                maxLines = 1,
                                overflow = TextOverflow.Ellipsis,
                            )
                        },
                        description = {
                            Text(
                                text = "→ ${binding.inside ?: binding.outside}",
                                maxLines = 1,
                                overflow = TextOverflow.Ellipsis,
                                fontFamily = FontFamily.Monospace,
                                style = MaterialTheme.typography.bodySmall,
                            )
                        },
                        endWidget = {
                            IconButton(onClick = { persist(bindings.toMutableList().apply { remove(binding) }) }) {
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

    if (showAddDialog) {
        BindEditDialog(
            existing = bindings.map { it.outside }.toSet(),
            takenGuests = bindings.map { it.inside ?: it.outside }.toSet(),
            onDismiss = { showAddDialog = false },
            onSave = { outside, inside ->
                persist(bindings + Binding(outside, inside))
                showAddDialog = false
            },
        )
    }
}

@Composable
private fun BindEditDialog(
    existing: Set<String>,
    takenGuests: Set<String>,
    onDismiss: () -> Unit,
    onSave: (String, String?) -> Unit,
) {
    var hostPath by remember { mutableStateOf("") }
    var guestPath by remember { mutableStateOf("") }
    var error by remember { mutableStateOf<Int?>(null) }

    AlertDialog(
        onDismissRequest = onDismiss,
        shape = XyzShapes.Dialog,
        containerColor = MaterialTheme.colorScheme.surfaceContainerHigh,
        title = { Text(stringResource(strings.bind_add), style = MaterialTheme.typography.headlineSmall) },
        text = {
            Column(
                modifier = Modifier.fillMaxWidth().padding(top = 4.dp),
                verticalArrangement = Arrangement.spacedBy(12.dp),
            ) {
                OutlinedTextField(
                    value = hostPath,
                    onValueChange = {
                        hostPath = it
                        error = null
                    },
                    label = { Text(stringResource(strings.bind_host_path)) },
                    singleLine = true,
                    isError = error != null,
                    shape = XyzShapes.Field,
                    textStyle = MaterialTheme.typography.bodyLarge.copy(fontFamily = FontFamily.Monospace),
                    modifier = Modifier.fillMaxWidth(),
                )
                OutlinedTextField(
                    value = guestPath,
                    onValueChange = {
                        guestPath = it
                        error = null
                    },
                    label = { Text(stringResource(strings.bind_guest_path)) },
                    singleLine = true,
                    shape = XyzShapes.Field,
                    textStyle = MaterialTheme.typography.bodyLarge.copy(fontFamily = FontFamily.Monospace),
                    modifier = Modifier.fillMaxWidth(),
                )
                if (error != null) {
                    Text(
                        text = stringResource(error!!),
                        color = MaterialTheme.colorScheme.error,
                        style = MaterialTheme.typography.bodyMedium,
                    )
                }
            }
        },
        confirmButton = {
            Button(
                enabled = hostPath.isNotBlank(),
                onClick = {
                    val outside = hostPath.trim()
                    val inside = guestPath.trim().ifEmpty { null }

                    error =
                        when {
                            !UserBindings.isValidHostPath(outside) -> strings.bind_invalid_host
                            inside != null && !UserBindings.isValidGuestPath(inside) -> strings.bind_invalid_guest
                            existing.contains(outside) -> strings.bind_duplicate
                            takenGuests.contains(inside ?: outside) -> strings.bind_duplicate_target
                            else -> null
                        }
                    if (error == null) onSave(outside, inside)
                },
            ) {
                Text(stringResource(strings.save))
            }
        },
        dismissButton = { TextButton(onClick = onDismiss) { Text(stringResource(strings.cancel)) } },
    )
}
