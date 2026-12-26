package com.xyzterm.settings.app

import android.content.Intent
import android.content.pm.PackageManager
import android.os.Build
import androidx.compose.foundation.layout.padding
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.rounded.KeyboardArrowRight
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.unit.dp
import androidx.core.net.toUri
import androidx.navigation.NavController
import com.xyzterm.activities.settings.SettingsActivity
import com.xyzterm.activities.settings.SettingsRoutes
import com.xyzterm.components.BasicToggle
import com.xyzterm.components.NextScreenCard
import com.xyzterm.components.SettingsItem
import com.xyzterm.components.XyzIconTile
import com.xyzterm.components.compose.preferences.base.PreferenceGroup
import com.xyzterm.components.compose.preferences.base.PreferenceLayout
import com.xyzterm.feature.FeatureRegistry
import com.xyzterm.resources.strings
import com.xyzterm.settings.Settings
import com.xyzterm.utils.application
import com.xyzterm.utils.getPackageInfoCompat

@Composable
fun SettingsAppScreen(activity: SettingsActivity, navController: NavController) {
    PreferenceLayout(label = stringResource(id = strings.app), backArrowVisible = true) {
        PreferenceGroup {
            SettingsItem(
                label = stringResource(strings.lang),
                description = stringResource(strings.lang_desc),
                showSwitch = false,
                default = false,
                endWidget = {
                    Icon(
                        modifier = Modifier.padding(start = 8.dp),
                        imageVector = Icons.AutoMirrored.Rounded.KeyboardArrowRight,
                        contentDescription = null,
                        tint = MaterialTheme.colorScheme.onSurfaceVariant,
                    )
                },
                sideEffect = { navController.navigate(SettingsRoutes.LanguageScreen.route) },
            )

            SettingsItem(
                label = stringResource(strings.check_for_updates),
                description = stringResource(strings.check_for_updates_desc),
                default = Settings.check_for_update,
                sideEffect = { Settings.check_for_update = it },
            )

            SettingsItem(
                label = stringResource(strings.fullscreen),
                description = stringResource(strings.fullscreen_desc),
                default = Settings.fullscreen,
                sideEffect = { Settings.fullscreen = it },
            )

            SettingsItem(
                label = stringResource(strings.smart_toolbar),
                description = stringResource(strings.smart_toolbar_desc),
                default = Settings.smart_toolbar,
                sideEffect = { Settings.smart_toolbar = it },
            )

            SettingsItem(
                label = stringResource(strings.confirm_exit_dialog),
                description = stringResource(strings.confirm_exit_dialog_desc),
                default = Settings.confirm_exit,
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

                SettingsItem(
                    label = stringResource(strings.manage_storage),
                    description = stringResource(strings.manage_storage_desc),
                    showSwitch = false,
                    isEnabled = hasManageExternalStorageDeclared,
                    default = false,
                    endWidget = {
                        Icon(
                            modifier = Modifier.padding(start = 8.dp),
                            imageVector = Icons.AutoMirrored.Rounded.KeyboardArrowRight,
                            contentDescription = null,
                            tint = MaterialTheme.colorScheme.onSurfaceVariant,
                        )
                    },
                    sideEffect = {
                        val intent = Intent(android.provider.Settings.ACTION_MANAGE_APP_ALL_FILES_ACCESS_PERMISSION)
                        intent.data = "package:${activity.packageName}".toUri()
                        activity.startActivity(intent)
                    },
                )
            }
        }

        PreferenceGroup(heading = stringResource(strings.feature_toggles)) {
            FeatureRegistry.toggles.forEach { toggle ->
                BasicToggle(
                    label = stringResource(toggle.nameRes),
                    checked = toggle.state.value,
                    onSwitch = { checked ->
                        if (toggle.onSwitch != null) {
                            toggle.onSwitch.invoke(activity, checked) { ok -> toggle.setEnable(ok) }
                        } else {
                            toggle.setEnable(checked)
                        }
                    },
                    startWidget = {
                        XyzIconTile(
                            iconRes = toggle.iconRes,
                            contentDescription = stringResource(toggle.nameRes),
                            size = 40.dp,
                            iconSize = 20.dp,
                        )
                    },
                )
            }
        }

        PreferenceGroup(heading = stringResource(strings.backup)) {
            NextScreenCard(
                label = stringResource(strings.backup),
                description = stringResource(strings.settings_backup_desc),
                navController = navController,
                route = SettingsRoutes.AppBackup,
            )
        }
    }
}
