package com.xyzterm.components.compose.m3

import androidx.compose.foundation.background
import androidx.compose.foundation.gestures.awaitEachGesture
import androidx.compose.foundation.gestures.awaitFirstDown
import androidx.compose.foundation.gestures.drag
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.MaterialTheme
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.layout.onSizeChanged
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.semantics.ProgressBarRangeInfo
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.progressBarRangeInfo
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.setProgress
import androidx.compose.ui.unit.dp
import kotlin.math.roundToInt

/**
 * The board's blocky slider: a 16 dp active track with an 8 dp start cap, a separate 4x44 dp thumb, and a 16 dp
 * inactive track that ends in a 5 dp dot. Tapping or dragging anywhere on the row updates the value.
 */
@Composable
fun XyzSlider(
    value: Float,
    valueRange: ClosedFloatingPointRange<Float>,
    onValueChange: (Float) -> Unit,
    modifier: Modifier = Modifier,
    steps: Int = 0,
    contentDescription: String? = null,
    activeColor: Color = MaterialTheme.colorScheme.primary,
    inactiveColor: Color = MaterialTheme.colorScheme.secondaryContainer,
) {
    val start = valueRange.start
    val end = valueRange.endInclusive
    val span = (end - start).coerceAtLeast(1e-6f)
    val fraction = ((value - start) / span).coerceIn(0f, 1f)
    var widthPx by remember { mutableIntStateOf(1) }
    val currentOnValueChange by rememberUpdatedState(onValueChange)
    val trackInsetPx = with(LocalDensity.current) { 8.dp.toPx() }

    fun snapValue(raw: Float): Float {
        val snapped =
            if (steps > 0) {
                val step = span / (steps + 1)
                start + ((raw - start) / step).roundToInt().coerceIn(0, steps + 1) * step
            } else {
                raw
            }
        return snapped.coerceIn(start, end)
    }

    fun valueAt(x: Float): Float {
        val usableWidth = (widthPx - 2f * trackInsetPx).coerceAtLeast(1f)
        val rawFraction = ((x - trackInsetPx) / usableWidth).coerceIn(0f, 1f)
        return snapValue(start + rawFraction * span)
    }

    Row(
        modifier =
            modifier
                .fillMaxWidth()
                .height(44.dp)
                .onSizeChanged { widthPx = it.width.coerceAtLeast(1) }
                .pointerInput(start, end, steps) {
                    awaitEachGesture {
                        val down = awaitFirstDown()
                        currentOnValueChange(valueAt(down.position.x))
                        drag(down.id) { change ->
                            currentOnValueChange(valueAt(change.position.x))
                            change.consume()
                        }
                    }
                }
                .semantics {
                    if (contentDescription != null) this.contentDescription = contentDescription
                    progressBarRangeInfo = ProgressBarRangeInfo(value, valueRange, steps)
                    setProgress { raw ->
                        currentOnValueChange(snapValue(raw))
                        true
                    }
                },
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Box(
            modifier =
                Modifier.weight(fraction.coerceAtLeast(0.0001f))
                    .height(16.dp)
                    .clip(
                        RoundedCornerShape(
                            topStart = 8.dp,
                            bottomStart = 8.dp,
                            topEnd = 3.dp,
                            bottomEnd = 3.dp,
                        ),
                    )
                    .background(activeColor),
        )
        Spacer(modifier = Modifier.width(6.dp))
        Box(
            modifier = Modifier.width(4.dp).height(44.dp).background(activeColor, RoundedCornerShape(2.dp)),
        )
        Spacer(modifier = Modifier.width(6.dp))
        Box(
            modifier =
                Modifier.weight((1f - fraction).coerceAtLeast(0.0001f))
                    .height(16.dp)
                    .clip(
                        RoundedCornerShape(
                            topStart = 3.dp,
                            bottomStart = 3.dp,
                            topEnd = 8.dp,
                            bottomEnd = 8.dp,
                        ),
                    )
                    .background(inactiveColor)
                    .padding(end = 5.dp),
            contentAlignment = Alignment.CenterEnd,
        ) {
            Box(
                modifier = Modifier.width(5.dp).height(5.dp).background(activeColor, RoundedCornerShape(3.dp)),
            )
        }
    }
}
