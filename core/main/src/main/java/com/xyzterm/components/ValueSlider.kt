package com.xyzterm.components

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Shape
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import com.xyzterm.components.compose.m3.XyzSlider
import com.xyzterm.components.compose.m3.rowDescription
import com.xyzterm.components.compose.m3.rowTitle
import com.xyzterm.components.compose.utils.XyzShapes
import kotlin.time.Duration.Companion.milliseconds
import kotlinx.coroutines.Job
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch

@Composable
fun SteppedValueSlider(
    label: String,
    min: Int,
    max: Int,
    default: Int,
    modifier: Modifier = Modifier,
    description: String? = null,
    singleLineDescription: Boolean = false,
    enabled: Boolean = true,
    stepSize: Int = 1,
    debounce: Long = 300,
    shape: Shape = XyzShapes.Card,
    onValueChanged: (Int) -> Unit,
) =
    ValueSliderImpl(
        label = label,
        description = description,
        singleLineDescription = singleLineDescription,
        enabled = enabled,
        min = min,
        max = max,
        default = default,
        steps = ((max - min) / stepSize).coerceAtLeast(1) - 1,
        valueMapper = { it.toInt() },
        debounce = debounce,
        shape = shape,
        modifier = modifier,
        onValueChanged = onValueChanged,
    )

@Composable
fun RoundedValueSlider(
    label: String,
    min: Int,
    max: Int,
    default: Int,
    stepSize: Int,
    modifier: Modifier = Modifier,
    description: String? = null,
    singleLineDescription: Boolean = false,
    enabled: Boolean = true,
    debounce: Long = 300,
    shape: Shape = XyzShapes.Card,
    onValueChanged: (Int) -> Unit,
) {
    val sliderMin = roundedSliderMin(min)

    ValueSliderImpl(
        label = label,
        description = description,
        singleLineDescription = singleLineDescription,
        enabled = enabled,
        min = sliderMin,
        max = max,
        default = default.coerceIn(min, max),
        steps = ((max - sliderMin) / stepSize).coerceAtLeast(1) - 1,
        valueMapper = { value -> value.toInt().coerceAtLeast(min) },
        debounce = debounce,
        shape = shape,
        modifier = modifier,
        onValueChanged = onValueChanged,
    )
}

private fun roundedSliderMin(min: Int): Int {
    if (min <= 0) return 0

    var magnitude = 1
    while (magnitude <= min / 10) {
        magnitude *= 10
    }

    val rounded = (min / magnitude) * magnitude
    return rounded
}

@Composable
private fun ValueSliderImpl(
    label: String,
    min: Int,
    max: Int,
    default: Int,
    steps: Int,
    valueMapper: (Float) -> Int,
    modifier: Modifier = Modifier,
    description: String? = null,
    singleLineDescription: Boolean = false,
    enabled: Boolean = true,
    debounce: Long = 300,
    shape: Shape = XyzShapes.Card,
    onValueChanged: (Int) -> Unit,
) {
    val scope = rememberCoroutineScope()
    var job by remember { mutableStateOf<Job?>(null) }
    var sliderPosition by remember(default) { mutableIntStateOf(default) }
    val valueRange = if (max > min) min.toFloat()..max.toFloat() else min.toFloat()..(min + 1).toFloat()

    // Flush pending debounced writes when leaving the screen, otherwise the
    // last drag is silently dropped. Nothing is written when the slider was
    // never changed.
    DisposableEffect(Unit) {
        onDispose {
            val pending = job?.isActive == true
            job?.cancel()
            if (pending) onValueChanged(sliderPosition)
        }
    }

    Surface(
        modifier = modifier.fillMaxWidth(),
        shape = shape,
        color = MaterialTheme.colorScheme.surfaceContainer,
    ) {
        Column(
            modifier = Modifier.fillMaxWidth().padding(16.dp),
            verticalArrangement = Arrangement.spacedBy(8.dp),
        ) {
            Row(
                modifier = Modifier.fillMaxWidth(),
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(12.dp),
            ) {
                Column(modifier = Modifier.weight(1f)) {
                    Text(
                        text = label,
                        style = MaterialTheme.typography.rowTitle,
                        color = MaterialTheme.colorScheme.onSurface,
                    )
                    if (description != null) {
                        Text(
                            text = description,
                            style = MaterialTheme.typography.rowDescription,
                            color = MaterialTheme.colorScheme.onSurfaceVariant,
                            maxLines = if (singleLineDescription) 1 else Int.MAX_VALUE,
                            overflow = TextOverflow.Ellipsis,
                        )
                    }
                }
                Surface(
                    modifier = Modifier.widthIn(min = 44.dp).height(30.dp),
                    shape = RoundedCornerShape(15.dp),
                    color = MaterialTheme.colorScheme.primaryContainer,
                    contentColor = MaterialTheme.colorScheme.onPrimaryContainer,
                ) {
                    Box(contentAlignment = Alignment.Center) {
                        Text(
                            text = sliderPosition.toString(),
                            fontSize = 14.sp,
                            fontWeight = FontWeight.ExtraBold,
                            modifier = Modifier.padding(horizontal = 10.dp),
                        )
                    }
                }
            }

            XyzSlider(
                value = sliderPosition.toFloat(),
                valueRange = valueRange,
                steps = steps,
                contentDescription = "$label $sliderPosition",
                onValueChange = { value ->
                    if (!enabled) return@XyzSlider
                    val mapped = valueMapper(value)
                    sliderPosition = mapped
                    job?.cancel()
                    job = scope.launch {
                        delay(debounce.milliseconds)
                        onValueChanged(sliderPosition)
                    }
                },
            )
        }
    }
}
