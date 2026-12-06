package com.xyzterm.activities.settings

sealed class SettingsRoutes(val route: String) {
    data object Settings : SettingsRoutes("settings")

    data object AppSettings : SettingsRoutes("app_settings")

    data object AppBackup : SettingsRoutes("app_backup")

    data object Keybindings : SettingsRoutes("keybindings")

    data object TerminalSettings : SettingsRoutes("terminal_settings")

    data object TerminalAppearance : SettingsRoutes("terminal_appearance")

    data object TerminalInput : SettingsRoutes("terminal_input")

    data object TerminalData : SettingsRoutes("terminal_data")

    data object TerminalAdvanced : SettingsRoutes("terminal_advanced")

    data object TerminalExtraKeys : SettingsRoutes("terminal_extra_keys")

    data object TerminalSnippets : SettingsRoutes("terminal_snippets")

    data object TerminalCheck : SettingsRoutes("terminal_check")

    data object TerminalBackups : SettingsRoutes("terminal_backups")

    data object TerminalBinds : SettingsRoutes("terminal_binds")

    data object TerminalSshProfiles : SettingsRoutes("terminal_ssh_profiles")

    data object TerminalPackages : SettingsRoutes("terminal_packages")

    data object About : SettingsRoutes("about")

    data object TerminalFontScreen : SettingsRoutes("terminal_font_screen")

    data object DeveloperOptions : SettingsRoutes("developer_options")

    data object AppLogs : SettingsRoutes("app_logs")

    data object Support : SettingsRoutes("support")

    data object LanguageScreen : SettingsRoutes("language")

    data object Themes : SettingsRoutes("theme")
}
