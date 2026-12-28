package com.xyzterm.ui

import android.app.Application
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.material3.Text
import androidx.compose.ui.Modifier
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.assertIsNotDisplayed
import androidx.compose.ui.test.junit4.v2.createComposeRule
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.onRoot
import androidx.compose.ui.test.performTouchInput
import androidx.compose.ui.test.swipeUp
import androidx.compose.ui.unit.dp
import androidx.navigation.compose.rememberNavController
import androidx.test.core.app.ApplicationProvider
import androidx.test.ext.junit.runners.AndroidJUnit4
import com.xyzterm.components.compose.preferences.base.PreferenceLayout
import com.xyzterm.resources.Res
import com.xyzterm.settings.DEFAULT_TERMINAL_EXTRA_KEYS
import com.xyzterm.settings.Settings
import com.xyzterm.settings.SettingsScreen
import com.xyzterm.theme.XyzTheme
import com.xyzterm.utils.application
import org.junit.Before
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.annotation.Config
import org.robolectric.annotation.GraphicsMode

@RunWith(AndroidJUnit4::class)
@GraphicsMode(GraphicsMode.Mode.NATIVE)
@Config(sdk = [35], qualifiers = "w411dp-h600dp-xxhdpi")
class ScrollInteractionTest {
    @get:Rule val composeRule = createComposeRule()

    @Before
    fun setUp() {
        val app = ApplicationProvider.getApplicationContext<Application>()
        application = app
        Res.application = app
        Settings.terminal_extra_keys = DEFAULT_TERMINAL_EXTRA_KEYS
    }

    @Test
    fun plainPreferenceLayoutScrollsByTouch() {
        composeRule.setContent {
            XyzTheme(darkTheme = true, dynamicColor = false) {
                PreferenceLayout(label = "Scroll test") {
                    repeat(10) { index ->
                        Text(text = "Row $index", modifier = Modifier.fillMaxWidth().height(64.dp))
                    }
                }
            }
        }
        composeRule.waitForIdle()
        composeRule.onNodeWithText("Row 0").assertIsDisplayed()
        composeRule.onNodeWithText("Row 9").assertIsNotDisplayed()
        composeRule.onRoot().performTouchInput {
            swipeUp(startY = height * 0.75f, endY = height * 0.25f, durationMillis = 500)
        }
        composeRule.waitForIdle()
        composeRule.onNodeWithText("Row 9").assertIsDisplayed()
    }

    @Test
    fun settingsScreenScrollsByTouch() {
        composeRule.setContent {
            XyzTheme(darkTheme = true, dynamicColor = false) {
                SettingsScreen(rememberNavController())
            }
        }
        composeRule.waitForIdle()
        composeRule.onNodeWithText("Support").assertIsNotDisplayed()
        composeRule.onRoot().performTouchInput {
            swipeUp(startY = height * 0.75f, endY = height * 0.25f, durationMillis = 500)
        }
        composeRule.waitForIdle()
        composeRule.onNodeWithText("Support").assertIsDisplayed()
    }
}
