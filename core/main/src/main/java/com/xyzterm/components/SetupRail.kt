package com.xyzterm.components

import androidx.compose.runtime.Composable
import androidx.compose.ui.Modifier

/** Three-step pill progress dots used by every setup screen. */
@Composable
fun SetupProgressLine(
    step: Int,
    modifier: Modifier = Modifier,
    steps: Int = 3,
) {
    OnboardingProgressDots(step = step, modifier = modifier, steps = steps)
}
