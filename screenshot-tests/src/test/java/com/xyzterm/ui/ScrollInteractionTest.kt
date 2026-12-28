package com.xyzterm.ui

import android.app.Application
import androidx.compose.foundation.ScrollState
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.Text
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.assertIsNotDisplayed
import androidx.compose.ui.test.junit4.v2.createComposeRule
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.onRoot
import androidx.compose.ui.test.performTouchInput
import androidx.compose.ui.test.swipeUp
import androidx.compose.ui.unit.dp
import androidx.navigation.compose.rememberNavController
import androidx.test.core.app.ApplicationProvider
import androidx.test.ext.junit.runners.AndroidJUnit4
import com.xyzterm.components.compose.preferences.base.NestedScrollStretch
import com.xyzterm.components.compose.preferences.base.PreferenceColumn
import com.xyzterm.components.compose.preferences.base.PreferenceLayout
import com.xyzterm.resources.Res
import com.xyzterm.settings.DEFAULT_TERMINAL_EXTRA_KEYS
import com.xyzterm.settings.Settings
import com.xyzterm.settings.SettingsScreen
import com.xyzterm.theme.XyzTheme
import com.xyzterm.utils.application
import org.junit.Assert.assertTrue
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
    fun plainColumnScrollsByTouch() {
        lateinit var state: ScrollState
        composeRule.setContent {
            state = rememberScrollState()
            Column(modifier = Modifier.fillMaxSize().testTag("scroll").verticalScroll(state)) {
                repeat(20) { index ->
                    Text(text = "Row $index", modifier = Modifier.fillMaxWidth().height(64.dp))
                }
            }
        }
        composeRule.waitForIdle()
        composeRule.onNodeWithText("Row 19").assertIsNotDisplayed()
        composeRule.onNodeWithTag("scroll").performTouchInput {
            swipeUp(startY = height * 0.8f, endY = height * 0.2f, durationMillis = 500)
        }
        composeRule.waitForIdle()
        assertTrue("scroll value=${state.value} max=${state.maxValue}", state.value > 0)
    }

    @Test
    fun plainColumnWithThemeScrollsByTouch() {
        lateinit var state: ScrollState
        composeRule.setContent {
            XyzTheme(darkTheme = true, dynamicColor = false) {
                state = rememberScrollState()
                Column(modifier = Modifier.fillMaxSize().testTag("themed-scroll").verticalScroll(state)) {
                    repeat(20) { index ->
                        Text(text = "Row $index", modifier = Modifier.fillMaxWidth().height(64.dp))
                    }
                }
            }
        }
        composeRule.waitForIdle()
        composeRule.onNodeWithText("Row 19").assertIsNotDisplayed()
        composeRule.onNodeWithTag("themed-scroll").performTouchInput {
            swipeUp(startY = height * 0.8f, endY = height * 0.2f, durationMillis = 500)
        }
        composeRule.waitForIdle()
        assertTrue("themed scroll value=${state.value} max=${state.maxValue}", state.value > 0)
    }

    @Test
    fun columnWithNestedScrollStretchScrollsByTouch() {
        lateinit var state: ScrollState
        composeRule.setContent {
            XyzTheme(darkTheme = true, dynamicColor = false) {
                NestedScrollStretch {
                    state = rememberScrollState()
                    Column(modifier = Modifier.fillMaxSize().testTag("stretch-scroll").verticalScroll(state)) {
                        repeat(20) { index ->
                            Text(text = "Row $index", modifier = Modifier.fillMaxWidth().height(64.dp))
                        }
                    }
                }
            }
        }
        composeRule.waitForIdle()
        composeRule.onNodeWithText("Row 19").assertIsNotDisplayed()
        composeRule.onNodeWithTag("stretch-scroll").performTouchInput {
            swipeUp(startY = height * 0.8f, endY = height * 0.2f, durationMillis = 500)
        }
        composeRule.waitForIdle()
        assertTrue("stretch scroll value=${state.value} max=${state.maxValue}", state.value > 0)
    }

    @Test
    fun preferenceColumnScrollsByTouch() {
        lateinit var state: ScrollState
        composeRule.setContent {
            XyzTheme(darkTheme = true, dynamicColor = false) {
                Box(modifier = Modifier.fillMaxSize()) {
                    state = rememberScrollState()
                    PreferenceColumn(contentPadding = PaddingValues(), scrollState = state) {
                        repeat(10) { index ->
                            Text(text = "Row $index", modifier = Modifier.fillMaxWidth().height(64.dp))
                        }
                    }
                }
            }
        }
        composeRule.waitForIdle()
        composeRule.onRoot().performTouchInput {
            swipeUp(startY = height * 0.8f, endY = height * 0.2f, durationMillis = 500)
        }
        composeRule.waitForIdle()
        assertTrue("preference column value=${state.value} max=${state.maxValue}", state.value > 0)
    }

    @Test
    fun plainPreferenceLayoutScrollsByTouch() {
        lateinit var state: ScrollState
        composeRule.setContent {
            XyzTheme(darkTheme = true, dynamicColor = false) {
                state = rememberScrollState()
                PreferenceLayout(label = "Scroll test", scrollState = state) {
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
            swipeUp(startY = height * 0.8f, endY = height * 0.2f, durationMillis = 500)
        }
        composeRule.waitForIdle()
        assertTrue("preference layout value=${state.value} max=${state.maxValue}", state.value > 0)
        composeRule.onNodeWithText("Row 9").assertIsDisplayed()
    }

    @Test
    @Config(sdk = [35], qualifiers = "w411dp-h400dp-xxhdpi")
    fun settingsScreenScrollsByTouch() {
        composeRule.setContent {
            XyzTheme(darkTheme = true, dynamicColor = false) {
                SettingsScreen(rememberNavController())
            }
        }
        composeRule.waitForIdle()
        composeRule.onNodeWithText("Support").assertIsNotDisplayed()
        composeRule.onRoot().performTouchInput {
            swipeUp(startY = height * 0.8f, endY = height * 0.2f, durationMillis = 500)
        }
        composeRule.waitForIdle()
        composeRule.onNodeWithText("Support").assertIsDisplayed()
    }
}
