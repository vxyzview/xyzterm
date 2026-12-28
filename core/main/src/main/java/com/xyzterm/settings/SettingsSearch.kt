package com.xyzterm.settings

import androidx.compose.ui.graphics.vector.ImageVector
import com.xyzterm.activities.settings.SettingsRoutes
import com.xyzterm.feature.FeatureRegistry
import com.xyzterm.icons.XyzIcons
import com.xyzterm.resources.getFilledString
import com.xyzterm.resources.getString
import com.xyzterm.resources.strings

data class SettingsEntry(
    val label: String,
    val description: String,
    val route: String,
    val icon: ImageVector? = null,
)

/** Pure filter: settings search never touches the filesystem or preference store. */
fun filterSettings(entries: List<SettingsEntry>, query: String): List<SettingsEntry> {
    val q = query.trim()
    if (q.isEmpty()) return entries
    return entries.filter {
        it.label.contains(q, ignoreCase = true) ||
            it.description.contains(q, ignoreCase = true) ||
            it.route.contains(q, ignoreCase = true)
    }
}

/** All destinations, including feature-registered ones, as searchable entries. */
fun settingsEntries(): List<SettingsEntry> = buildList {
    add(
        SettingsEntry(
            strings.app.getString(),
            strings.app_desc.getString(),
            SettingsRoutes.AppSettings.route,
            XyzIcons.Phone,
        ),
    )
    add(
        SettingsEntry(
            strings.themes.getString(),
            strings.theme_settings.getString(),
            SettingsRoutes.Themes.route,
            XyzIcons.Palette,
        ),
    )
    add(
        SettingsEntry(
            strings.keybindings.getString(),
            strings.keybindings_desc.getString(),
            SettingsRoutes.Keybindings.route,
            XyzIcons.Keyboard,
        ),
    )
    add(
        SettingsEntry(
            strings.backup.getString(),
            strings.settings_backup_desc.getString(),
            SettingsRoutes.AppBackup.route,
            XyzIcons.Archive,
        ),
    )
    if (FeatureRegistry.isEnabled("feature_terminal")) {
        SettingsRegistry.categories.forEach {
            add(
                SettingsEntry(
                    it.labelRes.getString(),
                    it.descriptionRes.getString(),
                    it.route,
                    XyzIcons.Terminal,
                ),
            )
        }
        add(SettingsEntry(strings.advanced.getString(), "", SettingsRoutes.TerminalAdvanced.route, XyzIcons.Activity))
        add(SettingsEntry(strings.appearance.getString(), "", SettingsRoutes.TerminalAppearance.route, XyzIcons.Font))
        add(SettingsEntry(strings.input.getString(), "", SettingsRoutes.TerminalInput.route, XyzIcons.Keyboard))
        add(SettingsEntry(strings.user_data.getString(), "", SettingsRoutes.TerminalData.route, XyzIcons.Cube))
        add(
            SettingsEntry(
                strings.change_extra_keys.getString(),
                strings.change_extra_keys_desc.getString(),
                SettingsRoutes.TerminalExtraKeys.route,
                XyzIcons.Edit,
            ),
        )
        add(
            SettingsEntry(
                strings.manage_snippets.getString(),
                strings.manage_snippets_desc.getString(),
                SettingsRoutes.TerminalSnippets.route,
                XyzIcons.Bolt,
            ),
        )
        add(
            SettingsEntry(
                strings.terminal_health.getString(),
                strings.terminal_health_desc.getString(),
                SettingsRoutes.TerminalCheck.route,
                XyzIcons.Activity,
            ),
        )
        add(
            SettingsEntry(
                strings.manage_terminal_font.getString(),
                strings.manage_terminal_font_desc.getString(),
                SettingsRoutes.TerminalFontScreen.route,
                XyzIcons.Font,
            ),
        )
        add(
            SettingsEntry(
                strings.manage_backups.getString(),
                strings.manage_backups_desc.getString(),
                SettingsRoutes.TerminalBackups.route,
                XyzIcons.Archive,
            ),
        )
        add(
            SettingsEntry(
                strings.custom_binds.getString(),
                strings.custom_binds_desc.getString(),
                SettingsRoutes.TerminalBinds.route,
                XyzIcons.Folder,
            ),
        )
        add(
            SettingsEntry(
                strings.ssh_profiles.getString(),
                strings.ssh_profiles_desc.getString(),
                SettingsRoutes.TerminalSshProfiles.route,
                XyzIcons.Server,
            ),
        )
        add(
            SettingsEntry(
                strings.package_manager.getString(),
                strings.package_manager_desc.getString(),
                SettingsRoutes.TerminalPackages.route,
                XyzIcons.Cube,
            ),
        )
    }
    add(
        SettingsEntry(
            strings.about.getString(),
            strings.about_desc.getString(),
            SettingsRoutes.About.route,
            XyzIcons.Info,
        ),
    )
    add(
        SettingsEntry(
            strings.support.getString(),
            strings.support_desc.getString(),
            SettingsRoutes.Support.route,
            XyzIcons.Heart,
        ),
    )
    add(SettingsEntry(strings.lang.getString(), "", SettingsRoutes.LanguageScreen.route, XyzIcons.Globe))
    if (FeatureRegistry.isEnabled("debug_mode")) {
        add(
            SettingsEntry(
                strings.debug_options.getString(),
                strings.debug_options_desc.getFilledString(strings.app_name.getString()),
                SettingsRoutes.DeveloperOptions.route,
                XyzIcons.Wrench,
            ),
        )
    }
}
