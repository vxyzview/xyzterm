package com.xyzterm.ui

import android.app.Application
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.padding
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.ui.Modifier
import androidx.compose.ui.test.junit4.v2.createComposeRule
import androidx.compose.ui.test.onRoot
import androidx.compose.ui.unit.dp
import androidx.test.core.app.ApplicationProvider
import androidx.test.ext.junit.runners.AndroidJUnit4
import com.github.takahirom.roborazzi.captureRoboImage
import com.xyzterm.components.BrandHeader
import com.xyzterm.components.SetupCard
import com.xyzterm.components.SetupHeading
import com.xyzterm.components.SetupPrimaryAction
import com.xyzterm.components.compose.preferences.base.PreferenceGroup
import com.xyzterm.components.compose.preferences.base.PreferenceTemplate
import com.xyzterm.commands.global.TerminalActionCommands
import com.xyzterm.commands.global.SettingsCommand
import com.xyzterm.resources.Res
import com.xyzterm.settings.Settings
import com.xyzterm.settings.terminal.TerminalBackupsScreen
import com.xyzterm.terminal.CommandPaletteContent
import com.xyzterm.terminal.PaletteAction
import com.xyzterm.theme.XyzTheme
import com.xyzterm.utils.application
import org.junit.Before
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.annotation.Config
import org.robolectric.annotation.GraphicsMode
import java.util.TimeZone

@RunWith(AndroidJUnit4::class)
@GraphicsMode(GraphicsMode.Mode.NATIVE)
@Config(sdk = [35], qualifiers = "w411dp-h891dp-xxhdpi")
class DesignSystemScreenshotTest {
    @get:Rule val composeRule = createComposeRule()

    @Before
    fun setUp() {
        val app = ApplicationProvider.getApplicationContext<Application>()
        application = app
        Res.application = app
        TimeZone.setDefault(TimeZone.getTimeZone("UTC"))
    }

    @Test
    fun settingsCards() {
        composeRule.setContent {
            XyzTheme(darkTheme = true, dynamicColor = false) {
                Surface(color = MaterialTheme.colorScheme.background) {
                    Column(modifier = Modifier.padding(16.dp)) {
                        PreferenceGroup(heading = "Highlights") {
                            PreferenceTemplate(
                                title = { Text("Real Debian Linux, no root") },
                                description = {
                                    Text(
                                        "A tawcroot userspace rootfs, bundled inside the APK and installed on first launch.",
                                    )
                                },
                            )
                            PreferenceTemplate(
                                title = { Text("Full terminal emulator") },
                                description = {
                                    Text("Configurable font, font size, cursor style, scrollback buffer and colors.")
                                },
                            )
                        }
                    }
                }
            }
        }
        composeRule.waitForIdle()
        composeRule.onRoot().captureRoboImage("src/test/screenshots/settings_cards.png")
    }

    @Test
    fun setupCard() {
        composeRule.setContent {
            XyzTheme(darkTheme = true, dynamicColor = false) {
                Surface(color = MaterialTheme.colorScheme.background) {
                    Column(modifier = Modifier.padding(24.dp)) {
                        SetupHeading(
                            title = "Set up your shell",
                            description = "A few quick choices before your Linux environment is ready.",
                        )
                        SetupCard {
                            Column(modifier = Modifier.padding(18.dp)) {
                                Text("File access (optional)", style = MaterialTheme.typography.titleSmall)
                                Text(
                                    "Let the shell see shared folders and other files.",
                                    style = MaterialTheme.typography.bodySmall,
                                )
                            }
                        }
                        SetupPrimaryAction(text = "Continue", onClick = {})
                    }
                }
            }
        }
        composeRule.waitForIdle()
        composeRule.onRoot().captureRoboImage("src/test/screenshots/setup_card.png")
    }

    @Test
    fun brandHeader() {
        composeRule.setContent {
            XyzTheme(darkTheme = true, dynamicColor = false) {
                Surface(color = MaterialTheme.colorScheme.background) {
                    Column(modifier = Modifier.padding(vertical = 16.dp)) { BrandHeader() }
                }
            }
        }
        composeRule.waitForIdle()
        composeRule.onRoot().captureRoboImage("src/test/screenshots/brand_header.png")
    }

    @Test
    fun commandPalette() {
        val actions =
            (TerminalActionCommands.commands + SettingsCommand()).map { command ->
                PaletteAction(command.getIcon(), command.getLabel()) {}
            }
        composeRule.setContent {
            XyzTheme(darkTheme = true, dynamicColor = false) {
                Surface(color = MaterialTheme.colorScheme.background) {
                    Box(modifier = Modifier.padding(16.dp)) { CommandPaletteContent(actions) }
                }
            }
        }
        composeRule.waitForIdle()
        composeRule.onRoot().captureRoboImage("src/test/screenshots/command_palette.png")
    }

    @Test
    fun backupScreen() {
        Settings.last_backup_at = 1_767_225_600_000L
        Settings.last_backup_light = false
        composeRule.setContent {
            XyzTheme(darkTheme = true, dynamicColor = false) { TerminalBackupsScreen() }
        }
        composeRule.waitForIdle()
        composeRule.onRoot().captureRoboImage("src/test/screenshots/backup_screen.png")
    }
}
