package com.xyzterm.ui

import android.app.Application
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.luminance
import androidx.compose.ui.test.junit4.v2.createComposeRule
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.onRoot
import androidx.compose.ui.test.performTouchInput
import androidx.compose.ui.unit.dp
import androidx.navigation.compose.rememberNavController
import androidx.test.core.app.ApplicationProvider
import androidx.test.ext.junit.runners.AndroidJUnit4
import com.github.takahirom.roborazzi.captureRoboImage
import com.xyzterm.activities.settings.DisclaimerScreen
import com.xyzterm.components.compose.m3.XyzAppIcon
import com.xyzterm.components.compose.m3.XyzButton
import com.xyzterm.components.compose.m3.XyzPressableSurface
import com.xyzterm.components.compose.utils.XyzShapes
import com.xyzterm.icons.Error
import com.xyzterm.icons.Menu_book
import com.xyzterm.icons.XyzIcons
import com.xyzterm.resources.Res
import com.xyzterm.settings.DEFAULT_TERMINAL_EXTRA_KEYS
import com.xyzterm.settings.Settings
import com.xyzterm.settings.SettingsScreen
import com.xyzterm.settings.debugOptions.LogScreen
import com.xyzterm.settings.editor.TerminalFontScreen
import com.xyzterm.settings.language.LanguageScreen
import com.xyzterm.settings.support.Support
import com.xyzterm.settings.terminal.PackageManagerScreen
import com.xyzterm.settings.terminal.SnippetsScreen
import com.xyzterm.settings.terminal.SshProfilesScreen
import com.xyzterm.settings.terminal.TerminalAppearanceSettings
import com.xyzterm.settings.terminal.TerminalBackupsScreen
import com.xyzterm.settings.terminal.TerminalExtraKeys
import com.xyzterm.settings.terminal.UserBindingsScreen
import com.xyzterm.theme.XyzTheme
import com.xyzterm.utils.application
import java.util.TimeZone
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.annotation.Config
import org.robolectric.annotation.GraphicsMode

@RunWith(AndroidJUnit4::class)
@GraphicsMode(GraphicsMode.Mode.NATIVE)
@Config(sdk = [35], qualifiers = "w411dp-h891dp-xxhdpi")
class RedesignSmokeTest {
    @get:Rule val composeRule = createComposeRule()

    @Before
    fun setUp() {
        val app = ApplicationProvider.getApplicationContext<Application>()
        application = app
        Res.application = app
        TimeZone.setDefault(TimeZone.getTimeZone("UTC"))
        // Settings is a process-wide object and other screenshot tests leave
        // backup state behind; reset what these screens read so goldens do not
        // depend on test execution order.
        Settings.last_backup_at = 0L
        Settings.last_backup_light = false
        Settings.last_backup_error = ""
        Settings.auto_backup = false
        Settings.auto_backup_interval_hours = 6
        Settings.auto_backup_keep = 3
        Settings.backup_mode = "full"
        Settings.terminal_extra_keys = DEFAULT_TERMINAL_EXTRA_KEYS
    }

    private fun capture(
        name: String,
        dark: Boolean = true,
        amoled: Boolean = false,
        content: @Composable () -> Unit,
    ) {
        composeRule.setContent {
            XyzTheme(darkTheme = dark, highContrastDarkTheme = amoled, dynamicColor = false) { content() }
        }
        composeRule.waitForIdle()
        composeRule.onRoot().captureRoboImage("src/test/screenshots/$name.png")
    }

    @Test fun settingsScreen() = capture("settings_screen") { SettingsScreen(rememberNavController()) }

    @Test
    fun settingsScreenLight() =
        capture("settings_screen_light", dark = false) {
            SettingsScreen(rememberNavController())
        }

    @Test
    fun settingsScreenAmoled() =
        capture("settings_screen_amoled", amoled = true) { SettingsScreen(rememberNavController()) }

    @Test
    fun themePickerLight() =
        capture("theme_picker_light", dark = false) {
            com.xyzterm.settings.theme.ThemeScreen(rememberNavController())
        }

    @Test
    fun themePickerDarkSelected() {
        val oldMode = Settings.theme_mode
        try {
            // MODE_NIGHT_YES: verify the selected middle segment becomes a full pill.
            Settings.theme_mode = 2
            capture("theme_picker_dark_selected") {
                com.xyzterm.settings.theme.ThemeScreen(rememberNavController())
            }
        } finally {
            Settings.theme_mode = oldMode
        }
    }

    @Test
    fun appearanceScreenDark() = capture("appearance_screen") { TerminalAppearanceSettings(rememberNavController()) }

    @Test
    fun appearanceScreenLight() =
        capture("appearance_screen_light", dark = false) { TerminalAppearanceSettings(rememberNavController()) }

    @Test fun backupsScreenLight() = capture("terminal_backups_screen_light", dark = false) { TerminalBackupsScreen() }

    @Test fun languageScreen() = capture("language_screen") { LanguageScreen() }

    @Test fun userBindingsScreen() = capture("binds_screen") { UserBindingsScreen() }

    @Test fun sshProfilesScreen() = capture("ssh_profiles_screen") { SshProfilesScreen(rememberNavController()) }

    @Test fun snippetsScreen() = capture("snippets_screen") { SnippetsScreen() }

    @Test fun packageManagerScreen() = capture("package_manager_screen") { PackageManagerScreen() }

    @Test fun extraKeysScreen() = capture("extra_keys_screen") { TerminalExtraKeys() }

    @Test fun terminalBackupsScreen() = capture("terminal_backups_screen") { TerminalBackupsScreen() }

    @Test
    fun onboardingTerms() =
        capture("onboarding_terms_smoke") {
            DisclaimerScreen(onAccept = {}, onDecline = {})
        }

    @Test
    fun appIcon() =
        capture("app_icon") {
            Box(modifier = Modifier.fillMaxSize(), contentAlignment = Alignment.Center) {
                XyzAppIcon(modifier = Modifier.size(108.dp))
            }
        }

    @Test
    fun pressedButtonShapeMorph() {
        composeRule.setContent {
            XyzTheme(darkTheme = true, dynamicColor = false) {
                Column(
                    modifier = Modifier.padding(24.dp),
                    verticalArrangement = Arrangement.spacedBy(16.dp),
                ) {
                    XyzButton(
                        text = "Filled",
                        onClick = {},
                        modifier = Modifier.fillMaxWidth(),
                    )
                }
            }
        }
        composeRule.waitForIdle()
        composeRule.onNodeWithText("Filled").performTouchInput { down(center) }
        composeRule.waitForIdle()
        composeRule.onRoot().captureRoboImage("src/test/screenshots/pressed_button.png")
    }

    @Test
    fun pressedSurfaceShapeMorph() {
        composeRule.setContent {
            XyzTheme(darkTheme = true, dynamicColor = false) {
                Column(
                    modifier = Modifier.padding(24.dp),
                    verticalArrangement = Arrangement.spacedBy(16.dp),
                ) {
                    XyzPressableSurface(
                        onClick = {},
                        modifier = Modifier.fillMaxWidth().height(48.dp),
                        shape = XyzShapes.Pill,
                    ) {
                        Box(modifier = Modifier.fillMaxSize(), contentAlignment = Alignment.Center) {
                            Text(text = "Surface")
                        }
                    }
                }
            }
        }
        composeRule.waitForIdle()
        composeRule.onNodeWithText("Surface").performTouchInput { down(center) }
        composeRule.waitForIdle()
        composeRule.onRoot().captureRoboImage("src/test/screenshots/pressed_surface.png")
    }

    @Test fun terminalFontScreen() = capture("terminal_font_screen") { TerminalFontScreen() }

    @Test fun supportScreen() = capture("support_screen") { Support() }

    @Test
    fun logScreenSmoke() =
        capture("log_screen_smoke") {
            LogScreen(
                logText =
                    "[REPORT] App version: 1.1.3\n[REPORT] Version code: 5\n\n" +
                        "[INFO] main #1 started\n[WARN] main #2 needs attention\n" +
                        "[ERROR] Auto backup failed: Not enough free space\n[DEBUG] extra key row ready",
                issueTitle = "App Logs Report",
                copyLabel = "app_logs",
                onDelete = {},
            ) {
                Text(text = "Filters")
            }
        }

    @Test
    fun allThemesHaveLightDarkAndTerminalPalettes() {
        com.xyzterm.theme.builtInThemes.forEach { theme ->
            assertTrue("${theme.name} light background", theme.lightScheme.background.luminance() > 0.5f)
            assertTrue("${theme.name} dark background", theme.darkScheme.background.luminance() < 0.5f)
            assertTrue(
                "${theme.name} light terminal palette",
                theme.lightTerminalColors.getProperty("background") !=
                    theme.darkTerminalColors.getProperty("background"),
            )
        }
    }

    @Test
    fun allStrokeIconsParse() {
        val icons =
            listOf(
                XyzIcons.ArrowBack,
                XyzIcons.Person,
                XyzIcons.Code,
                XyzIcons.OpenInNew,
                XyzIcons.Copy,
                XyzIcons.Star,
                XyzIcons.Menu,
                XyzIcons.Add,
                XyzIcons.MoreVert,
                XyzIcons.Bolt,
                XyzIcons.ArrowUp,
                XyzIcons.ArrowLeft,
                XyzIcons.ArrowDown,
                XyzIcons.ArrowRight,
                XyzIcons.Search,
                XyzIcons.Clipboard,
                XyzIcons.Refresh,
                XyzIcons.Keyboard,
                XyzIcons.Archive,
                XyzIcons.ChevronRight,
                XyzIcons.Sun,
                XyzIcons.Font,
                XyzIcons.Check,
                XyzIcons.Phone,
                XyzIcons.Lock,
                XyzIcons.Eye,
                XyzIcons.Power,
                XyzIcons.History,
                XyzIcons.Trash,
                XyzIcons.Upload,
                XyzIcons.Download,
                XyzIcons.Clock,
                XyzIcons.Folder,
                XyzIcons.Warning,
                XyzIcons.Close,
                XyzIcons.Send,
                XyzIcons.Shield,
                XyzIcons.Fullscreen,
                XyzIcons.Brightness,
                XyzIcons.Settings,
                XyzIcons.Terminal,
                XyzIcons.List,
                XyzIcons.Edit,
                XyzIcons.StopSquare,
                XyzIcons.Logout,
                XyzIcons.Restore,
                XyzIcons.Info,
                XyzIcons.Rss,
                XyzIcons.File,
                XyzIcons.Sync,
                XyzIcons.Play,
                XyzIcons.Flash,
                XyzIcons.Torch,
                XyzIcons.DoNotDisturb,
                XyzIcons.Palette,
                XyzIcons.Wrench,
                XyzIcons.Heart,
                XyzIcons.Globe,
                XyzIcons.Translate,
                XyzIcons.Storage,
                XyzIcons.Bell,
                XyzIcons.Cpu,
                XyzIcons.ChevronDown,
                XyzIcons.Server,
                XyzIcons.Coffee,
                XyzIcons.Activity,
                XyzIcons.Link,
                XyzIcons.ChevronUp,
                XyzIcons.Gamepad,
                XyzIcons.Cube,
                XyzIcons.Share,
            )
        icons.forEach { icon ->
            assertEquals(24f, icon.viewportWidth)
            assertEquals(24f, icon.viewportHeight)
            assertTrue(icon.name.isNotEmpty())
        }
        assertEquals("Error", XyzIcons.Error.name)
        assertEquals("Menu_book", XyzIcons.Menu_book.name)
    }
}
