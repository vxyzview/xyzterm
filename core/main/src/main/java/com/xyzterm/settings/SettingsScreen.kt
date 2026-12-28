package com.xyzterm.settings

import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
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
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.pluralStringResource
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.role
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.navigation.NavController
import com.xyzterm.activities.settings.SettingsRoutes
import com.xyzterm.components.compose.m3.XyzIconTile
import com.xyzterm.components.compose.m3.XyzSearchField
import com.xyzterm.components.compose.m3.XyzTonalButton
import com.xyzterm.components.compose.preferences.base.PreferenceGroup
import com.xyzterm.components.compose.preferences.base.PreferenceLayout
import com.xyzterm.components.compose.preferences.base.PreferenceTemplate
import com.xyzterm.components.compose.preferences.category.PreferenceCategory
import com.xyzterm.components.compose.utils.XyzShapes
import com.xyzterm.feature.FeatureRegistry
import com.xyzterm.icons.XyzIcons
import com.xyzterm.resources.getFilledString
import com.xyzterm.resources.getString
import com.xyzterm.resources.plurals
import com.xyzterm.resources.strings
import com.xyzterm.utils.getPackageInfoCompat

@Composable
fun SettingsScreen(navController: NavController) {
    var query by remember { mutableStateOf("") }
    val debugEnabled = FeatureRegistry.isEnabled("debug_mode")
    val terminalEnabled = FeatureRegistry.isEnabled("feature_terminal")
    val entries = remember(debugEnabled, terminalEnabled) { settingsEntries() }
    val context = LocalContext.current
    val versionName =
        remember(context) {
            runCatching { context.packageManager.getPackageInfoCompat(context.packageName, 0).versionName }.getOrNull()
        }

    PreferenceLayout(
        label = stringResource(id = strings.settings),
        backArrowVisible = true,
        bottomBar = {
            if (query.isBlank()) {
                Box(
                    modifier = Modifier.fillMaxWidth().navigationBarsPadding().padding(bottom = 16.dp),
                    contentAlignment = Alignment.Center,
                ) {
                    Text(
                        text = "${stringResource(strings.app_name)} ${versionName.orEmpty()}".trim(),
                        style = MaterialTheme.typography.labelMedium,
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                        textAlign = TextAlign.Center,
                    )
                }
            }
        },
    ) {
        XyzSearchField(
            value = query,
            onValueChange = { query = it },
            placeholder = stringResource(strings.search),
            onClear = { query = "" },
            modifier = Modifier.padding(horizontal = 12.dp),
        )
        Spacer(modifier = Modifier.height(16.dp))

        if (query.isBlank()) {
            Categories(navController)
        } else {
            val results = filterSettings(entries, query)
            if (results.isEmpty()) {
                Box(
                    modifier = Modifier.fillMaxWidth().padding(top = 24.dp),
                    contentAlignment = Alignment.Center,
                ) {
                    Surface(
                        modifier = Modifier.width(312.dp),
                        shape = XyzShapes.Dialog,
                        color = MaterialTheme.colorScheme.surface,
                    ) {
                        Column(
                            modifier = Modifier.fillMaxWidth().padding(horizontal = 24.dp, vertical = 32.dp),
                            horizontalAlignment = Alignment.CenterHorizontally,
                            verticalArrangement = Arrangement.spacedBy(16.dp),
                        ) {
                            XyzIconTile(
                                icon = XyzIcons.Search,
                                size = 96.dp,
                                iconSize = 44.dp,
                                containerColor = MaterialTheme.colorScheme.primaryContainer,
                                contentColor = MaterialTheme.colorScheme.onPrimaryContainer,
                            )
                            Text(
                                text = stringResource(strings.no_results),
                                style = MaterialTheme.typography.titleSmall.copy(fontSize = 16.sp),
                                fontWeight = FontWeight.SemiBold,
                                textAlign = TextAlign.Center,
                                color = MaterialTheme.colorScheme.onSurface,
                            )
                            XyzTonalButton(
                                text = stringResource(strings.clear_search),
                                onClick = { query = "" },
                            )
                        }
                    }
                }
            } else {
                PreferenceGroup(
                    heading = pluralStringResource(plurals.search_results_count, results.size, results.size),
                ) {
                    results.forEach { entry ->
                        PreferenceTemplate(
                            modifier =
                                Modifier.semantics { role = Role.Button }
                                    .clickable { navController.navigate(entry.route) { launchSingleTop = true } },
                            title = { Text(entry.label) },
                            description = { Text(entry.description) },
                            startWidget = {
                                XyzIconTile(
                                    icon = entry.icon ?: XyzIcons.Terminal,
                                    size = 40.dp,
                                    iconSize = 20.dp,
                                )
                            },
                            endWidget = { Chevron() },
                        )
                    }
                }
            }
        }
    }
}

@Composable
private fun Categories(navController: NavController) {
    PreferenceGroup {
        PreferenceCategory(
            label = stringResource(id = strings.app),
            description = stringResource(id = strings.app_desc),
            icon = XyzIcons.Phone,
            endWidget = { Chevron() },
            onNavigate = { navController.navigate(SettingsRoutes.AppSettings.route) { launchSingleTop = true } },
        )

        PreferenceCategory(
            label = stringResource(strings.themes),
            description = stringResource(strings.theme_settings),
            icon = XyzIcons.Palette,
            tileContainerColor = MaterialTheme.colorScheme.tertiaryContainer,
            tileContentColor = MaterialTheme.colorScheme.onTertiaryContainer,
            endWidget = { Chevron() },
            onNavigate = { navController.navigate(SettingsRoutes.Themes.route) { launchSingleTop = true } },
        )

        PreferenceCategory(
            label = stringResource(strings.keybindings),
            description = stringResource(strings.keybindings_desc),
            icon = XyzIcons.Keyboard,
            endWidget = { Chevron() },
            onNavigate = { navController.navigate(SettingsRoutes.Keybindings.route) { launchSingleTop = true } },
        )

        SettingsRegistry.categories.forEach { category ->
            val isTerminal = category.route == SettingsRoutes.TerminalSettings.route
            PreferenceCategory(
                label = stringResource(id = category.labelRes),
                description = stringResource(id = category.descriptionRes),
                icon = XyzIcons.Terminal,
                tileContainerColor =
                    if (isTerminal) {
                        MaterialTheme.colorScheme.primaryContainer
                    } else {
                        MaterialTheme.colorScheme.secondaryContainer
                    },
                tileContentColor =
                    if (isTerminal) {
                        MaterialTheme.colorScheme.onPrimaryContainer
                    } else {
                        MaterialTheme.colorScheme.onSecondaryContainer
                    },
                endWidget = { Chevron() },
                onNavigate = { navController.navigate(category.route) { launchSingleTop = true } },
            )
        }

        if (FeatureRegistry.isEnabled("debug_mode")) {
            PreferenceCategory(
                label = stringResource(strings.debug_options),
                description = strings.debug_options_desc.getFilledString(strings.app_name.getString()),
                icon = XyzIcons.Wrench,
                endWidget = { Chevron() },
                onNavigate = {
                    navController.navigate(SettingsRoutes.DeveloperOptions.route) { launchSingleTop = true }
                },
            )
        }
    }

    Spacer(modifier = Modifier.height(16.dp))

    PreferenceGroup {
        PreferenceCategory(
            label = stringResource(id = strings.about),
            description = stringResource(id = strings.about_desc),
            icon = XyzIcons.Info,
            endWidget = { Chevron() },
            onNavigate = { navController.navigate(SettingsRoutes.About.route) { launchSingleTop = true } },
        )

        PreferenceCategory(
            label = stringResource(id = strings.support),
            description = stringResource(id = strings.support_desc),
            icon = XyzIcons.Heart,
            tileContainerColor = MaterialTheme.colorScheme.errorContainer,
            tileContentColor = MaterialTheme.colorScheme.onErrorContainer,
            endWidget = { Chevron() },
            onNavigate = { navController.navigate(SettingsRoutes.Support.route) { launchSingleTop = true } },
        )
    }
}

@Composable
fun Chevron(
    modifier: Modifier = Modifier,
    tint: androidx.compose.ui.graphics.Color = MaterialTheme.colorScheme.onSurfaceVariant,
) {
    androidx.compose.material3.Icon(
        imageVector = XyzIcons.ChevronRight,
        contentDescription = null,
        tint = tint,
        modifier = modifier.size(22.dp),
    )
}
