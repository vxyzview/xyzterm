package com.xyzterm.settings.terminal

import androidx.activity.compose.LocalActivity
import androidx.appcompat.app.AppCompatActivity
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.PlayArrow
import androidx.compose.material.icons.outlined.Add
import androidx.compose.material.icons.outlined.Delete
import androidx.compose.material.icons.outlined.Edit
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Button
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.unit.dp
import androidx.navigation.NavController
import com.xyzterm.TerminalLauncher
import com.xyzterm.components.InfoBlock
import com.xyzterm.components.XyzIconTile
import com.xyzterm.components.compose.preferences.base.PreferenceGroup
import com.xyzterm.components.compose.preferences.base.PreferenceLayout
import com.xyzterm.components.compose.preferences.base.PreferenceTemplate
import com.xyzterm.components.compose.utils.XyzShapes
import com.xyzterm.components.compose.utils.pressScale
import com.xyzterm.resources.getString
import com.xyzterm.resources.strings
import com.xyzterm.settings.Settings
import com.xyzterm.terminal.SshProfile
import com.xyzterm.terminal.decodeSshProfiles
import com.xyzterm.terminal.encodeSshProfiles
import com.xyzterm.terminal.isValidSshHost
import com.xyzterm.terminal.isValidSshProfile
import com.xyzterm.terminal.isValidSshUser
import com.xyzterm.terminal.sshArgs
import com.xyzterm.terminal.sshSessionId
import com.xyzterm.terminal.sshTarget
import com.xyzterm.utils.toast

/** Saved SSH destinations; connecting opens a normal terminal session running ssh. */
@Composable
fun SshProfilesScreen(navController: NavController) {
    val activity = LocalActivity.current as? AppCompatActivity
    var profiles by remember(Settings.ssh_profiles) { mutableStateOf(decodeSshProfiles(Settings.ssh_profiles)) }
    var editing by remember { mutableStateOf<SshProfile?>(null) }
    var showEditor by remember { mutableStateOf(false) }

    fun persist(next: List<SshProfile>) {
        profiles = next
        Settings.ssh_profiles = encodeSshProfiles(next)
    }

    fun connect(profile: SshProfile) {
        val act = activity ?: return
        if (TerminalLauncher.handler == null) {
            toast(strings.terminal_feature.getString())
            return
        }
        TerminalLauncher.launch(
            activity = act,
            exe = "ssh",
            args = sshArgs(profile).toTypedArray(),
            id = sshSessionId(profile),
        )
    }

    PreferenceLayout(label = stringResource(strings.ssh_profiles), backArrowVisible = true) {
        if (profiles.isEmpty()) {
            InfoBlock(
                icon = {
                    Icon(
                        imageVector = Icons.Default.PlayArrow,
                        contentDescription = null,
                        tint = MaterialTheme.colorScheme.onSecondaryContainer,
                    )
                },
                text = stringResource(strings.ssh_no_profiles),
            )
        }

        PreferenceGroup(heading = stringResource(strings.ssh_profiles)) {
            profiles.forEach { profile ->
                PreferenceTemplate(
                    modifier = Modifier.clickable(role = Role.Button) { connect(profile) }.pressScale(),
                    startWidget = {
                        XyzIconTile(icon = Icons.Default.PlayArrow, contentDescription = null)
                    },
                    title = {
                        Text(
                            text = profile.name.ifBlank { sshTarget(profile) },
                            fontWeight = FontWeight.Bold,
                        )
                    },
                    description = {
                        Text(
                            text = "${sshTarget(profile)}:${profile.port.ifBlank { "22" }}",
                            fontFamily = FontFamily.Monospace,
                            style = MaterialTheme.typography.bodySmall,
                        )
                    },
                    endWidget = {
                        Row(verticalAlignment = Alignment.CenterVertically) {
                            IconButton(
                                onClick = {
                                    editing = profile
                                    showEditor = true
                                },
                            ) {
                                Icon(
                                    imageVector = Icons.Outlined.Edit,
                                    contentDescription = stringResource(strings.rename),
                                    tint = MaterialTheme.colorScheme.onSurfaceVariant,
                                )
                            }
                            IconButton(onClick = { persist(profiles - profile) }) {
                                Icon(
                                    imageVector = Icons.Outlined.Delete,
                                    contentDescription = stringResource(strings.delete),
                                    tint = MaterialTheme.colorScheme.onSurfaceVariant,
                                )
                            }
                        }
                    },
                )
            }

            PreferenceTemplate(
                modifier =
                    Modifier.clickable(role = Role.Button) {
                            editing = null
                            showEditor = true
                        }
                        .pressScale(),
                startWidget = {
                    XyzIconTile(
                        icon = Icons.Outlined.Add,
                        contentDescription = null,
                        containerColor = MaterialTheme.colorScheme.primaryContainer,
                        contentColor = MaterialTheme.colorScheme.onPrimaryContainer,
                    )
                },
                title = { Text(stringResource(strings.ssh_add_profile), fontWeight = FontWeight.Bold) },
                description = { Text(stringResource(strings.ssh_profiles_desc)) },
            )
        }
    }

    if (showEditor) {
        SshProfileDialog(
            initial = editing,
            onDismiss = { showEditor = false },
            onSave = { profile ->
                val existing = editing
                persist(
                    if (existing == null) profiles + profile else profiles.map { if (it == existing) profile else it },
                )
                showEditor = false
                toast(strings.ssh_saved)
            },
        )
    }
}

@Composable
private fun SshProfileDialog(
    initial: SshProfile?,
    onDismiss: () -> Unit,
    onSave: (SshProfile) -> Unit,
) {
    var name by remember { mutableStateOf(initial?.name.orEmpty()) }
    var host by remember { mutableStateOf(initial?.host.orEmpty()) }
    var user by remember { mutableStateOf(initial?.user.orEmpty()) }
    var port by remember { mutableStateOf(initial?.port?.ifBlank { "22" } ?: "22") }

    AlertDialog(
        onDismissRequest = onDismiss,
        shape = XyzShapes.Dialog,
        containerColor = MaterialTheme.colorScheme.surfaceContainerHigh,
        title = { Text(stringResource(strings.ssh_add_profile), style = MaterialTheme.typography.headlineSmall) },
        text = {
            Column(
                modifier = Modifier.fillMaxWidth().padding(top = 4.dp),
                verticalArrangement = Arrangement.spacedBy(12.dp),
            ) {
                OutlinedTextField(
                    value = host,
                    onValueChange = { host = it },
                    label = { Text(stringResource(strings.ssh_host)) },
                    singleLine = true,
                    isError = host.isNotBlank() && !isValidSshHost(host.trim()),
                    supportingText =
                        if (host.isNotBlank() && !isValidSshHost(host.trim())) {
                            { Text(stringResource(strings.name_invalid_err)) }
                        } else null,
                    shape = XyzShapes.Field,
                    textStyle = MaterialTheme.typography.bodyLarge.copy(fontFamily = FontFamily.Monospace),
                    modifier = Modifier.fillMaxWidth(),
                )
                Row(horizontalArrangement = Arrangement.spacedBy(12.dp)) {
                    OutlinedTextField(
                        value = user,
                        onValueChange = { user = it },
                        label = { Text(stringResource(strings.ssh_username)) },
                        singleLine = true,
                        isError = !isValidSshUser(user.trim()),
                        shape = XyzShapes.Field,
                        textStyle = MaterialTheme.typography.bodyLarge.copy(fontFamily = FontFamily.Monospace),
                        modifier = Modifier.weight(1.4f),
                    )
                    OutlinedTextField(
                        value = port,
                        onValueChange = { port = it.filter(Char::isDigit) },
                        label = { Text(stringResource(strings.ssh_port)) },
                        singleLine = true,
                        keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Number),
                        shape = XyzShapes.Field,
                        textStyle = MaterialTheme.typography.bodyLarge.copy(fontFamily = FontFamily.Monospace),
                        modifier = Modifier.weight(1f),
                    )
                }
                OutlinedTextField(
                    value = name,
                    onValueChange = { name = it },
                    label = { Text(stringResource(strings.name)) },
                    singleLine = true,
                    shape = XyzShapes.Field,
                    modifier = Modifier.fillMaxWidth(),
                )
            }
        },
        confirmButton = {
            Button(
                enabled = isValidSshProfile(SshProfile(name, user, host, port)),
                onClick = {
                    onSave(
                        SshProfile(
                            name = name.trim(),
                            user = user.trim(),
                            host = host.trim(),
                            port = port.ifBlank { "22" },
                        ),
                    )
                },
            ) {
                Text(stringResource(strings.save))
            }
        },
        dismissButton = {
            TextButton(onClick = onDismiss) { Text(stringResource(strings.cancel)) }
        },
    )
}
