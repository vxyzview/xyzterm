@file:OptIn(androidx.benchmark.macro.ExperimentalMetricApi::class)

package com.xyzterm.app.macrobenchmark

import androidx.benchmark.macro.CompilationMode
import androidx.benchmark.macro.FrameTimingMetric
import androidx.benchmark.macro.StartupMode
import androidx.benchmark.macro.junit4.MacrobenchmarkRule
import androidx.test.ext.junit.runners.AndroidJUnit4
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith

/**
 * Frame timing while scrolling at the first screen the app lands on. On a device whose rootfs is already
 * installed this exercises terminal output scrolling; on a fresh install it exercises the setup/install
 * screens instead — either way it catches frame-time regressions in the launch path. Pair it with a run on a
 * device that has completed setup for the true terminal-scroll number.
 *
 * Run via the macrobenchmark workflow (emulator) — not locally.
 */
@RunWith(AndroidJUnit4::class)
class SessionScrollBenchmark {
    @get:Rule val benchmarkRule = MacrobenchmarkRule()

    @Test
    fun scrollFirstScreen() =
        benchmarkRule.measureRepeated(
            packageName = "com.xyzterm.app",
            metrics = listOf(FrameTimingMetric()),
            compilationMode = CompilationMode.Partial(),
            startupMode = StartupMode.WARM,
            iterations = 5,
            setupBlock = { pressHome() },
        ) {
            startActivityAndWait()
            device.waitForIdle(2_000)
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
