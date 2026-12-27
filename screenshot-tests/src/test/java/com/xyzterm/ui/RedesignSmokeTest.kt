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
import com.xyzterm.resources.Res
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
}
