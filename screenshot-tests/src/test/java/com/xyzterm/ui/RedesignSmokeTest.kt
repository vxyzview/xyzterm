package com.xyzterm.ui

import android.app.Application
import androidx.compose.runtime.Composable
import androidx.compose.ui.test.junit4.v2.createComposeRule
import androidx.compose.ui.test.onRoot
import androidx.navigation.compose.rememberNavController
import androidx.test.core.app.ApplicationProvider
import androidx.test.ext.junit.runners.AndroidJUnit4
import com.github.takahirom.roborazzi.captureRoboImage
import com.xyzterm.activities.settings.DisclaimerScreen
import com.xyzterm.icons.Error
import com.xyzterm.icons.Menu_book
import com.xyzterm.icons.XyzIcons
import com.xyzterm.resources.Res
import com.xyzterm.settings.Settings
import com.xyzterm.settings.SettingsScreen
import com.xyzterm.settings.language.LanguageScreen
import com.xyzterm.settings.terminal.PackageManagerScreen
import com.xyzterm.settings.terminal.SnippetsScreen
import com.xyzterm.settings.terminal.SshProfilesScreen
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
    }

    private fun capture(name: String, dark: Boolean = true, content: @Composable () -> Unit) {
        composeRule.setContent { XyzTheme(darkTheme = dark, dynamicColor = false) { content() } }
        composeRule.waitForIdle()
        composeRule.onRoot().captureRoboImage("src/test/screenshots/$name.png")
    }

    @Test fun settingsScreen() = capture("settings_screen") { SettingsScreen(rememberNavController()) }

    @Test
    fun settingsScreenLight() =
        capture("settings_screen_light", dark = false) {
            SettingsScreen(rememberNavController())
        }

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
