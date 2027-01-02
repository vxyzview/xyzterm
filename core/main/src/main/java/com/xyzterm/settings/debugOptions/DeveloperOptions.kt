@file:OptIn(androidx.compose.material3.ExperimentalMaterial3ExpressiveApi::class)

package com.xyzterm.settings.debugOptions

import androidx.activity.compose.LocalActivity
import androidx.appcompat.app.AppCompatDelegate
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.material3.LinearWavyProgressIndicator
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.mutableLongStateOf
import androidx.compose.runtime.remember
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.navigation.NavController
import com.xyzterm.activities.settings.SettingsRoutes
import com.xyzterm.components.SettingsItem
import com.xyzterm.components.compose.m3.rowTitle
import com.xyzterm.components.compose.preferences.base.PreferenceGroup
import com.xyzterm.components.compose.preferences.base.PreferenceLayout
import com.xyzterm.components.compose.utils.XyzShapes
import com.xyzterm.icons.XyzIcons
import com.xyzterm.resources.getString
import com.xyzterm.resources.strings
import com.xyzterm.settings.Settings
import com.xyzterm.utils.application
import com.xyzterm.utils.dialogRes
import com.xyzterm.utils.toast
import kotlin.time.Duration.Companion.milliseconds
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.DelicateCoroutinesApi
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.delay
import kotlinx.coroutines.isActive
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext

private var flipperJob: Job? = null

/** Owner scope for the debug theme flipper; replaces GlobalScope so it is cancellable. */
private val flipperScope = CoroutineScope(SupervisorJob() + Dispatchers.IO)

@OptIn(DelicateCoroutinesApi::class)
@Composable
fun DeveloperOptions(
    navController: NavController,
) {
    val activity = LocalActivity.current

    val usedMemory = remember { mutableLongStateOf(0L) }
    val totalMemory = remember { mutableLongStateOf(1L) }

    LaunchedEffect(Unit) {
        withContext(Dispatchers.IO) {
            while (isActive) {
                delay(1000.milliseconds)
                val runtime = Runtime.getRuntime()
                val used = (runtime.totalMemory() - runtime.freeMemory()) / (1024 * 1024)
                val total = runtime.maxMemory() / (1024 * 1024)
                if (usedMemory.longValue != used) usedMemory.longValue = used
                if (totalMemory.longValue != total) totalMemory.longValue = total
            }
        }
    }

    PreferenceLayout(label = stringResource(strings.debug_options)) {
        PreferenceGroup(heading = stringResource(strings.general)) {
            SettingsItem(
                label = stringResource(strings.force_crash),
                description = stringResource(strings.force_crash_desc),
                showSwitch = false,
                default = false,
                icon = XyzIcons.Bolt,
                tileContainerColor = MaterialTheme.colorScheme.errorContainer,
                tileContentColor = MaterialTheme.colorScheme.onErrorContainer,
                sideEffect = {
                    dialogRes(
                        activity = activity,
                        title = strings.force_crash.getString(),
                        msg = strings.force_crash_confirm.getString(),
                        icon = XyzIcons.Bolt,
                        tone = com.xyzterm.components.compose.m3.XyzDialogTone.Error,
                        onCancel = {},
                        onOk = { Thread { throw HarmlessException("Force crash") }.start() },
                    )
                },
            )

            Column(
                modifier =
                    Modifier.fillMaxWidth()
                        .clip(XyzShapes.ListItem)
                        .background(MaterialTheme.colorScheme.surfaceContainer)
                        .padding(16.dp),
                verticalArrangement = Arrangement.spacedBy(8.dp),
            ) {
                Row(
                    modifier = Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.SpaceBetween,
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    Text(
                        text = stringResource(strings.memory_usage),
                        style = MaterialTheme.typography.rowTitle,
                    )
                    Text(
                        text = "${usedMemory.longValue}/${totalMemory.longValue}MB",
                        fontFamily = FontFamily.Monospace,
                        fontWeight = FontWeight.SemiBold,
                        style = MaterialTheme.typography.bodyMedium,
                        color = MaterialTheme.colorScheme.primary,
                    )
                }
                val fraction =
                    (usedMemory.longValue.toFloat() / totalMemory.longValue.coerceAtLeast(1L).toFloat()).coerceIn(
                        0f,
                        1f,
                    )
                LinearWavyProgressIndicator(
                    progress = { fraction },
                    modifier = Modifier.fillMaxWidth().height(20.dp),
                    color = MaterialTheme.colorScheme.primary,
                    trackColor = MaterialTheme.colorScheme.secondaryContainer,
                )
            }

            SettingsItem(
                label = stringResource(strings.strict_mode),
                description = stringResource(strings.strict_mode_desc),
                showSwitch = true,
                default = Settings.strict_mode,
                icon = XyzIcons.Shield,
                sideEffect = { Settings.strict_mode = it },
            )

            SettingsItem(
                label = stringResource(strings.anr_watchdog),
                description = stringResource(strings.anr_watchdog_desc),
                default = Settings.anr_watchdog,
                icon = XyzIcons.History,
                sideEffect = { Settings.anr_watchdog = it },
            )

            SettingsItem(
                label = stringResource(strings.desktop_mode),
                description = stringResource(strings.desktop_mode_desc),
                showSwitch = true,
                default = Settings.desktop_mode,
                icon = XyzIcons.Fullscreen,
                sideEffect = { Settings.desktop_mode = it },
            )

            SettingsItem(
                label = stringResource(strings.theme_flipper),
                description = stringResource(strings.theme_flipper_desc),
                showSwitch = true,
                default = Settings.theme_flipper,
                icon = XyzIcons.Brightness,
                sideEffect = {
                    Settings.theme_flipper = it
                    if (it) {
                        startThemeFlipperIfNotRunning()
                    }
                },
            )

            SettingsItem(
                label = stringResource(strings.reset_consent),
                description = stringResource(strings.reset_consent_desc),
                showSwitch = false,
                default = false,
                icon = XyzIcons.Refresh,
                sideEffect = {
                    Settings.shown_disclaimer = false
                    toast(strings.restart_required)
                },
            )
        }

        PreferenceGroup(heading = stringResource(strings.logs)) {
            SettingsItem(
                label = stringResource(strings.verbose_errors),
                description = stringResource(strings.verbose_errors_desc),
                showSwitch = true,
                default = Settings.verbose_error,
                icon = XyzIcons.Warning,
                tileContainerColor = MaterialTheme.colorScheme.tertiaryContainer,
                tileContentColor = MaterialTheme.colorScheme.onTertiaryContainer,
                sideEffect = { Settings.verbose_error = it },
            )

            SettingsItem(
                label = stringResource(strings.enable_logcat),
                description = stringResource(strings.enable_logcat_desc),
                showSwitch = true,
                default = Settings.enable_logcat,
                icon = XyzIcons.Terminal,
                sideEffect = {
                    Settings.enable_logcat = it
                    if (it) {
                        LogcatService.start(application!!)
                    } else {
                        LogcatService.stop(application!!)
                    }
                },
            )

            SettingsItem(
                label = stringResource(strings.view_logs),
                description = stringResource(strings.view_app_logs),
                default = false,
                showSwitch = false,
                icon = XyzIcons.List,
                endWidget = { com.xyzterm.settings.Chevron() },
                onClick = { navController.navigate(SettingsRoutes.AppLogs.route) },
            )
        }
    }
}

fun startThemeFlipperIfNotRunning() {
    if (flipperJob == null || flipperJob?.isActive?.not() == true) {
        flipperJob = flipperScope.launch {
            runCatching {
                while (isActive && Settings.theme_flipper) {
                    delay(7000.milliseconds)

                    val mode =
                        if (Settings.theme_mode == AppCompatDelegate.MODE_NIGHT_NO) {
                            AppCompatDelegate.MODE_NIGHT_YES
                        } else {
                            AppCompatDelegate.MODE_NIGHT_NO
                        }

                    Settings.theme_mode = mode

                    withContext(Dispatchers.Main) { AppCompatDelegate.setDefaultNightMode(mode) }
                }
            }
                .onFailure { it.printStackTrace() }
        }
    }
}

class HarmlessException(msg: String) : Exception(msg)
