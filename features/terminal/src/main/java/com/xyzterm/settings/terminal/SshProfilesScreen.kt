package com.xyzterm.settings.terminal

import androidx.activity.compose.LocalActivity
import androidx.appcompat.app.AppCompatActivity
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
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.navigation.NavController
import com.xyzterm.TerminalLauncher
import com.xyzterm.components.compose.m3.XyzButton
import com.xyzterm.components.compose.m3.XyzDialog
import com.xyzterm.components.compose.m3.XyzIconTile
import com.xyzterm.components.compose.m3.XyzTextButton
import com.xyzterm.components.compose.m3.XyzTextField
import com.xyzterm.components.compose.m3.XyzTonalButton
import com.xyzterm.components.compose.preferences.base.PreferenceLayoutLazyColumn
import com.xyzterm.components.compose.preferences.base.PreferenceTemplate
import com.xyzterm.components.compose.utils.XyzShapes
import com.xyzterm.icons.XyzIcons
import com.xyzterm.resources.getString
import com.xyzterm.resources.strings
import com.xyzterm.settings.Settings
import com.xyzterm.terminal.SshProfile
import com.xyzterm.terminal.decodeSshProfiles
import com.xyzterm.terminal.encodeSshProfiles
import com.xyzterm.terminal.isValidSshHost
import com.xyzterm.terminal.isValidSshPort
import com.xyzterm.terminal.isValidSshProfile
import com.xyzterm.terminal.sshArgs
import com.xyzterm.terminal.sshSessionId
import com.xyzterm.terminal.sshTarget
import com.xyzterm.utils.toast

/** Saved SSH destinations; connecting opens a normal terminal session running ssh. */
@Composable
fun SshProfilesScreen(@Suppress("UNUSED_PARAMETER") navController: NavController) {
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

    PreferenceLayoutLazyColumn(
        label = stringResource(strings.ssh_profiles),
        subtitle = stringResource(strings.ssh_profiles_desc),
        backArrowVisible = true,
        verticalArrangement = Arrangement.spacedBy(2.dp),
        fab = {
            if (profiles.isNotEmpty()) {
                Surface(
                    onClick = {
                        editing = null
                        showEditor = true
                    },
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
                        Icon(imageVector = XyzIcons.Add, contentDescription = null, modifier = Modifier.size(24.dp))
                        Text(
                            text = stringResource(strings.ssh_add_profile),
                            fontSize = 16.sp,
                            fontWeight = FontWeight.ExtraBold,
                        )
                    }
                }
            }
        },
    ) {
        if (profiles.isEmpty()) {
            item {
                Column(
                    modifier = Modifier.fillMaxWidth().padding(start = 40.dp, end = 40.dp, top = 48.dp),
                    horizontalAlignment = Alignment.CenterHorizontally,
                    verticalArrangement = Arrangement.spacedBy(20.dp),
                ) {
                    XyzIconTile(
                        icon = XyzIcons.Play,
                        size = 112.dp,
                        iconSize = 48.dp,
                        shape = XyzShapes.heroShape(),
                    )
                    Text(
                        text = stringResource(strings.ssh_no_profiles),
                        fontSize = 15.sp,
                        lineHeight = 22.sp,
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                        textAlign = TextAlign.Center,
                    )
                    XyzTonalButton(
                        text = stringResource(strings.ssh_add_profile),
                        icon = XyzIcons.Add,
                        height = 56.dp,
                        onClick = {
                            editing = null
                            showEditor = true
                        },
                    )
                }
            }
        } else {
            itemsIndexed(profiles, key = { _, p -> p }) { index, profile ->
                PreferenceTemplate(
                    modifier = Modifier.clickable { connect(profile) },
                    containerModifier = Modifier.padding(horizontal = 12.dp),
                    shape = XyzShapes.segmentedItem(index, profiles.size),
                    title = {
                        Text(
                            text = profile.name.ifBlank { sshTarget(profile) },
                            maxLines = 1,
                            overflow = androidx.compose.ui.text.style.TextOverflow.Ellipsis,
                        )
                    },
                    description = {
                        Text(
                            text = "${sshTarget(profile)}:${profile.port.ifBlank { "22" }}",
                            fontSize = 12.sp,
                            lineHeight = 18.sp,
                        )
                    },
                    startWidget = {
                        XyzIconTile(
                            icon = XyzIcons.Play,
                            size = 40.dp,
                            iconSize = 20.dp,
                        )
                    },
                    endWidget = {
                        Row(verticalAlignment = Alignment.CenterVertically) {
                            Surface(
                                onClick = {
                                    editing = profile
                                    showEditor = true
                                },
                                modifier = Modifier.size(44.dp),
                                shape = RoundedCornerShape(22.dp),
                                color = androidx.compose.ui.graphics.Color.Transparent,
                                contentColor = MaterialTheme.colorScheme.onSurfaceVariant,
                            ) {
                                Box(contentAlignment = Alignment.Center) {
                                    Icon(
                                        imageVector = XyzIcons.Edit,
                                        contentDescription = stringResource(strings.rename),
                                        modifier = Modifier.size(22.dp),
                                    )
                                }
                            }
                            Surface(
                                onClick = { persist(profiles - profile) },
                                modifier = Modifier.size(44.dp),
                                shape = RoundedCornerShape(22.dp),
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
                        }
                    },
                )
            }

            item {
                Text(
                    text = stringResource(strings.ssh_tap_to_open),
                    fontSize = 12.5.sp,
                    lineHeight = 18.sp,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                    modifier = Modifier.padding(start = 28.dp, end = 28.dp, top = 10.dp),
                )
            }
        }

        item { Spacer(modifier = Modifier.height(96.dp)) }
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

    val hostInvalid = host.isNotBlank() && !isValidSshHost(host.trim())
    val portInvalid = port.isNotBlank() && !isValidSshPort(port.trim())

    XyzDialog(
        onDismissRequest = onDismiss,
        title = stringResource(if (initial == null) strings.ssh_add_profile else strings.ssh_edit_profile),
        content = {
            Column(verticalArrangement = Arrangement.spacedBy(12.dp)) {
                XyzTextField(
                    value = host,
                    onValueChange = { host = it },
                    label = stringResource(strings.ssh_host),
                    isError = hostInvalid,
                    supportingText = if (hostInvalid) stringResource(strings.name_invalid_err) else null,
                    monospace = true,
                )
                Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                    XyzTextField(
                        value = user,
                        onValueChange = { user = it },
                        label = stringResource(strings.ssh_username),
                        modifier = Modifier.weight(1f),
                        monospace = true,
                    )
                    XyzTextField(
                        value = port,
                        onValueChange = { port = it.filter(Char::isDigit) },
                        label = stringResource(strings.ssh_port),
                        modifier = Modifier.width(84.dp),
                        isError = portInvalid,
                        keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Number),
                        monospace = true,
                    )
                }
                XyzTextField(
                    value = name,
                    onValueChange = { name = it },
                    label = stringResource(strings.name),
                )
            }
        },
        buttons = {
            XyzTextButton(text = stringResource(strings.cancel), onClick = onDismiss)
            Spacer(modifier = Modifier.width(8.dp))
            XyzButton(
                text = stringResource(strings.save),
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
            )
        },
    )
}
