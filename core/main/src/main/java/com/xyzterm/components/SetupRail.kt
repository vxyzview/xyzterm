package com.xyzterm.components

import androidx.compose.animation.AnimatedContent
import androidx.compose.animation.animateColorAsState
import androidx.compose.animation.core.Spring
import androidx.compose.animation.core.spring
import androidx.compose.animation.fadeIn
import androidx.compose.animation.fadeOut
import androidx.compose.animation.togetherWith
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.Check
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import com.xyzterm.resources.strings

/**
 * Expressive step pills for the setup flow: one pill per step, completed steps fill with a check, the current step is
 * filled tonal, upcoming steps stay quiet. The step label stays small so the content owns the screen.
 */
@Composable
fun SetupProgressLine(
    step: Int,
    modifier: Modifier = Modifier,
    steps: Int = 3,
) {
    val label = stringResource(strings.setup_step, step)
    val scheme = MaterialTheme.colorScheme
    Column(
        modifier = modifier.fillMaxWidth().clearAndSetSemantics { contentDescription = label },
        verticalArrangement = Arrangement.spacedBy(10.dp),
    ) {
        Row(modifier = Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            repeat(steps) { index ->
                val state =
                    when {
                        index < step - 1 -> StepPillState.Done
                        index == step - 1 -> StepPillState.Current
                        else -> StepPillState.Upcoming
                    }
                val container by
                    animateColorAsState(
                        targetValue =
                            when (state) {
                                StepPillState.Done -> scheme.primary
                                StepPillState.Current -> scheme.secondaryContainer
                                StepPillState.Upcoming -> scheme.surfaceContainerHighest
                            },
                        animationSpec = spring(dampingRatio = 0.8f, stiffness = Spring.StiffnessMediumLow),
                        label = "setupPillColor",
                    )
                val contentColor by
                    animateColorAsState(
                        targetValue =
                            when (state) {
                                StepPillState.Done -> scheme.onPrimary
                                StepPillState.Current -> scheme.onSecondaryContainer
                                StepPillState.Upcoming -> scheme.onSurfaceVariant
                            },
                        animationSpec = spring(dampingRatio = 0.8f, stiffness = Spring.StiffnessMediumLow),
                        label = "setupPillContent",
                    )
                Box(
                    modifier =
                        Modifier.weight(1f)
                            .height(38.dp)
                            .clip(CircleShape)
                            .background(container)
                            .border(
                                width = 1.dp,
                                color = scheme.outlineVariant.copy(alpha = 0.4f),
                                shape = CircleShape,
                            ),
                    contentAlignment = Alignment.Center,
                ) {
                    AnimatedContent(
                        targetState = state,
                        transitionSpec = { fadeIn() togetherWith fadeOut() },
                        label = "setupPillContent$index",
                    ) { pillState ->
                        if (pillState == StepPillState.Done) {
                            Icon(
                                imageVector = Icons.Default.Check,
                                contentDescription = null,
                                modifier = Modifier.size(18.dp),
                                tint = contentColor,
                            )
                        } else {
                            Text(
                                text = "${index + 1}",
                                style = MaterialTheme.typography.labelLarge,
                                fontWeight = FontWeight.ExtraBold,
                                color = contentColor,
                            )
                        }
                    }
                }
            }
        }
        Text(
            text = label,
            style = MaterialTheme.typography.labelMedium,
            fontWeight = FontWeight.SemiBold,
            color = MaterialTheme.colorScheme.onSurfaceVariant,
        )
    }
}

private enum class StepPillState {
    Done,
    Current,
    Upcoming,
}
