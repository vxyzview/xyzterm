package com.xyzterm.ui

import android.app.Application
import androidx.compose.foundation.layout.size
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.semantics.SemanticsProperties
import androidx.compose.ui.test.hasSetTextAction
import androidx.compose.ui.test.junit4.v2.createComposeRule
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performTextInput
import androidx.compose.ui.test.performTextReplacement
import androidx.compose.ui.unit.Dp
import androidx.navigation.compose.rememberNavController
import androidx.test.core.app.ApplicationProvider
import androidx.test.ext.junit.runners.AndroidJUnit4
import com.xyzterm.components.compose.m3.XyzButton
import com.xyzterm.components.compose.m3.XyzIconButton
import com.xyzterm.components.compose.m3.XyzPressableSurface
import com.xyzterm.components.compose.m3.XyzSearchField
import com.xyzterm.components.compose.m3.XyzTonalButton
import com.xyzterm.icons.XyzIcons
import com.xyzterm.resources.Res
import com.xyzterm.settings.Settings
import com.xyzterm.settings.SettingsScreen
import com.xyzterm.settings.terminal.TerminalExtraKeys
import com.xyzterm.settings.theme.ThemeScreen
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
            // Put the original back through the field too: the screen persists
            // its visible text again on dispose, so only restoring the static
            // value here would leak the edited matrix into the next test.
            composeRule.onAllNodes(hasSetTextAction())[0].performTextReplacement(original)
            composeRule.waitUntil(timeoutMillis = 5_000) { Settings.terminal_extra_keys == original }
        } finally {
            Settings.terminal_extra_keys = original
        }
    }

    @Test
    fun customButtonsInvokeOnClick() {
        var clicks = 0
        composeRule.setContent {
            XyzTheme(darkTheme = true, dynamicColor = false) {
                androidx.compose.foundation.layout.Column {
                    XyzButton(text = "Filled", onClick = { clicks++ })
                    XyzTonalButton(text = "Tonal", onClick = { clicks++ })
                    XyzPressableSurface(
                        onClick = { clicks++ },
                        modifier = Modifier.size(Dp(48f)),
                    ) {
                        androidx.compose.material3.Text(text = "Surface")
                    }
                    XyzIconButton(
                        icon = XyzIcons.Add,
                        contentDescription = "Icon",
                        onClick = { clicks++ },
                    )
                }
            }
        }
        composeRule.onNodeWithText("Filled").performClick()
        composeRule.onNodeWithText("Tonal").performClick()
        composeRule.onNodeWithText("Surface").performClick()
        composeRule.onNodeWithContentDescription("Icon").performClick()
        composeRule.runOnIdle { assertEquals(4, clicks) }
    }

    @Test
    fun searchFieldPullsBackInputRejectedByParent() {
        composeRule.setContent {
            XyzTheme(darkTheme = true, dynamicColor = false) {
                var query by remember { mutableStateOf("") }
                XyzSearchField(
                    value = query,
                    onValueChange = { query = it.filter(Char::isLetterOrDigit) },
                    placeholder = "Search",
                )
            }
        }

        composeRule.onAllNodes(hasSetTextAction())[0].performTextInput("abc-123")
        composeRule.waitUntil(timeoutMillis = 5_000) {
            composeRule
                .onAllNodes(hasSetTextAction())
                .fetchSemanticsNodes()
                .single()
                .config[SemanticsProperties.EditableText]
                .text == "abc123"
        }
    }

    @Test
    fun themeLightButtonAndThemeCardWork() {
        val oldMode = Settings.theme_mode
        val oldTheme = Settings.theme
        try {
            composeRule.setContent {
                XyzTheme(darkTheme = true, dynamicColor = false) { ThemeScreen() }
            }
            composeRule.onNodeWithText("Light").performClick()
            composeRule.waitUntil(timeoutMillis = 5_000) {
                Settings.theme_mode == 1
            }
            composeRule.onNodeWithText("Tokyo Night").performClick()
            composeRule.waitUntil(timeoutMillis = 5_000) { Settings.theme == "tokyonight" }
        } finally {
            Settings.theme_mode = oldMode
            Settings.theme = oldTheme
            try {
                Class.forName("androidx.appcompat.app.AppCompatDelegate")
                    .getMethod("setDefaultNightMode", Int::class.javaPrimitiveType)
                    .invoke(null, oldMode)
            } catch (_: Throwable) {}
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
