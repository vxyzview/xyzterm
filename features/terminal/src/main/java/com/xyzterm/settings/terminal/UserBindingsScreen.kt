package com.xyzterm.settings.terminal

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
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import com.xyzterm.components.InfoBlock
import com.xyzterm.components.compose.m3.XyzButton
import com.xyzterm.components.compose.m3.XyzDialog
import com.xyzterm.components.compose.m3.XyzIconTile
import com.xyzterm.components.compose.m3.XyzTextButton
import com.xyzterm.components.compose.m3.XyzTextField
import com.xyzterm.components.compose.m3.XyzTonalButton
import com.xyzterm.components.compose.preferences.base.PreferenceLayoutLazyColumn
import com.xyzterm.components.compose.preferences.base.PreferenceTemplate
import com.xyzterm.components.compose.utils.XyzShapes
import com.xyzterm.exec.Binding
import com.xyzterm.exec.UserBindings
import com.xyzterm.icons.XyzIcons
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

    PreferenceLayoutLazyColumn(
        label = stringResource(strings.custom_binds),
        subtitle = stringResource(strings.custom_binds_desc),
        backArrowVisible = true,
        verticalArrangement = Arrangement.spacedBy(2.dp),
        fab = {
            if (bindings.isNotEmpty()) {
                Surface(
                    onClick = { showAddDialog = true },
                    shape = RoundedCornerShape(16.dp),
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
                        Icon(
                            imageVector = XyzIcons.Add,
                            contentDescription = null,
                            modifier = Modifier.size(24.dp),
                        )
                        Text(
                            text = stringResource(strings.bind_add),
                            fontSize = 16.sp,
                            fontWeight = FontWeight.ExtraBold,
                        )
                    }
                }
            }
        },
    ) {
        item {
            InfoBlock(
                text = stringResource(strings.bind_warning),
                warning = true,
                modifier = Modifier.padding(bottom = 10.dp),
            )
        }

        if (bindings.isEmpty()) {
            item {
                Column(
                    modifier = Modifier.fillMaxWidth().padding(start = 40.dp, end = 40.dp, top = 48.dp),
                    horizontalAlignment = Alignment.CenterHorizontally,
                    verticalArrangement = Arrangement.spacedBy(20.dp),
                ) {
                    XyzIconTile(
                        icon = XyzIcons.Folder,
                        size = 112.dp,
                        iconSize = 48.dp,
                        shape = XyzShapes.heroShape(),
                    )
                    Text(
                        text = stringResource(strings.custom_binds_empty),
                        fontSize = 15.sp,
                        lineHeight = 22.sp,
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                        textAlign = TextAlign.Center,
                    )
                    XyzTonalButton(
                        text = stringResource(strings.bind_add),
                        icon = XyzIcons.Add,
                        height = 56.dp,
                        onClick = { showAddDialog = true },
                    )
                }
            }
        } else {
            itemsIndexed(bindings, key = { _, binding -> binding }) { index, binding ->
                val guest = binding.inside
                PreferenceTemplate(
                    containerModifier = Modifier.padding(horizontal = 12.dp),
                    shape = XyzShapes.segmentedItem(index, bindings.size),
                    title = {
                        Text(
                            text = binding.outside,
                            fontSize = 13.sp,
                            lineHeight = 20.sp,
                            fontWeight = FontWeight.Normal,
                            color = MaterialTheme.colorScheme.onSurface,
                            maxLines = 3,
                            overflow = TextOverflow.Ellipsis,
                        )
                    },
                    description = {
                        Text(
                            text =
                                if (guest != null && guest != binding.outside) {
                                    stringResource(strings.bind_guest_value, guest)
                                } else {
                                    stringResource(strings.bind_same_path_in_debian)
                                },
                            fontSize = 13.5.sp,
                            lineHeight = 18.sp,
                            fontWeight = FontWeight.SemiBold,
                            color = MaterialTheme.colorScheme.primary,
                        )
                    },
                    startWidget = {
                        XyzIconTile(
                            icon = XyzIcons.Folder,
                            size = 40.dp,
                            iconSize = 20.dp,
                        )
                    },
                    endWidget = {
                        Surface(
                            onClick = { persist(bindings.toMutableList().apply { remove(binding) }) },
                            modifier = Modifier.size(48.dp),
                            shape = XyzShapes.Pill,
                            color = androidx.compose.ui.graphics.Color.Transparent,
                            contentColor = MaterialTheme.colorScheme.onSurfaceVariant,
                        ) {
                            Box(contentAlignment = Alignment.Center) {
                                Icon(
                                    imageVector = XyzIcons.Trash,
                                    contentDescription = stringResource(strings.delete),
                                    modifier = Modifier.size(22.dp),
                                )
                            }
                        }
                    },
                )
            }
        }

        item { Spacer(modifier = Modifier.height(96.dp)) }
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

    val hostError = error == strings.bind_invalid_host || error == strings.bind_duplicate
    val guestError = error == strings.bind_invalid_guest || error == strings.bind_duplicate_target

    XyzDialog(
        onDismissRequest = onDismiss,
        title = stringResource(strings.bind_add),
        content = {
            Column(verticalArrangement = Arrangement.spacedBy(12.dp)) {
                XyzTextField(
                    value = hostPath,
                    onValueChange = {
                        hostPath = it
                        error = null
                    },
                    label = stringResource(strings.bind_host_path_label),
                    isError = hostError,
                    supportingText =
                        if (hostError && error != null) {
                            stringResource(error!!)
                        } else {
                            stringResource(strings.bind_host_path_example)
                        },
                    monospace = true,
                )
                XyzTextField(
                    value = guestPath,
                    onValueChange = {
                        guestPath = it
                        error = null
                    },
                    label = stringResource(strings.bind_guest_path_label),
                    isError = guestError,
                    supportingText =
                        if (guestError && error != null) {
                            stringResource(error!!)
                        } else {
                            stringResource(strings.bind_guest_path_hint)
                        },
                    monospace = true,
                )
            }
        },
        buttons = {
            XyzTextButton(
                text = stringResource(strings.cancel),
                onClick = onDismiss,
            )
            Spacer(modifier = Modifier.width(8.dp))
            XyzButton(
                text = stringResource(strings.save),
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
            )
        },
    )
}
