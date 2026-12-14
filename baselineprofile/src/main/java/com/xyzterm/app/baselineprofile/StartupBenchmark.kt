package com.xyzterm.app.baselineprofile

import androidx.benchmark.macro.junit4.BaselineProfileRule
import androidx.test.ext.junit.runners.AndroidJUnit4
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith

/**
 * Baseline profile generator covering cold start AND the first interactions (session attach, output drawing,
 * scrolling), so the profile contains the hot terminal/Compose paths and not just class loading.
 *
 * Run via: ./gradlew :app:generateBaselineProfile
 */
@RunWith(AndroidJUnit4::class)
class StartupBenchmark {
    @get:Rule val baselineRule = BaselineProfileRule()

    @Test
    fun startup() =
        baselineRule.collect(
            packageName = "com.xyzterm.app",
            includeInStartupProfile = true,
        ) {
            pressHome()
            startActivityAndWait()

            // Let the first screen draw its frames. On a fresh emulator install this is the
            // setup/install screens (the rootfs copy runs for a while); on a warm one it is the
            // restored session. Either way the startup path classes get exercised.
            device.waitForIdle(10_000)

            // Exercise the terminal view's scroll/fling path and the redraw that follows.
            val w = device.displayWidth
            val h = device.displayHeight
            repeat(3) {
                device.swipe(w / 2, h * 6 / 10, w / 2, h * 3 / 10, 20)
                device.waitForIdle(1_000)
                device.swipe(w / 2, h * 3 / 10, w / 2, h * 6 / 10, 20)
                device.waitForIdle(1_000)
            }
        }
}
