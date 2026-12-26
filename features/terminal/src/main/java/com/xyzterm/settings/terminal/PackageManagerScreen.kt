package com.xyzterm.settings.terminal

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.filled.List
import androidx.compose.material.icons.filled.KeyboardArrowUp
import androidx.compose.material.icons.filled.Refresh
import androidx.compose.material3.LinearWavyProgressIndicator
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.unit.dp
import com.xyzterm.components.InfoBlock
import com.xyzterm.components.SettingsItem
import com.xyzterm.components.XyzIconTile
import com.xyzterm.components.compose.preferences.base.PreferenceGroup
import com.xyzterm.components.compose.preferences.base.PreferenceLayout
import com.xyzterm.components.compose.utils.XyzShapes
import com.xyzterm.exec.ShellUtils
import com.xyzterm.exec.isTerminalInstalled
import com.xyzterm.resources.strings
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext

/** Runs apt-get/dpkg inside the terminal environment and shows the output. */
@Composable
fun PackageManagerScreen() {
    val scope = rememberCoroutineScope()
    var installed by remember { mutableStateOf(false) }
    var running by remember { mutableStateOf(false) }
    var action by remember { mutableStateOf("") }
    var output by remember { mutableStateOf("") }

    // Disk probe, never on the main thread.
    LaunchedEffect(Unit) { installed = withContext(Dispatchers.IO) { isTerminalInstalled() } }

    val missing = stringResource(strings.package_terminal_missing)
    val runningLabel = stringResource(strings.package_running)

    fun run(label: String, vararg command: String) {
        if (running) return
        if (!installed) {
            output = missing
            return
        }
        running = true
        action = label
        output = ""
        scope.launch {
            val result =
                withContext(Dispatchers.IO) {
                    runCatching { ShellUtils.runSandbox(*command, timeoutSeconds = 600) }.getOrNull()
                }
            output = buildString {
                append("$ ").append(command.joinToString(" ")).appendLine()
                if (result == null) {
                    appendLine("failed")
                } else {
                    appendLine("exit ${result.exitCode}")
                    if (result.output.isNotBlank()) appendLine(result.output)
                    if (result.error.isNotBlank()) appendLine(result.error)
                }
            }
            running = false
        }
    }

    PreferenceLayout(label = stringResource(strings.package_manager), backArrowVisible = true) {
        if (!installed) {
            InfoBlock(text = missing, warning = true)
        }
        PreferenceGroup(heading = stringResource(strings.package_manager)) {
            SettingsItem(
                label = stringResource(strings.package_update_indexes),
                description = "apt-get update",
                showSwitch = false,
                default = false,
                isEnabled = installed && !running,
                startWidget = {
                    XyzIconTile(icon = Icons.Default.Refresh, contentDescription = null)
                },
                sideEffect = { run("apt-get update", "apt-get", "update") },
            )
            SettingsItem(
                label = stringResource(strings.package_upgrade_all),
                description = "apt-get upgrade",
                showSwitch = false,
                default = false,
                isEnabled = installed && !running,
                startWidget = {
                    XyzIconTile(icon = Icons.Default.KeyboardArrowUp, contentDescription = null)
                },
                // -y: there is no terminal attached to answer apt's prompt.
                sideEffect = { run("apt-get upgrade", "apt-get", "upgrade", "-y") },
            )
            SettingsItem(
                label = stringResource(strings.package_list_installed),
                description = "dpkg-query -l",
                showSwitch = false,
                default = false,
                isEnabled = installed && !running,
                startWidget = {
                    XyzIconTile(icon = Icons.AutoMirrored.Filled.List, contentDescription = null)
                },
                sideEffect = { run("dpkg-query -l", "dpkg-query", "-l") },
            )
        }

        if (running || output.isNotEmpty()) {
            PreferenceGroup(heading = if (running) runningLabel else action) {
                if (running) {
                    LinearWavyProgressIndicator(
                        modifier = Modifier.fillMaxWidth().padding(horizontal = 16.dp, vertical = 12.dp),
                    )
                }
                if (output.isNotEmpty()) {
                    Box(
                        modifier =
                            Modifier.fillMaxWidth()
                                .padding(start = 20.dp, end = 20.dp, bottom = 16.dp)
                                .clip(XyzShapes.CardSmall)
                                .background(MaterialTheme.colorScheme.surfaceContainerHigh)
                                .padding(14.dp),
                    ) {
                        Text(
                            text = output,
                            style = MaterialTheme.typography.bodySmall,
                            fontFamily = FontFamily.Monospace,
                            modifier = Modifier.heightIn(max = 420.dp).verticalScroll(rememberScrollState()),
                        )
                    }
                }
            }
        }
    }
}
