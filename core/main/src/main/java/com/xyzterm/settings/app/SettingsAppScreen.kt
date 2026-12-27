package com.xyzterm.settings.app

import android.content.Intent
import android.content.pm.PackageManager
import android.os.Build
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.res.stringResource
import androidx.core.net.toUri
import androidx.navigation.NavController
import com.xyzterm.activities.settings.SettingsActivity
import com.xyzterm.activities.settings.SettingsRoutes
import com.xyzterm.components.BasicToggle
import com.xyzterm.components.NextScreenCard
import com.xyzterm.components.SettingsItem
import com.xyzterm.components.compose.preferences.base.PreferenceGroup
import com.xyzterm.components.compose.preferences.base.PreferenceLayout
import com.xyzterm.feature.FeatureRegistry
import com.xyzterm.icons.XyzIcons
import com.xyzterm.resources.getString
import com.xyzterm.resources.strings
import com.xyzterm.settings.Settings
import com.xyzterm.utils.application
import com.xyzterm.utils.dialogRes
import com.xyzterm.utils.getPackageInfoCompat

@Composable
fun SettingsAppScreen(activity: SettingsActivity, navController: NavController) {
    PreferenceLayout(label = stringResource(id = strings.app), backArrowVisible = true) {
        PreferenceGroup {
            NextScreenCard(
                label = stringResource(strings.lang),
                description = stringResource(strings.lang_desc),
                icon = XyzIcons.Globe,
                onClick = { navController.navigate(SettingsRoutes.LanguageScreen.route) },
            )

            SettingsItem(
                label = stringResource(strings.check_for_updates),
                description = stringResource(strings.check_for_updates_desc),
                default = Settings.check_for_update,
                icon = XyzIcons.Sync,
                sideEffect = { Settings.check_for_update = it },
            )

            SettingsItem(
                label = stringResource(strings.fullscreen),
                description = stringResource(strings.fullscreen_desc),
                default = Settings.fullscreen,
                icon = XyzIcons.Fullscreen,
                sideEffect = { Settings.fullscreen = it },
            )

            SettingsItem(
                label = stringResource(strings.smart_toolbar),
                description = stringResource(strings.smart_toolbar_desc),
                default = Settings.smart_toolbar,
                icon = XyzIcons.Keyboard,
                sideEffect = { Settings.smart_toolbar = it },
            )

            SettingsItem(
                label = stringResource(strings.confirm_exit_dialog),
                description = stringResource(strings.confirm_exit_dialog_desc),
                default = Settings.confirm_exit,
                icon = XyzIcons.Logout,
                sideEffect = { Settings.confirm_exit = it },
            )

            if (Build.VERSION.SDK_INT > Build.VERSION_CODES.Q) {
                var hasManageExternalStorageDeclared by remember { mutableStateOf(false) }

                LaunchedEffect(Unit) {
                    val app = application ?: return@LaunchedEffect
                    val pm = app.packageManager

                    val pkgInfo =
                        pm.getPackageInfoCompat(
                            app.packageName,
                            PackageManager.GET_PERMISSIONS,
                        )

                    hasManageExternalStorageDeclared =
                        pkgInfo.requestedPermissions?.any { it == android.Manifest.permission.MANAGE_EXTERNAL_STORAGE }
                            ?: false
                }

                NextScreenCard(
                    label = stringResource(strings.manage_storage),
                    description = stringResource(strings.manage_storage_desc),
                    icon = XyzIcons.Folder,
                    isEnabled = hasManageExternalStorageDeclared,
                    onClick = {
                        dialogRes(
                            activity = activity,
                            title = strings.manage_storage.getString(),
                            msg = strings.manage_storage_reason.getString(),
                            icon = XyzIcons.Folder,
                            cancelRes = strings.ignore,
                            okRes = strings.ok,
                            onCancel = {},
                            onOk = {
                                val intent =
                                    Intent(android.provider.Settings.ACTION_MANAGE_APP_ALL_FILES_ACCESS_PERMISSION)
                                intent.data = "package:${activity.packageName}".toUri()
                                activity.startActivity(intent)
                            },
                        )
                    },
                )
            }
        }

        PreferenceGroup(heading = stringResource(strings.feature_toggles)) {
            FeatureRegistry.toggles.forEach { toggle ->
                BasicToggle(
                    label = stringResource(toggle.nameRes),
                    checked = toggle.state.value,
                    icon = if (toggle.key == "debug_mode") XyzIcons.Wrench else XyzIcons.Terminal,
                    onSwitch = { checked ->
                        if (toggle.onSwitch != null) {
                            toggle.onSwitch.invoke(activity, checked) { ok -> toggle.setEnable(ok) }
                        } else {
                            toggle.setEnable(checked)
                        }
                    },
                )
            }
        }

        PreferenceGroup(heading = stringResource(strings.backup)) {
            NextScreenCard(
                label = stringResource(strings.backup),
                description = stringResource(strings.settings_backup_desc),
                icon = XyzIcons.Archive,
                navController = navController,
                route = SettingsRoutes.AppBackup,
            )
        }
    }
}
