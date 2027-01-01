package com.xyzterm.ui

import android.app.Application
import android.view.ContextThemeWrapper
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.width
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.remember
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalContext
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
import androidx.test.core.app.ApplicationProvider
import androidx.test.ext.junit.runners.AndroidJUnit4
import com.github.takahirom.roborazzi.captureRoboImage
import com.xyzterm.activities.settings.DisclaimerScreen
import com.xyzterm.commands.global.SettingsCommand
import com.xyzterm.commands.global.TerminalActionCommands
import com.xyzterm.components.BrandHeader
import com.xyzterm.components.SingleInputDialog
import com.xyzterm.components.compose.m3.XyzButton
import com.xyzterm.components.compose.m3.XyzDialogContent
import com.xyzterm.components.compose.m3.XyzTonalButton
import com.xyzterm.components.compose.preferences.base.PreferenceGroup
import com.xyzterm.components.compose.preferences.base.PreferenceLayout
import com.xyzterm.components.compose.preferences.base.PreferenceTemplate
import com.xyzterm.components.compose.preferences.category.PreferenceCategory
import com.xyzterm.icons.XyzIcons
import com.xyzterm.resources.Res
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
import com.xyzterm.utils.AppDialogHost
import com.xyzterm.utils.DialogHost
import com.xyzterm.utils.DialogRequest
import com.xyzterm.utils.application
import java.util.TimeZone
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.annotation.Config
import org.robolectric.annotation.GraphicsMode
import org.robolectric.shadows.ShadowBuild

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
    fun onboardingTerms() {
        composeRule.setContent { DisclaimerScreen(onAccept = {}, onDecline = {}) }
        composeRule.waitForIdle()
        composeRule.onRoot().captureRoboImage("src/test/screenshots/onboarding_terms.png")
    }

    @Test
    fun onboardingPermissions() {
        composeRule.setContent {
            OnboardingPermissionsScreen(
                storageGranted = true,
                notificationsGranted = false,
                onStorageClick = {},
                onNotificationsClick = {},
                onContinue = {},
            )
        }
        composeRule.waitForIdle()
        composeRule.onRoot().captureRoboImage("src/test/screenshots/onboarding_permissions.png")
    }

    @Test
    fun onboardingInstalling() {
        composeRule.setContent { InstallCopyingScreen(progress = 0.72f) }
        composeRule.waitForIdle()
        composeRule.onRoot().captureRoboImage("src/test/screenshots/onboarding_installing.png")
    }

    @Test
    fun onboardingSuccess() {
        ShadowBuild.setSupportedAbis(arrayOf("arm64-v8a"))
        composeRule.setContent { InstallSuccessScreen(onOpenTerminal = {}) }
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
                        icon = XyzIcons.Edit,
                    )
                }
            }
        }
        composeRule.waitForIdle()
        composeRule.onNode(isDialog()).captureRoboImage("src/test/screenshots/single_input_dialog.png")
    }

    @Test
    fun dialogHostShowsOnlyTheRoundedCard() {
        val oldThemeMode = Settings.theme_mode
        val request =
            DialogRequest(
                id = 9001L,
                createdAt = System.currentTimeMillis(),
                cancelable = true,
            ) {
                XyzDialogContent(
                    title = "Manage storage",
                    icon = XyzIcons.Folder,
                    text =
                        "xyzterm needs access to your storage so the terminal can read and write files. Please allow the access in the upcoming system setting.",
                    buttons = {
                        XyzTonalButton(text = "Ignore", onClick = {})
                        Spacer(modifier = Modifier.width(8.dp))
                        XyzButton(text = "OK", onClick = {})
                    },
                )
            }
        Settings.theme_mode = 2 // AppCompatDelegate.MODE_NIGHT_YES
        DialogHost.push(request)
        try {
            composeRule.setContent {
                XyzTheme(darkTheme = true, dynamicColor = false) {
                    Box(modifier = Modifier.fillMaxSize().background(Color(0xFF1E88E5))) { AppDialogHost() }
                }
            }
            composeRule.waitForIdle()
            composeRule.onNode(isDialog()).captureRoboImage("src/test/screenshots/dialog_host.png")
        } finally {
            DialogHost.remove(request.id)
            Settings.theme_mode = oldThemeMode
        }
    }

    @Test
    fun terminalHealthRows() {
        // The LOADING row contains an indeterminate spinner; freeze the clock so
        // the captured frame does not depend on when the test happens to run.
        composeRule.mainClock.autoAdvance = false
        try {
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
                                    check = Check("xyzroot", CheckStatus.LOADING, run = { true }),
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
            composeRule.mainClock.advanceTimeByFrame()
            composeRule.waitForIdle()
            composeRule.onRoot().captureRoboImage("src/test/screenshots/terminal_health_rows.png")
        } finally {
            composeRule.mainClock.autoAdvance = true
        }
    }

    @Test
    fun themePicker() {
        composeRule.setContent {
            XyzTheme(darkTheme = true, dynamicColor = false) { ThemeScreen() }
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
                        Text("An xyzroot userspace rootfs, bundled inside the APK and installed on first launch.")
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
        PreferenceLayout(label = "Settings", backArrowVisible = true) {
            BrandHeader()
            PreferenceGroup(heading = "Preferences") {
                PreferenceCategory(
                    label = "App",
                    description = "Appearance and behavior",
                    icon = XyzIcons.Phone,
                    onNavigate = {},
                    endWidget = { Text("›") },
                )
                PreferenceCategory(
                    label = "Themes",
                    description = "Colors and dark mode",
                    icon = XyzIcons.Palette,
                    onNavigate = {},
                    endWidget = { Text("›") },
                )
            }
        }
    }
}
