package com.xyzterm.components

import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.padding
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Slider
import androidx.compose.material3.SliderState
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
import androidx.compose.ui.Modifier
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import com.xyzterm.components.compose.preferences.base.LocalInPreferenceGroup
import com.xyzterm.components.compose.preferences.base.PreferenceTemplate
import com.xyzterm.components.compose.utils.XyzShapes
import com.xyzterm.components.compose.utils.cardBorder
import kotlin.time.Duration.Companion.milliseconds
import kotlinx.coroutines.Job
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch

@Composable
fun SteppedValueSlider(
    label: String,
    description: String? = null,
    singleLineDescription: Boolean = false,
    enabled: Boolean = true,
    min: Int,
    max: Int,
    default: Int,
    stepSize: Int = 1,
    debounce: Long = 300,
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
        onValueChanged = onValueChanged,
    )

@Composable
fun RoundedValueSlider(
    label: String,
    description: String? = null,
    singleLineDescription: Boolean = false,
    enabled: Boolean = true,
    min: Int,
    max: Int,
    default: Int,
    stepSize: Int,
    debounce: Long = 300,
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
    description: String? = null,
    singleLineDescription: Boolean = false,
    enabled: Boolean = true,
    min: Int,
    max: Int,
    default: Int,
    steps: Int,
    valueMapper: (Float) -> Int,
    debounce: Long = 300,
    onValueChanged: (Int) -> Unit,
) {
    val scope = rememberCoroutineScope()
    var job by remember { mutableStateOf<Job?>(null) }
    var sliderPosition by remember(default) { mutableIntStateOf(default) }
    val valueRange = if (max > min) min.toFloat()..max.toFloat() else min.toFloat()..(min + 1).toFloat()
    val sliderState =
        remember(default, steps, valueRange) {
            SliderState(value = sliderPosition.toFloat(), steps = steps, trackRange = valueRange)
        }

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

    val inGroup = LocalInPreferenceGroup.current
    val content: @Composable () -> Unit = {
        Column {
            PreferenceTemplate(
                title = { Text(fontWeight = FontWeight.Bold, text = label) },
                description = {
                    description?.let {
                        Text(
                            text = it,
                            overflow = TextOverflow.Ellipsis,
                            maxLines = if (singleLineDescription) 1 else Int.MAX_VALUE,
                        )
                    }
                },
                enabled = enabled,
                applyPaddings = false,
                carded = false,
                contentModifier = Modifier.padding(start = 20.dp, top = 16.dp, bottom = 4.dp),
                endWidget = {
                    Surface(
                        modifier = Modifier.padding(start = 12.dp, end = 20.dp),
                        shape = XyzShapes.Pill,
                        color = MaterialTheme.colorScheme.secondaryContainer,
                        contentColor = MaterialTheme.colorScheme.onSecondaryContainer,
                    ) {
                        Text(
                            text = sliderPosition.toString(),
                            modifier = Modifier.padding(horizontal = 14.dp, vertical = 6.dp),
                            style = MaterialTheme.typography.labelLarge,
                            fontWeight = FontWeight.Bold,
                        )
                    }
                },
            )
            Slider(
                state = sliderState,
                onValueChange = {
                    sliderState.value = it
                    sliderPosition = valueMapper(it)

                    job?.cancel()
                    job = scope.launch {
                        delay(debounce.milliseconds)
                        onValueChanged(sliderPosition)
                    }
                },
                enabled = enabled,
                modifier = Modifier.padding(start = 20.dp, end = 20.dp, bottom = 10.dp),
            )
        }
    }

    if (inGroup) {
        content()
    } else {
        Surface(
            modifier = Modifier.padding(horizontal = 16.dp),
            shape = XyzShapes.Card,
            color = MaterialTheme.colorScheme.surfaceContainer,
            border = cardBorder(),
        ) {
            content()
        }
    }
}
