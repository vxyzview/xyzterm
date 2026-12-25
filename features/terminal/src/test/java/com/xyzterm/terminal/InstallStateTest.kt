package com.xyzterm.terminal

import com.xyzterm.activities.terminal.InstallStage
import com.xyzterm.activities.terminal.nextInstallStage
import com.xyzterm.activities.terminal.shouldOpenTerminalDirectly
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class InstallStateTest {
    @Test
    fun already_installed_is_ready() {
        assertEquals(
            InstallStage.Ready,
            nextInstallStage(installed = true, supported = true, failed = false),
        )
    }

    @Test
    fun unsupported_cpu_wins_over_copying() {
        assertEquals(
            InstallStage.UnsupportedCpu,
            nextInstallStage(installed = false, supported = false, failed = false),
        )
    }

    @Test
    fun failure_is_terminal_until_retry_resets_it() {
        assertEquals(
            InstallStage.Failed,
            nextInstallStage(installed = false, supported = true, failed = true),
        )
    }

    @Test
    fun retry_returns_to_copying() {
        assertEquals(
            InstallStage.Copying,
            nextInstallStage(installed = false, supported = true, failed = false),
        )
    }

    @Test
    fun first_frame_is_checking_not_the_install_screen() {
        // Every flag still false because the disk probe has not answered yet.
        assertEquals(
            InstallStage.Checking,
            nextInstallStage(installed = false, supported = true, failed = false, checking = true),
        )
    }

    @Test
    fun probe_answer_leaves_checking() {
        assertEquals(
            InstallStage.Ready,
            nextInstallStage(installed = true, supported = true, failed = false, checking = false),
        )
        assertEquals(
            InstallStage.Copying,
            nextInstallStage(installed = false, supported = true, failed = false, checking = false),
        )
    }

    @Test
    fun failure_and_unsupported_cpu_win_over_checking() {
        assertEquals(InstallStage.Failed, nextInstallStage(false, true, true, checking = true))
        assertEquals(InstallStage.UnsupportedCpu, nextInstallStage(false, false, false, checking = true))
    }

    @Test
    fun returning_user_goes_straight_to_terminal() {
        assertTrue(shouldOpenTerminalDirectly(alreadyInstalled = true, shownSuccess = true))
    }

    @Test
    fun first_install_keeps_success_screen_visible() {
        assertFalse(shouldOpenTerminalDirectly(alreadyInstalled = false, shownSuccess = false))
    }

    @Test
    fun already_installed_without_success_confirmation_shows_success_once() {
        assertFalse(shouldOpenTerminalDirectly(alreadyInstalled = true, shownSuccess = false))
    }

    @Test
    fun stale_success_flag_without_rootfs_still_installs() {
        assertFalse(shouldOpenTerminalDirectly(alreadyInstalled = false, shownSuccess = true))
    }
}
