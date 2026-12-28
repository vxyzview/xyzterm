package com.xyzterm.settings.terminal

import android.view.WindowManager
import androidx.activity.compose.LocalActivity
import androidx.appcompat.app.AppCompatActivity
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.shape.RoundedCornerShape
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
import androidx.compose.ui.draw.clip
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.SpanStyle
import androidx.compose.ui.text.buildAnnotatedString
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.withStyle
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.navigation.NavController
import com.termux.terminal.TerminalEmulator
import com.xyzterm.DefaultScope
import com.xyzterm.DocumentProvider
import com.xyzterm.activities.settings.SettingsRoutes
import com.xyzterm.activities.terminal.Terminal
import com.xyzterm.components.NextScreenCard
import com.xyzterm.components.RoundedValueSlider
import com.xyzterm.components.SettingsItem
import com.xyzterm.components.SteppedValueSlider
import com.xyzterm.components.compose.m3.XyzSegmentedButtons
import com.xyzterm.components.compose.m3.rowTitle
import com.xyzterm.components.compose.preferences.base.PreferenceGroup
import com.xyzterm.components.compose.preferences.base.PreferenceLayout
import com.xyzterm.components.compose.preferences.base.PreferenceTemplate
import com.xyzterm.components.compose.preferences.switch.PreferenceSwitch
import com.xyzterm.components.compose.utils.XyzShapes
import com.xyzterm.file.child
import com.xyzterm.file.deleteSafely
import com.xyzterm.file.localBinDir
import com.xyzterm.file.localDir
import com.xyzterm.file.localLibDir
import com.xyzterm.file.sandboxDir
import com.xyzterm.icons.XyzIcons
import com.xyzterm.resources.getString
import com.xyzterm.resources.strings
import com.xyzterm.settings.Settings
import com.xyzterm.terminal.SessionService
import com.xyzterm.terminal.resetTerminalFiles
import com.xyzterm.terminal.tawcrootStoreDir
import com.xyzterm.terminal.terminalView
import com.xyzterm.theme.currentTerminalColors
import com.xyzterm.theme.onWarningSurface
import com.xyzterm.theme.terminalColor
import com.xyzterm.theme.warningSurface
import com.xyzterm.utils.LoadingPopup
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
    PreferenceLayout(
        label = stringResource(id = strings.terminal),
        subtitle = stringResource(strings.terminal_desc),
        backArrowVisible = true,
    ) {
        PreferenceGroup {
            NextScreenCard(
                label = stringResource(strings.appearance),
                description = stringResource(strings.appearance_settings_desc),
                icon = XyzIcons.Font,
                tileContainerColor = MaterialTheme.colorScheme.primaryContainer,
                tileContentColor = MaterialTheme.colorScheme.onPrimaryContainer,
                navController = navController,
                route = SettingsRoutes.TerminalAppearance,
            )
            NextScreenCard(
                label = stringResource(strings.input),
                description = stringResource(strings.input_settings_desc),
                icon = XyzIcons.Keyboard,
                navController = navController,
                route = SettingsRoutes.TerminalInput,
            )
            NextScreenCard(
                label = stringResource(strings.user_data),
                description = stringResource(strings.user_data_settings_desc),
                icon = XyzIcons.Storage,
                tileContainerColor = MaterialTheme.colorScheme.tertiaryContainer,
                tileContentColor = MaterialTheme.colorScheme.onTertiaryContainer,
                navController = navController,
                route = SettingsRoutes.TerminalData,
            )
            NextScreenCard(
                label = stringResource(strings.advanced),
                description = stringResource(strings.advanced_settings_desc),
                icon = XyzIcons.Wrench,
                tileContainerColor = MaterialTheme.colorScheme.warningSurface,
                tileContentColor = MaterialTheme.colorScheme.onWarningSurface,
                navController = navController,
                route = SettingsRoutes.TerminalAdvanced,
            )
        }
    }
}

@OptIn(DelicateCoroutinesApi::class)
@Composable
fun TerminalAdvancedSettings(navController: NavController) {
    PreferenceLayout(label = stringResource(strings.advanced), backArrowVisible = true) {
        PreferenceGroup(heading = stringResource(strings.shell)) {
            Column(
                modifier =
                    Modifier.fillMaxWidth()
                        .clip(XyzShapes.ListItem)
                        .background(MaterialTheme.colorScheme.surfaceContainer)
                        .padding(16.dp),
            ) {
                Text(
                    text = stringResource(strings.default_shell),
                    style = MaterialTheme.typography.rowTitle,
                )
                Text(
                    text = stringResource(strings.default_shell_desc),
                    style = MaterialTheme.typography.bodyMedium,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                )
                Spacer(modifier = Modifier.height(12.dp))
                XyzSegmentedButtons(
                    options = listOf("bash", "sh", "zsh", "fish"),
                    selected = Settings.default_shell,
                    onSelect = {
                        Settings.default_shell = it
                        toast(strings.restart_required)
                    },
                    height = 48.dp,
                    label = { it },
                )
            }

            SettingsItem(
                label = stringResource(strings.failsafe_mode),
                description = stringResource(strings.failsafe_mode_desc),
                default = !Settings.sandbox,
                icon = XyzIcons.Shield,
                sideEffect = { Settings.sandbox = !it },
            )
        }

        PreferenceGroup(heading = stringResource(strings.feedback)) {
            SettingsItem(
                label = stringResource(strings.bell_vibration),
                description = stringResource(strings.bell_vibration_desc),
                default = Settings.bell_vibration,
                icon = XyzIcons.Bell,
                sideEffect = { Settings.bell_vibration = it },
            )

            SettingsItem(
                label = stringResource(strings.command_finished_notifications),
                description = stringResource(strings.command_finished_notifications_desc),
                default = Settings.command_finished_notifications,
                icon = XyzIcons.Bell,
                sideEffect = { Settings.command_finished_notifications = it },
            )
        }

        PreferenceGroup(heading = stringResource(strings.startup_and_diagnostics)) {
            SettingsItem(
                label = stringResource(strings.restore_all_sessions),
                description = stringResource(strings.restore_all_sessions_desc),
                default = Settings.restore_all_sessions,
                icon = XyzIcons.Restore,
                sideEffect = { Settings.restore_all_sessions = it },
            )

            NextScreenCard(
                label = stringResource(strings.terminal_health),
                description = stringResource(strings.terminal_health_desc),
                icon = XyzIcons.Activity,
                tileContainerColor = MaterialTheme.colorScheme.tertiaryContainer,
                tileContentColor = MaterialTheme.colorScheme.onTertiaryContainer,
                navController = navController,
                route = SettingsRoutes.TerminalCheck,
            )
        }
    }
}

@OptIn(DelicateCoroutinesApi::class)
@Composable
fun TerminalAppearanceSettings(navController: NavController) {
    PreferenceLayout(label = stringResource(strings.appearance), backArrowVisible = true) {
        val context = LocalContext.current

        // Live-looking terminal preview: static sample lines styled with the current terminal palette
        // (light palettes use dark ink on a light canvas, dark palettes use light ink on a dark canvas).
        val palette = currentTerminalColors()
        val previewBackground = MaterialTheme.colorScheme.surface
        val promptUser = palette.terminalColor("color2", MaterialTheme.colorScheme.primary)
        val promptPath = palette.terminalColor("color4", MaterialTheme.colorScheme.secondary)
        val foreground = palette.terminalColor("foreground", MaterialTheme.colorScheme.onSurface)
        val cursorColor = palette.terminalColor("cursor", MaterialTheme.colorScheme.primary)
        val promptLine: @Composable (String) -> Unit = { suffix ->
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
                        append(suffix)
                    },
                fontFamily = FontFamily.Monospace,
                fontSize = 13.sp,
                lineHeight = 21.sp,
                color = foreground,
            )
        }
        Column(
            modifier =
                Modifier.fillMaxWidth()
                    .padding(start = 12.dp, end = 12.dp, bottom = 12.dp)
                    .clip(RoundedCornerShape(32.dp))
                    .background(previewBackground)
                    .border(1.dp, MaterialTheme.colorScheme.outlineVariant, RoundedCornerShape(32.dp))
                    .padding(16.dp),
            verticalArrangement = androidx.compose.foundation.layout.Arrangement.spacedBy(0.dp),
        ) {
            promptLine(" ls")
            Text(
                text = "projects  scripts",
                fontFamily = FontFamily.Monospace,
                fontSize = 13.sp,
                lineHeight = 21.sp,
                fontWeight = FontWeight.SemiBold,
                color = promptPath,
            )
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
                        append("> ")
                        withStyle(SpanStyle(color = cursorColor)) { append("█") }
                    },
                fontFamily = FontFamily.Monospace,
                fontSize = 13.sp,
                lineHeight = 21.sp,
                color = foreground,
            )
        }

        PreferenceGroup {
            SteppedValueSlider(
                label = stringResource(strings.text_size),
                min = 10,
                max = 20,
                default = Settings.terminal_font_size,
                shape = XyzShapes.ListItem,
                onValueChanged = {
                    Settings.terminal_font_size = it
                    terminalView.get()?.setTextSize(dpToPx(it.toFloat(), context))
                },
            )

            NextScreenCard(
                label = stringResource(strings.manage_terminal_font),
                description = stringResource(strings.manage_terminal_font_desc),
                icon = XyzIcons.Font,
                navController = navController,
                route = SettingsRoutes.TerminalFontScreen,
            )

            Column(
                modifier =
                    Modifier.fillMaxWidth()
                        .clip(XyzShapes.ListItem)
                        .background(MaterialTheme.colorScheme.surfaceContainer)
                        .padding(16.dp),
            ) {
                Text(text = stringResource(strings.cursor_style), style = MaterialTheme.typography.rowTitle)
                Text(
                    text = stringResource(strings.cursor_style_desc),
                    style = MaterialTheme.typography.bodyMedium,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                )
                Spacer(modifier = Modifier.height(12.dp))
                XyzSegmentedButtons(
                    options = TerminalCursorStyle.entries,
                    selected = TerminalCursorStyle.fromString(Settings.terminal_cursor_style),
                    onSelect = { Settings.terminal_cursor_style = it.value },
                    height = 48.dp,
                    label = { stringResource(it.stringRes) },
                )
            }

            SettingsItem(
                label = stringResource(strings.keep_screen_on),
                description = stringResource(strings.keep_screen_on_desc),
                default = Settings.terminal_keep_screen_on,
                icon = XyzIcons.Phone,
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
    var showUninstallConfirm by remember { mutableStateOf(false) }
    PreferenceLayout(label = stringResource(strings.user_data), backArrowVisible = true) {
        val activity = LocalActivity.current as? AppCompatActivity
        PreferenceGroup {
            NextScreenCard(
                label = stringResource(strings.manage_backups),
                description = stringResource(strings.manage_backups_desc),
                icon = XyzIcons.Archive,
                tileContainerColor = MaterialTheme.colorScheme.primaryContainer,
                tileContentColor = MaterialTheme.colorScheme.onPrimaryContainer,
                navController = navController,
                route = SettingsRoutes.TerminalBackups,
            )

            NextScreenCard(
                label = stringResource(strings.custom_binds),
                description = stringResource(strings.custom_binds_desc),
                icon = XyzIcons.Folder,
                navController = navController,
                route = SettingsRoutes.TerminalBinds,
            )

            NextScreenCard(
                label = stringResource(strings.ssh_profiles),
                description = stringResource(strings.ssh_profiles_desc),
                icon = XyzIcons.Server,
                navController = navController,
                route = SettingsRoutes.TerminalSshProfiles,
            )

            NextScreenCard(
                label = stringResource(strings.package_manager),
                description = stringResource(strings.package_manager_desc),
                icon = XyzIcons.Cube,
                navController = navController,
                route = SettingsRoutes.TerminalPackages,
            )
        }

        PreferenceGroup(heading = stringResource(strings.danger_zone)) {
            PreferenceTemplate(
                modifier = Modifier.clickable { showUninstallConfirm = true },
                title = {
                    Text(
                        text = stringResource(strings.uninstall_terminal),
                        color = MaterialTheme.colorScheme.error,
                    )
                },
                description = { Text(text = stringResource(strings.uninstall_terminal_desc)) },
                startWidget = {
                    Surface(
                        modifier = Modifier.size(40.dp),
                        shape = XyzShapes.cookieShape(),
                        color = MaterialTheme.colorScheme.errorContainer,
                        contentColor = MaterialTheme.colorScheme.onErrorContainer,
                    ) {
                        Box(contentAlignment = Alignment.Center) {
                            androidx.compose.material3.Icon(
                                imageVector = XyzIcons.Trash,
                                contentDescription = null,
                                modifier = Modifier.size(20.dp),
                            )
                        }
                    }
                },
            )
        }
    }

    if (showUninstallConfirm) {
        val activity = LocalActivity.current as? AppCompatActivity
        com.xyzterm.components.compose.m3.XyzConfirmDialog(
            onDismissRequest = { showUninstallConfirm = false },
            title = strings.uninstall_terminal.getString(),
            text = strings.uninstall_terminal_warning.getString(),
            confirmText = strings.uninstall.getString(),
            dismissText = strings.cancel.getString(),
            destructive = true,
            icon = XyzIcons.Trash,
            onConfirm = {
                showUninstallConfirm = false
                // Deleting the rootfs under live shells strands them on deleted files.
                if (SessionService.instance?.hasActiveWork() == true) {
                    toast(strings.uninstall_sessions_active)
                    return@XyzConfirmDialog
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
}

@Composable
fun TerminalInputSettings(navController: NavController) {
    val context = LocalContext.current
    var showSafConfirm by remember { mutableStateOf(false) }
    var exposeHomeDirState by remember { mutableStateOf(Settings.expose_home_dir) }
    PreferenceLayout(label = stringResource(strings.input), backArrowVisible = true) {
        val activity = LocalActivity.current as? AppCompatActivity
        PreferenceGroup(heading = stringResource(strings.keyboard)) {
            SettingsItem(
                label = stringResource(strings.show_extra_keys),
                description = stringResource(strings.show_extra_keys_desc),
                default = Settings.terminal_show_extra_keys,
                icon = XyzIcons.Keyboard,
                sideEffect = { Settings.terminal_show_extra_keys = it },
            )

            NextScreenCard(
                label = stringResource(strings.change_extra_keys),
                description = stringResource(strings.change_extra_keys_desc),
                icon = XyzIcons.Edit,
                navController = navController,
                route = SettingsRoutes.TerminalExtraKeys,
            )

            NextScreenCard(
                label = stringResource(strings.manage_snippets),
                description = stringResource(strings.manage_snippets_desc),
                icon = XyzIcons.Bolt,
                navController = navController,
                route = SettingsRoutes.TerminalSnippets,
            )

            SettingsItem(
                label = stringResource(strings.clipboard_keybindings),
                description = stringResource(strings.clipboard_keybindings_desc),
                default = Settings.terminal_clipboard_keybindings,
                icon = XyzIcons.Clipboard,
                sideEffect = { Settings.terminal_clipboard_keybindings = it },
            )

            SettingsItem(
                label = stringResource(strings.gamepad_input),
                description = stringResource(strings.gamepad_input_desc),
                default = Settings.gamepad_input,
                icon = XyzIcons.Gamepad,
                sideEffect = { Settings.gamepad_input = it },
            )
        }

        PreferenceGroup(heading = stringResource(strings.history)) {
            RoundedValueSlider(
                label = stringResource(strings.scrollback_buffer),
                description =
                    stringResource(strings.scrollback_buffer_desc) + " " + stringResource(strings.restart_required),
                min = TerminalEmulator.TERMINAL_TRANSCRIPT_ROWS_MIN,
                max = TerminalEmulator.TERMINAL_TRANSCRIPT_ROWS_MAX,
                default = Settings.terminal_scrollback_buffer,
                stepSize = 5_000,
                shape = XyzShapes.ListItem,
            ) {
                Settings.terminal_scrollback_buffer = it
                toast(strings.restart_required)
            }
        }

        PreferenceGroup(heading = stringResource(strings.sessions_and_files)) {
            SettingsItem(
                label = stringResource(strings.terminate_all_sessions),
                description = stringResource(strings.terminate_all_sessions_desc),
                default = Settings.terminate_sessions_on_exit,
                icon = XyzIcons.Power,
                tileContainerColor = MaterialTheme.colorScheme.errorContainer,
                tileContentColor = MaterialTheme.colorScheme.onErrorContainer,
                sideEffect = { Settings.terminate_sessions_on_exit = it },
            )

            PreferenceSwitch(
                checked = exposeHomeDirState,
                onCheckedChange = {
                    if (it) {
                        showSafConfirm = true
                    } else {
                        Settings.expose_home_dir = false
                        exposeHomeDirState = false
                        DocumentProvider.setDocumentProviderEnabled(context, false)
                    }
                },
                label = stringResource(strings.expose_saf),
                description = stringResource(strings.expose_saf_desc),
                icon = XyzIcons.Folder,
                tileContainerColor = MaterialTheme.colorScheme.warningSurface,
                tileContentColor = MaterialTheme.colorScheme.onWarningSurface,
            )
        }
    }

    if (showSafConfirm) {
        com.xyzterm.components.compose.m3.XyzConfirmDialog(
            onDismissRequest = { showSafConfirm = false },
            title = strings.attention.getString(),
            text = strings.saf_expose_warning.getString(),
            confirmText = strings.continue_action.getString(),
            dismissText = strings.cancel.getString(),
            icon = XyzIcons.Warning,
            iconContainerColor = MaterialTheme.colorScheme.warningSurface,
            iconContentColor = MaterialTheme.colorScheme.onWarningSurface,
            onConfirm = {
                showSafConfirm = false
                Settings.expose_home_dir = true
                DocumentProvider.setDocumentProviderEnabled(context, true)
                exposeHomeDirState = true
            },
        )
    }
}
