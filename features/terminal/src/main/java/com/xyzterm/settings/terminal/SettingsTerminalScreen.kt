package com.xyzterm.settings.terminal

import android.view.WindowManager
import androidx.activity.compose.LocalActivity
import androidx.appcompat.app.AppCompatActivity
import androidx.compose.foundation.clickable
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.outlined.Delete
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.Role
import androidx.navigation.NavController
import com.termux.terminal.TerminalEmulator
import com.xyzterm.DefaultScope
import com.xyzterm.DocumentProvider
import com.xyzterm.activities.settings.SettingsRoutes
import com.xyzterm.activities.terminal.Terminal
import com.xyzterm.components.NextScreenCard
import com.xyzterm.components.PreferenceList
import com.xyzterm.components.RoundedValueSlider
import com.xyzterm.components.SettingsItem
import com.xyzterm.components.SteppedValueSlider
import com.xyzterm.components.XyzIconTile
import com.xyzterm.components.compose.preferences.base.PreferenceGroup
import com.xyzterm.components.compose.preferences.base.PreferenceLayout
import com.xyzterm.components.compose.preferences.base.PreferenceTemplate
import com.xyzterm.components.compose.preferences.switch.PreferenceSwitch
import com.xyzterm.components.compose.utils.pressScale
import com.xyzterm.file.child
import com.xyzterm.file.deleteSafely
import com.xyzterm.file.localBinDir
import com.xyzterm.file.localDir
import com.xyzterm.file.localLibDir
import com.xyzterm.file.sandboxDir
import com.xyzterm.resources.drawables
import com.xyzterm.resources.getString
import com.xyzterm.resources.strings
import com.xyzterm.settings.Settings
import com.xyzterm.terminal.SessionService
import com.xyzterm.terminal.resetTerminalFiles
import com.xyzterm.terminal.tawcrootStoreDir
import com.xyzterm.terminal.terminalView
import com.xyzterm.utils.LoadingPopup
import com.xyzterm.utils.dialogRes
import com.xyzterm.utils.dpToPx
import com.xyzterm.utils.toast
import kotlinx.coroutines.DelicateCoroutinesApi
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.NonCancellable
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext

enum class TerminalCursorStyle(val value: String, val stringRes: Int) {
    BLOCK("block", strings.block),
    BAR("bar", strings.bar),
    UNDERLINE("underline", strings.underline);

    companion object {
        fun fromString(value: String): TerminalCursorStyle {
            return entries.firstOrNull { it.value == value } ?: BLOCK
        }
    }
}

@Composable
fun SettingsTerminalScreen(navController: NavController) {
    PreferenceLayout(label = stringResource(id = strings.terminal), backArrowVisible = true) {
        PreferenceGroup(heading = stringResource(strings.appearance)) {
            NextScreenCard(
                label = stringResource(strings.appearance),
                description = stringResource(strings.terminal_hub_appearance_desc),
                navController = navController,
                route = SettingsRoutes.TerminalAppearance,
                iconRes = drawables.palette,
            )
        }
        PreferenceGroup(heading = stringResource(strings.input)) {
            NextScreenCard(
                label = stringResource(strings.input),
                description = stringResource(strings.terminal_hub_input_desc),
                navController = navController,
                route = SettingsRoutes.TerminalInput,
                iconRes = drawables.keyboard,
            )
        }
        PreferenceGroup(heading = stringResource(strings.user_data)) {
            NextScreenCard(
                label = stringResource(strings.user_data),
                description = stringResource(strings.terminal_hub_data_desc),
                navController = navController,
                route = SettingsRoutes.TerminalData,
                iconRes = drawables.refresh,
            )
        }
        PreferenceGroup(heading = stringResource(strings.advanced)) {
            NextScreenCard(
                label = stringResource(strings.advanced),
                description = stringResource(strings.terminal_hub_advanced_desc),
                navController = navController,
                route = SettingsRoutes.TerminalAdvanced,
                iconRes = drawables.build,
            )
        }
    }
}

@OptIn(DelicateCoroutinesApi::class)
@Composable
fun TerminalAdvancedSettings(navController: NavController) {
    PreferenceLayout(label = stringResource(strings.advanced), backArrowVisible = true) {
        val context = LocalContext.current
        val activity = LocalActivity.current as? AppCompatActivity
        PreferenceGroup(heading = stringResource(strings.advanced)) {
            SettingsItem(
                label = stringResource(strings.failsafe_mode),
                description = stringResource(strings.failsafe_mode_desc),
                default = !Settings.sandbox,
                sideEffect = { Settings.sandbox = !it },
            )

            PreferenceList(
                label = stringResource(strings.default_shell),
                description = stringResource(strings.default_shell_desc),
                items = listOf("bash", "sh", "zsh", "fish").map { it to it },
                selectedItem = Settings.default_shell,
                onItemSelected = {
                    Settings.default_shell = it
                    toast(strings.restart_required)
                },
            )

            SettingsItem(
                label = stringResource(strings.bell_vibration),
                description = stringResource(strings.bell_vibration_desc),
                default = Settings.bell_vibration,
                sideEffect = { Settings.bell_vibration = it },
            )

            SettingsItem(
                label = stringResource(strings.command_finished_notifications),
                description = stringResource(strings.command_finished_notifications_desc),
                default = Settings.command_finished_notifications,
                sideEffect = { Settings.command_finished_notifications = it },
            )

            SettingsItem(
                label = stringResource(strings.restore_all_sessions),
                description = stringResource(strings.restore_all_sessions_desc),
                default = Settings.restore_all_sessions,
                sideEffect = { Settings.restore_all_sessions = it },
            )

            NextScreenCard(
                label = stringResource(strings.terminal_health),
                description = stringResource(strings.terminal_health_desc),
                navController = navController,
                route = SettingsRoutes.TerminalCheck,
                iconRes = drawables.build,
            )
        }
    }
}

@OptIn(DelicateCoroutinesApi::class)
@Composable
fun TerminalAppearanceSettings(navController: NavController) {
    PreferenceLayout(label = stringResource(strings.appearance), backArrowVisible = true) {
        val context = LocalContext.current
        val activity = LocalActivity.current as? AppCompatActivity
        PreferenceGroup(heading = stringResource(strings.appearance)) {
            SteppedValueSlider(
                label = stringResource(strings.text_size),
                min = 10,
                max = 20,
                default = Settings.terminal_font_size,
                onValueChanged = {
                    Settings.terminal_font_size = it
                    terminalView.get()?.setTextSize(dpToPx(it.toFloat(), context))
                },
            )

            NextScreenCard(
                label = stringResource(strings.manage_terminal_font),
                description = stringResource(strings.manage_terminal_font_desc),
                navController = navController,
                route = SettingsRoutes.TerminalFontScreen,
                iconRes = drawables.palette,
            )

            PreferenceList(
                label = stringResource(strings.cursor_style),
                description = stringResource(strings.cursor_style_desc),
                items = TerminalCursorStyle.entries.map { it to stringResource(it.stringRes) },
                selectedItem = TerminalCursorStyle.fromString(Settings.terminal_cursor_style),
                onItemSelected = { Settings.terminal_cursor_style = it.value },
            )

            SettingsItem(
                label = stringResource(strings.keep_screen_on),
                description = stringResource(strings.keep_screen_on_desc),
                default = Settings.terminal_keep_screen_on,
                sideEffect = {
                    Settings.terminal_keep_screen_on = it
                    // Apply live: both the view flag and the window flag set by
                    // the terminal host must follow, not just after a restart.
                    val window = Terminal.instance?.window
                    if (it) {
                        window?.addFlags(WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON)
                    } else {
                        window?.clearFlags(WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON)
                    }
                    terminalView.get()?.keepScreenOn = it
                },
            )
        }
    }
}

@OptIn(DelicateCoroutinesApi::class)
@Composable
fun TerminalDataSettings(navController: NavController) {
    PreferenceLayout(label = stringResource(strings.user_data), backArrowVisible = true) {
        val activity = LocalActivity.current as? AppCompatActivity
        PreferenceGroup(heading = stringResource(strings.user_data)) {
            NextScreenCard(
                label = stringResource(strings.manage_backups),
                description = stringResource(strings.manage_backups_desc),
                navController = navController,
                route = SettingsRoutes.TerminalBackups,
                iconRes = drawables.refresh,
            )

            NextScreenCard(
                label = stringResource(strings.custom_binds),
                description = stringResource(strings.custom_binds_desc),
                navController = navController,
                route = SettingsRoutes.TerminalBinds,
                iconRes = drawables.terminal,
            )

            NextScreenCard(
                label = stringResource(strings.ssh_profiles),
                description = stringResource(strings.ssh_profiles_desc),
                navController = navController,
                route = SettingsRoutes.TerminalSshProfiles,
                iconRes = drawables.terminal,
            )

            NextScreenCard(
                label = stringResource(strings.package_manager),
                description = stringResource(strings.package_manager_desc),
                navController = navController,
                route = SettingsRoutes.TerminalPackages,
                iconRes = drawables.build,
            )

            PreferenceTemplate(
                modifier =
                    Modifier.clickable(role = Role.Button) {
                            dialogRes(
                                activity = activity,
                                title = strings.attention.getString(),
                                msg = strings.uninstall_terminal_warning.getString(),
                                onCancel = {},
                                okRes = strings.delete,
                                onOk = {
                                    // Deleting the rootfs under live shells strands them on deleted files.
                                    if (SessionService.instance?.hasActiveWork() == true) {
                                        toast(strings.uninstall_sessions_active)
                                        return@dialogRes
                                    }
                                    DefaultScope.launch(Dispatchers.IO) {
                                        val loading = LoadingPopup(activity, null)
                                        withContext(Dispatchers.Main) { runCatching { loading.show() } }
                                        try {
                                            // deleteSafely: the trees contain symlinks (guest paths,
                                            // user links to shared storage); deleting through them
                                            // would wipe their targets.
                                            localBinDir().deleteSafely()
                                            localLibDir().deleteSafely()
                                            val root = sandboxDir()
                                            root.deleteSafely()
                                            tawcrootStoreDir(root).deleteSafely()
                                            localDir().child(".terminal_setup_ok_DO_NOT_REMOVE").delete()
                                        } catch (e: Exception) {}
                                        resetTerminalFiles()
                                        SessionService.instance?.clearSavedSessions()
                                        withContext(Dispatchers.Main + NonCancellable) {
                                            try {
                                                loading.hide()
                                            } catch (e: Exception) {}
                                            toast(strings.success)
                                        }
                                    }
                                },
                            )
                        }
                        .pressScale(),
                startWidget = {
                    XyzIconTile(
                        icon = Icons.Outlined.Delete,
                        contentDescription = null,
                        containerColor = MaterialTheme.colorScheme.errorContainer,
                        contentColor = MaterialTheme.colorScheme.onErrorContainer,
                    )
                },
                title = {
                    Text(
                        text = stringResource(strings.uninstall),
                        color = MaterialTheme.colorScheme.error,
                    )
                },
                description = { Text(stringResource(strings.uninstall_terminal)) },
            )
        }
    }
}

@OptIn(DelicateCoroutinesApi::class)
@Composable
fun TerminalInputSettings(navController: NavController) {
    PreferenceLayout(label = stringResource(strings.input), backArrowVisible = true) {
        val context = LocalContext.current
        val activity = LocalActivity.current as? AppCompatActivity
        PreferenceGroup(heading = stringResource(strings.input)) {
            SettingsItem(
                label = stringResource(strings.show_extra_keys),
                description = stringResource(strings.show_extra_keys_desc),
                default = Settings.terminal_show_extra_keys,
                sideEffect = { Settings.terminal_show_extra_keys = it },
            )

            NextScreenCard(
                label = stringResource(strings.change_extra_keys),
                description = stringResource(strings.change_extra_keys_desc),
                navController = navController,
                route = SettingsRoutes.TerminalExtraKeys,
                iconRes = drawables.keyboard,
            )

            NextScreenCard(
                label = stringResource(strings.manage_snippets),
                description = stringResource(strings.manage_snippets_desc),
                navController = navController,
                route = SettingsRoutes.TerminalSnippets,
                iconRes = drawables.terminal,
            )

            SettingsItem(
                label = stringResource(strings.clipboard_keybindings),
                description = stringResource(strings.clipboard_keybindings_desc),
                default = Settings.terminal_clipboard_keybindings,
                sideEffect = { Settings.terminal_clipboard_keybindings = it },
            )

            SettingsItem(
                label = stringResource(strings.gamepad_input),
                description = stringResource(strings.gamepad_input_desc),
                default = Settings.gamepad_input,
                sideEffect = { Settings.gamepad_input = it },
            )

            RoundedValueSlider(
                label = stringResource(strings.scrollback_buffer),
                description = stringResource(strings.scrollback_buffer_desc),
                min = TerminalEmulator.TERMINAL_TRANSCRIPT_ROWS_MIN,
                max = TerminalEmulator.TERMINAL_TRANSCRIPT_ROWS_MAX,
                default = Settings.terminal_scrollback_buffer,
                stepSize = 5_000,
            ) {
                Settings.terminal_scrollback_buffer = it
                toast(strings.restart_required)
            }

            SettingsItem(
                label = stringResource(strings.terminate_all_sessions),
                description = stringResource(strings.terminate_all_sessions_desc),
                default = Settings.terminate_sessions_on_exit,
                sideEffect = { Settings.terminate_sessions_on_exit = it },
            )

            var exposeHomeDirState by remember { mutableStateOf(Settings.expose_home_dir) }
            PreferenceSwitch(
                checked = exposeHomeDirState,
                onCheckedChange = {
                    if (it) {
                        dialogRes(
                            activity = activity,
                            title = strings.attention.getString(),
                            msg = strings.saf_expose_warning.getString(),
                            okRes = strings.continue_action,
                            onCancel = {},
                            onOk = {
                                Settings.expose_home_dir = true
                                DocumentProvider.setDocumentProviderEnabled(context, true)
                                exposeHomeDirState = true
                            },
                        )
                    } else {
                        Settings.expose_home_dir = false
                        exposeHomeDirState = false
                        DocumentProvider.setDocumentProviderEnabled(context, false)
                    }
                },
                label = stringResource(strings.expose_saf),
                description = stringResource(strings.expose_saf_desc),
            )
        }
    }
}
