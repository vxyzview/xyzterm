package com.xyzterm.components

import androidx.compose.animation.animateColorAsState
import androidx.compose.animation.animateContentSize
import androidx.compose.animation.core.Spring
import androidx.compose.animation.core.spring
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.Check
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import com.xyzterm.resources.strings

/**
 * Three expressive steps. The current step expands into a labeled pill; finished steps become tonal checkmarks and
 * upcoming ones stay quiet. Width changes animate, so moving forward feels like one shape morphing into the next.
 */
@Composable
fun SetupStepRail(
    step: Int,
    modifier: Modifier = Modifier,
    vertical: Boolean = false,
) {
    val labels =
        listOf(
            stringResource(strings.setup_terms),
            stringResource(strings.setup_permissions),
            stringResource(strings.setup_install),
        )

    if (vertical) {
        Column(modifier = modifier.fillMaxWidth(), verticalArrangement = Arrangement.spacedBy(8.dp)) {
            Text(
                text = stringResource(strings.setup_step, step),
                style = MaterialTheme.typography.labelLarge,
                color = MaterialTheme.colorScheme.primary,
                modifier = Modifier.padding(bottom = 4.dp),
            )
            labels.forEachIndexed { index, label ->
                val current = index == step - 1
                val done = index < step - 1
                val container by
                    animateColorAsState(
                        targetValue =
                            when {
                                current -> MaterialTheme.colorScheme.primaryContainer
                                done -> MaterialTheme.colorScheme.surfaceContainerHigh
                                else -> MaterialTheme.colorScheme.surfaceContainerLow
                            },
                        animationSpec = spring(stiffness = Spring.StiffnessMediumLow),
                        label = "stepRailContainer",
                    )
                Surface(
                    color = container,
                    shape = MaterialTheme.shapes.extraLarge,
                    modifier = Modifier.fillMaxWidth(),
                ) {
                    Row(
                        modifier = Modifier.padding(horizontal = 12.dp, vertical = 10.dp),
                        verticalAlignment = Alignment.CenterVertically,
                    ) {
                        StepNode(index = index, step = step, size = 26.dp)
                        Spacer(modifier = Modifier.width(12.dp))
                        Text(
                            text = label,
                            style = MaterialTheme.typography.titleSmall,
                            fontWeight = if (current) FontWeight.ExtraBold else FontWeight.Medium,
                            color =
                                when {
                                    current -> MaterialTheme.colorScheme.onPrimaryContainer
                                    done -> MaterialTheme.colorScheme.onSurface
                                    else -> MaterialTheme.colorScheme.onSurfaceVariant
                                },
                        )
                    }
                }
            }
        }
    } else {
        Column(modifier = modifier.fillMaxWidth()) {
            Row(
                modifier = Modifier.fillMaxWidth().animateContentSize(),
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(8.dp),
            ) {
                labels.forEachIndexed { index, label ->
                    val current = index == step - 1
                    if (current) {
                        Surface(
                            shape = MaterialTheme.shapes.extraLarge,
                            color = MaterialTheme.colorScheme.primary,
                            contentColor = MaterialTheme.colorScheme.onPrimary,
                        ) {
                            Row(
                                modifier = Modifier.padding(horizontal = 14.dp, vertical = 8.dp),
                                verticalAlignment = Alignment.CenterVertically,
                                horizontalArrangement = Arrangement.spacedBy(8.dp),
                            ) {
                                Text(
                                    text = "${index + 1}",
                                    style = MaterialTheme.typography.labelLarge,
                                    fontWeight = FontWeight.ExtraBold,
                                )
                                Text(
                                    text = label,
                                    style = MaterialTheme.typography.titleSmall,
                                    fontWeight = FontWeight.ExtraBold,
                                    maxLines = 1,
                                )
                            }
                        }
                    } else {
                        StepNode(index = index, step = step, size = 34.dp)
                    }
                    if (index < labels.lastIndex) {
                        Box(
                            modifier =
                                Modifier.weight(1f)
                                    .height(3.dp)
                                    .clip(MaterialTheme.shapes.extraLarge)
                                    .background(
                                        if (index < step - 1) {
                                            MaterialTheme.colorScheme.primary
                                        } else {
                                            MaterialTheme.colorScheme.surfaceContainerHighest
                                        },
                                    ),
                        )
                    }
                }
            }
        }
    }
}

@Composable
private fun StepNode(
    index: Int,
    step: Int,
    size: androidx.compose.ui.unit.Dp,
) {
    val done = index < step - 1
    val current = index == step - 1
    val background by
        animateColorAsState(
            targetValue =
                when {
                    done -> MaterialTheme.colorScheme.primaryContainer
                    current -> MaterialTheme.colorScheme.primary
                    else -> MaterialTheme.colorScheme.surfaceContainerHighest
                },
            animationSpec = spring(stiffness = Spring.StiffnessMediumLow),
            label = "stepNode",
        )
    val foreground =
        when {
            done -> MaterialTheme.colorScheme.onPrimaryContainer
            current -> MaterialTheme.colorScheme.onPrimary
            else -> MaterialTheme.colorScheme.onSurfaceVariant
        }

    Box(
        modifier = Modifier.size(size).clip(MaterialTheme.shapes.extraLarge).background(background),
        contentAlignment = Alignment.Center,
    ) {
        if (done) {
            Icon(
                imageVector = Icons.Default.Check,
                contentDescription = null,
                modifier = Modifier.size(size * 0.55f),
                tint = foreground,
            )
        } else {
            Text(
                text = "${index + 1}",
                style = MaterialTheme.typography.labelLarge,
                fontWeight = FontWeight.ExtraBold,
                color = foreground,
            )
        }
    }
}
