package com.xyzterm.ui

import android.app.Application
import androidx.compose.ui.semantics.SemanticsActions
import androidx.compose.ui.test.assertIsEnabled
import androidx.compose.ui.test.assertIsNotEnabled
import androidx.compose.ui.test.hasScrollAction
import androidx.compose.ui.test.junit4.v2.createComposeRule
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performSemanticsAction
import androidx.test.core.app.ApplicationProvider
import androidx.test.ext.junit.runners.AndroidJUnit4
import com.xyzterm.activities.settings.DisclaimerScreen
import com.xyzterm.resources.Res
import com.xyzterm.settings.Settings
import com.xyzterm.terminal.InstallSuccessScreen
import com.xyzterm.terminal.OnboardingPermissionsScreen
import com.xyzterm.utils.application
import org.junit.After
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
@Config(sdk = [35], qualifiers = "w411dp-h600dp-xxhdpi")
class OnboardingInteractionTest {
    @get:Rule val composeRule = createComposeRule()

    @Before
    fun setUp() {
        val app = ApplicationProvider.getApplicationContext<Application>()
        application = app
        Res.application = app
        Settings.shown_disclaimer = false
    }

    @After
    fun tearDown() {
        Settings.shown_disclaimer = false
    }

    @Test
    fun termsAcceptWaitsForScrollToEnd() {
        var accepted = false
        composeRule.setContent {
            DisclaimerScreen(onAccept = { accepted = true }, onDecline = {})
        }
        composeRule.onNodeWithText("I accept").assertIsNotEnabled()
        composeRule.onNode(hasScrollAction()).performSemanticsAction(SemanticsActions.ScrollBy) { scrollBy ->
            scrollBy(0f, 100_000f)
        }
        composeRule.waitForIdle()
        composeRule.onNodeWithText("I accept").assertIsEnabled()
        composeRule.onNodeWithText("I accept").performClick()
        assertTrue(accepted)
    }

    @Test
    fun permissionsCanContinueWithoutGranting() {
        var storageTaps = 0
        var notificationTaps = 0
        var continues = 0
        composeRule.setContent {
            OnboardingPermissionsScreen(
                storageGranted = false,
                notificationsGranted = false,
                onStorageClick = { storageTaps++ },
                onNotificationsClick = { notificationTaps++ },
                onContinue = { continues++ },
            )
        }
        composeRule.onNodeWithText("File access (optional)").performClick()
        composeRule.onNodeWithText("Notifications (optional)").performClick()
        composeRule.onNodeWithText("Continue").performClick()
        assertEquals(1, storageTaps)
        assertEquals(1, notificationTaps)
        assertEquals(1, continues)
    }

    @Test
    fun successOpensTerminalOnlyOnTap() {
        var opens = 0
        composeRule.setContent { InstallSuccessScreen(onOpenTerminal = { opens++ }) }
        assertEquals(0, opens)
        composeRule.onNodeWithText("Open terminal").performClick()
        assertEquals(1, opens)
    }
}
