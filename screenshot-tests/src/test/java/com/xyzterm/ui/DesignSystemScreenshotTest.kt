package com.xyzterm.ui

import android.app.Application
import android.view.ContextThemeWrapper
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.padding
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.remember
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.isDialog
import androidx.compose.ui.test.junit4.v2.createComposeRule
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.onRoot
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performTextInput
import androidx.compose.ui.unit.dp
import androidx.navigation.compose.rememberNavController
import androidx.test.core.app.ApplicationProvider
import androidx.test.ext.junit.runners.AndroidJUnit4
import com.github.takahirom.roborazzi.captureRoboImage
import com.xyzterm.activities.settings.DisclaimerScreen
import com.xyzterm.commands.global.SettingsCommand
import com.xyzterm.commands.global.TerminalActionCommands
import com.xyzterm.components.BrandHeader
import com.xyzterm.components.EmptyState
import com.xyzterm.components.SetupCard
import com.xyzterm.components.SetupHeading
import com.xyzterm.components.SetupPrimaryAction
import com.xyzterm.components.SingleInputDialog
import com.xyzterm.components.compose.preferences.base.PreferenceGroup
import com.xyzterm.components.compose.preferences.base.PreferenceLayout
import com.xyzterm.components.compose.preferences.base.PreferenceTemplate
import com.xyzterm.components.compose.preferences.base.ProvideIsExpandedScreen
import com.xyzterm.components.compose.preferences.category.PreferenceCategory
import com.xyzterm.resources.Res
import com.xyzterm.resources.drawables
import com.xyzterm.settings.Settings
import com.xyzterm.settings.terminal.Check
import com.xyzterm.settings.terminal.CheckStatus
import com.xyzterm.settings.terminal.TerminalBackupsScreen
import com.xyzterm.settings.terminal.TerminalCheckRow
import com.xyzterm.settings.theme.ThemeScreen
import com.xyzterm.terminal.CommandPaletteContent
import com.xyzterm.terminal.InstallCopyingScreen
import com.xyzterm.terminal.InstallSuccessScreen
import com.xyzterm.terminal.OnboardingPermissionsScreen
import com.xyzterm.terminal.PaletteAction
import com.xyzterm.terminal.SessionDrawerRow
import com.xyzterm.terminal.SessionState
import com.xyzterm.theme.XyzTheme
import com.xyzterm.utils.application
import java.util.TimeZone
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
                    SettingsCardsSample()
                }
            }
        }
        composeRule.waitForIdle()
        composeRule.onRoot().captureRoboImage("src/test/screenshots/settings_cards.png")
    }

    @Test
    fun settingsCardsLight() {
        composeRule.setContent {
            XyzTheme(darkTheme = false, dynamicColor = false) {
                Surface(color = MaterialTheme.colorScheme.background) { SettingsCardsSample() }
            }
        }
        composeRule.waitForIdle()
        composeRule.onRoot().captureRoboImage("src/test/screenshots/settings_cards_light.png")
    }

    @Test
    fun settingsHub() {
        composeRule.setContent {
            XyzTheme(darkTheme = true, dynamicColor = false) {
                SettingsHubSample()
            }
        }
        composeRule.waitForIdle()
        composeRule.onRoot().captureRoboImage("src/test/screenshots/settings_hub.png")
    }

    @Test
    @Config(qualifiers = "w900dp-h1200dp-xxhdpi")
    fun settingsHubExpanded() {
        composeRule.setContent {
            XyzTheme(darkTheme = true, dynamicColor = false) {
                SettingsHubSample()
            }
        }
        composeRule.waitForIdle()
        composeRule.onRoot().captureRoboImage("src/test/screenshots/settings_hub_expanded.png")
    }

    @Test
    fun emptyState() {
        composeRule.setContent {
            XyzTheme(darkTheme = true, dynamicColor = false) {
                Surface(color = MaterialTheme.colorScheme.background) {
                    EmptyState(
                        painter = painterResource(drawables.terminal),
                        text = "No sessions yet",
                        actionLabel = "New session",
                        onAction = {},
                    )
                }
            }
        }
        composeRule.waitForIdle()
        composeRule.onRoot().captureRoboImage("src/test/screenshots/empty_state.png")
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
    fun onboardingTerms() {
        composeRule.setContent {
            XyzTheme(darkTheme = true, dynamicColor = false) {
                DisclaimerScreen(onAccept = {}, onDecline = {})
            }
        }
        composeRule.waitForIdle()
        composeRule.onRoot().captureRoboImage("src/test/screenshots/onboarding_terms.png")
    }

    @Test
    fun onboardingPermissions() {
        composeRule.setContent {
            XyzTheme(darkTheme = true, dynamicColor = false) {
                OnboardingPermissionsScreen(
                    storageGranted = true,
                    notificationsGranted = false,
                    onStorageClick = {},
                    onNotificationsClick = {},
                    onContinue = {},
                )
            }
        }
        composeRule.waitForIdle()
        composeRule.onRoot().captureRoboImage("src/test/screenshots/onboarding_permissions.png")
    }

    @Test
    fun onboardingInstalling() {
        composeRule.setContent {
            XyzTheme(darkTheme = true, dynamicColor = false) { InstallCopyingScreen(progress = 0.72f) }
        }
        composeRule.waitForIdle()
        composeRule.onRoot().captureRoboImage("src/test/screenshots/onboarding_installing.png")
    }

    @Test
    fun onboardingSuccess() {
        composeRule.setContent {
            XyzTheme(darkTheme = true, dynamicColor = false) { InstallSuccessScreen(onOpenTerminal = {}) }
        }
        composeRule.waitForIdle()
        composeRule.onRoot().captureRoboImage("src/test/screenshots/onboarding_success.png")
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
        val shortcuts = listOf("Ctrl+Shift+T", "Ctrl+Shift+F", null, null, null, null, "Ctrl+,")
        val actions =
            (TerminalActionCommands.commands + SettingsCommand()).mapIndexed { index, command ->
                PaletteAction(
                    icon = command.getIcon(),
                    label = command.getLabel(),
                    shortcut = shortcuts.getOrNull(index),
                ) {}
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
    fun commandPaletteFiltersAndDisplaysShortcuts() {
        var clicked = false
        val icons = (TerminalActionCommands.commands + SettingsCommand()).map { it.getIcon() }
        val actions =
            listOf(
                PaletteAction(icons[0], "New session", "Ctrl+Shift+T") {},
                PaletteAction(icons[1], "Paste", "Ctrl+Shift+V") { clicked = true },
                PaletteAction(icons[2], "Settings", "Ctrl+,") {},
            )
        composeRule.setContent {
            XyzTheme(darkTheme = true, dynamicColor = false) {
                Surface(color = MaterialTheme.colorScheme.background) {
                    Box(modifier = Modifier.padding(16.dp)) { CommandPaletteContent(actions) }
                }
            }
        }
        composeRule.onNodeWithText("New session").assertIsDisplayed()
        composeRule.onNodeWithText("Ctrl+Shift+T").assertIsDisplayed()

        composeRule.onNodeWithTag("command-palette-search").performTextInput("pas")
        composeRule.waitForIdle()

        composeRule.onNodeWithText("Paste").assertIsDisplayed()
        assertTrue(composeRule.onAllNodesWithText("New session").fetchSemanticsNodes().isEmpty())
        composeRule.onNodeWithText("Paste").performClick()
        composeRule.runOnIdle { assertTrue(clicked) }
    }

    @Test
    fun sessionDrawerRows() {
        composeRule.setContent {
            XyzTheme(darkTheme = true, dynamicColor = false) {
                Surface(color = MaterialTheme.colorScheme.background) {
                    Column(
                        modifier = Modifier.padding(16.dp),
                        verticalArrangement = androidx.compose.foundation.layout.Arrangement.spacedBy(8.dp),
                    ) {
                        SessionDrawerRow(
                            name = "main",
                            state = SessionState.LIVE,
                            selected = true,
                            cwd = "/home/user",
                            error = null,
                            onSelect = {},
                            onRename = {},
                        )
                        SessionDrawerRow(
                            name = "build",
                            state = SessionState.DORMANT,
                            selected = false,
                            cwd = "/home/user/project",
                            error = null,
                            onSelect = {},
                            onRename = {},
                        )
                        SessionDrawerRow(
                            name = "ssh-prod",
                            state = SessionState.STARTING,
                            selected = false,
                            cwd = "/root",
                            error = null,
                            onSelect = {},
                            onRename = {},
                        )
                        SessionDrawerRow(
                            name = "broken",
                            state = SessionState.FAILED,
                            selected = false,
                            cwd = null,
                            error = "No space left on device",
                            onSelect = {},
                            onRename = {},
                        )
                    }
                }
            }
        }
        composeRule.waitForIdle()
        composeRule.onRoot().captureRoboImage("src/test/screenshots/session_drawer_rows.png")
    }

    @Test
    fun singleInputDialog() {
        composeRule.setContent {
            XyzTheme(darkTheme = true, dynamicColor = false) {
                Surface(color = MaterialTheme.colorScheme.background) {
                    SingleInputDialog(
                        title = "Rename session",
                        inputLabel = "Name",
                        inputValue = "bad name",
                        onInputValueChange = {},
                        onConfirm = {},
                        errorMessage = "Use letters, numbers, dots, dashes or underscores only",
                    )
                }
            }
        }
        composeRule.waitForIdle()
        composeRule.onNode(isDialog()).captureRoboImage("src/test/screenshots/single_input_dialog.png")
    }

    @Test
    fun terminalHealthRows() {
        composeRule.setContent {
            val baseContext = LocalContext.current
            val themedContext = remember { ContextThemeWrapper(baseContext, com.xyzterm.R.style.Theme_Karbon) }
            CompositionLocalProvider(LocalContext provides themedContext) {
                XyzTheme(darkTheme = true, dynamicColor = false) {
                    Surface(color = MaterialTheme.colorScheme.background) {
                        Column(modifier = Modifier.padding(16.dp)) {
                            TerminalCheckRow(
                                check = Check("Rootfs", CheckStatus.SUCCESS, run = { true }),
                                onToggle = {},
                            )
                            TerminalCheckRow(
                                check = Check("tawcroot", CheckStatus.LOADING, run = { true }),
                                onToggle = {},
                            )
                            TerminalCheckRow(
                                check =
                                    Check(
                                        label = "Shell startup",
                                        status = CheckStatus.FAILED,
                                        logs = listOf("Error: exec failed", "Exit code 1"),
                                        isExpanded = true,
                                        run = { false },
                                    ),
                                onToggle = {},
                            )
                            TerminalCheckRow(
                                check = Check("Permissions", CheckStatus.PENDING, run = { true }),
                                onToggle = {},
                            )
                        }
                    }
                }
            }
        }
        composeRule.waitForIdle()
        composeRule.onRoot().captureRoboImage("src/test/screenshots/terminal_health_rows.png")
    }

    @Test
    fun themePicker() {
        composeRule.setContent {
            XyzTheme(darkTheme = true, dynamicColor = false) { ThemeScreen(rememberNavController()) }
        }
        composeRule.waitForIdle()
        composeRule.onRoot().captureRoboImage("src/test/screenshots/theme_picker.png")
    }

    @Test
    fun backupScreen() {
        Settings.last_backup_at = 1_767_225_600_000L
        Settings.last_backup_light = false
        Settings.last_backup_error = ""
        composeRule.setContent {
            XyzTheme(darkTheme = true, dynamicColor = false) { TerminalBackupsScreen() }
        }
        composeRule.waitForIdle()
        composeRule.onRoot().captureRoboImage("src/test/screenshots/backup_screen.png")
    }

    @Composable
    private fun SettingsCardsSample() {
        Column(modifier = Modifier.padding(16.dp)) {
            PreferenceGroup(heading = "Highlights") {
                PreferenceTemplate(
                    title = { Text("Real Debian Linux, no root") },
                    description = {
                        Text("A tawcroot userspace rootfs, bundled inside the APK and installed on first launch.")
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

    @Composable
    private fun SettingsHubSample() {
        ProvideIsExpandedScreen {
            PreferenceLayout(label = "Settings", backArrowVisible = true) {
                BrandHeader()
                PreferenceGroup(heading = "Preferences") {
                    PreferenceCategory(
                        label = "App",
                        description = "Appearance and behavior",
                        iconResource = drawables.android,
                        onNavigate = {},
                        endWidget = { Text("›") },
                    )
                    PreferenceCategory(
                        label = "Themes",
                        description = "Colors and dark mode",
                        iconResource = drawables.palette,
                        onNavigate = {},
                        endWidget = { Text("›") },
                    )
                }
            }
        }
    }
}
