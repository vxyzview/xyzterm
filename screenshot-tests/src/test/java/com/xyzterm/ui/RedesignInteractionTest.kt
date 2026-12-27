package com.xyzterm.ui

import android.app.Application
import androidx.compose.ui.test.hasSetTextAction
import androidx.compose.ui.test.junit4.v2.createComposeRule
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performTextInput
import androidx.compose.ui.test.performTextReplacement
import androidx.navigation.compose.rememberNavController
import androidx.test.core.app.ApplicationProvider
import androidx.test.ext.junit.runners.AndroidJUnit4
import com.xyzterm.resources.Res
import com.xyzterm.settings.Settings
import com.xyzterm.settings.SettingsScreen
import com.xyzterm.settings.terminal.TerminalExtraKeys
import com.xyzterm.terminal.SessionDrawerRow
import com.xyzterm.terminal.SessionState
import com.xyzterm.theme.XyzTheme
import com.xyzterm.utils.application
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
class RedesignInteractionTest {
    @get:Rule val composeRule = createComposeRule()

    @Before
    fun setUp() {
        val app = ApplicationProvider.getApplicationContext<Application>()
        application = app
        Res.application = app
    }

    @Test
    fun sessionDrawerRowSelectsSession() {
        var selected = false
        composeRule.setContent {
            XyzTheme(darkTheme = true, dynamicColor = false) {
                SessionDrawerRow(
                    name = "main",
                    state = SessionState.LIVE,
                    selected = false,
                    cwd = "/home/user",
                    error = null,
                    onSelect = { selected = true },
                    onRename = {},
                )
            }
        }
        composeRule.onNodeWithText("main").performClick()
        composeRule.runOnIdle { assertTrue("tapping a session row must select it", selected) }
    }

    @Test
    fun extraKeysEditorSavesEachChange() {
        val original = Settings.terminal_extra_keys
        val updated = """[["ESC","HOME"],["CTRL","ALT"]]"""
        try {
            composeRule.setContent {
                XyzTheme(darkTheme = true, dynamicColor = false) { TerminalExtraKeys() }
            }
            composeRule.onAllNodes(hasSetTextAction())[0].performTextReplacement(updated)
            composeRule.waitUntil(timeoutMillis = 5_000) { Settings.terminal_extra_keys == updated }
            assertEquals(updated, Settings.terminal_extra_keys)
        } finally {
            Settings.terminal_extra_keys = original
        }
    }

    @Test
    fun settingsSearchFiltersAndClears() {
        composeRule.setContent {
            XyzTheme(darkTheme = true, dynamicColor = false) { SettingsScreen(rememberNavController()) }
        }

        composeRule.onAllNodes(hasSetTextAction())[0].performTextInput("themes")
        composeRule.waitUntil(timeoutMillis = 5_000) {
            composeRule.onAllNodes(androidx.compose.ui.test.hasText("1 result")).fetchSemanticsNodes().isNotEmpty()
        }
        composeRule.onNodeWithText("Themes").assertExists()
        composeRule.onNodeWithText("Application").assertDoesNotExist()

        composeRule.onAllNodes(hasSetTextAction())[0].performTextReplacement("no-such-setting")
        composeRule.waitUntil(timeoutMillis = 5_000) {
            composeRule
                .onAllNodes(androidx.compose.ui.test.hasText("No settings match that search."))
                .fetchSemanticsNodes()
                .isNotEmpty()
        }
        composeRule.onNodeWithText("Clear search").performClick()
        composeRule.waitUntil(timeoutMillis = 5_000) {
            composeRule.onAllNodes(androidx.compose.ui.test.hasText("Application")).fetchSemanticsNodes().isNotEmpty()
        }
    }
}
