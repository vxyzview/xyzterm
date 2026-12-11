package com.xyzterm.terminal

import com.xyzterm.activities.terminal.InstallStage
import com.xyzterm.activities.terminal.nextInstallStage
import org.junit.Assert.assertEquals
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
}
