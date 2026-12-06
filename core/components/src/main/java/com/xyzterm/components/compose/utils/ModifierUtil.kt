package com.xyzterm.components.compose.utils

import androidx.compose.animation.core.Spring
import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.animation.core.spring
import androidx.compose.foundation.gestures.awaitEachGesture
import androidx.compose.foundation.gestures.awaitFirstDown
import androidx.compose.foundation.gestures.waitForUpOrCancellation
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.composed
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.input.pointer.PointerEventPass
import androidx.compose.ui.input.pointer.pointerInput
import kotlin.time.Duration.Companion.milliseconds
import kotlinx.coroutines.coroutineScope
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch

inline fun Modifier.addIf(condition: Boolean, crossinline factory: Modifier.() -> Modifier): Modifier =
    if (condition) factory() else this

inline fun <T> Modifier.addIfNotNull(value: T?, crossinline factory: Modifier.(T) -> Modifier): Modifier =
    if (value != null) factory(value) else this

/**
 * Expressive press feedback: the element springs down slightly while pressed. Self-contained, so it composes with any
 * clickable underneath: it observes the pointer in the Initial pass and never consumes, leaving the click to the child.
 */
@Composable
fun Modifier.pressScale(pressedScale: Float = 0.97f): Modifier {
    var pressed by remember { mutableStateOf(false) }
    val scale by
        animateFloatAsState(
            targetValue = if (pressed) pressedScale else 1f,
            animationSpec =
                spring(
                    dampingRatio = Spring.DampingRatioMediumBouncy,
                    stiffness = Spring.StiffnessMediumLow,
                ),
            label = "pressScale",
        )
    return this
        .pointerInput(Unit) {
            awaitEachGesture {
                awaitFirstDown(requireUnconsumed = false, pass = PointerEventPass.Initial)
                pressed = true
                waitForUpOrCancellation(pass = PointerEventPass.Initial)
                pressed = false
            }
        }
        .graphicsLayer {
            scaleX = scale
            scaleY = scale
        }
}

fun Modifier.holdable(
    enabled: Boolean = true,
    repeatOnHold: Boolean = false,
    onLongClick: () -> Boolean,
    onClick: () -> Unit = {},
    initialDelayMillis: Long = 500L,
    repeatDelayMillis: Long = 50L,
): Modifier = composed {
    val currentOnClick by rememberUpdatedState(onClick)
    val currentOnLongClick by rememberUpdatedState(onLongClick)

    pointerInput(enabled, repeatOnHold) {
        if (!enabled) return@pointerInput
        coroutineScope {
            awaitEachGesture {
                awaitFirstDown(requireUnconsumed = false)
                var held = true
                var longClickTriggered = false
                var repeated = false

                val job = launch {
                    delay(initialDelayMillis.milliseconds)

                    if (held) {
                        longClickTriggered = currentOnLongClick()

                        if (repeatOnHold) {
                            repeated = true
                            while (held) {
                                currentOnClick()
                                delay(repeatDelayMillis.milliseconds)
                            }
                        }
                    }
                }

                val up = waitForUpOrCancellation(pass = PointerEventPass.Initial)
                held = false
                job.cancel()

                if (up != null && !longClickTriggered && !repeated) {
                    currentOnClick()
                }
            }
        }
    }
}
