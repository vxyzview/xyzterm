package com.xyzterm.components

import androidx.compose.animation.core.Spring
import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.animation.core.spring
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import com.xyzterm.resources.strings

/**
 * Minimal step progress for the setup flow: one thin segment per step. Finished steps fill fully, the current one is
 * half-filled, upcoming ones stay quiet. The step label stays small so the content owns the screen.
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
        verticalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        Row(modifier = Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(6.dp)) {
            repeat(steps) { index ->
                val fraction by
                    animateFloatAsState(
                        targetValue =
                            when {
                                index < step - 1 -> 1f
                                index == step - 1 -> 0.55f
                                else -> 0.15f
                            },
                        animationSpec = spring(dampingRatio = 0.8f, stiffness = Spring.StiffnessMediumLow),
                        label = "setupProgress$index",
                    )
                Box(
                    modifier =
                        Modifier.weight(1f)
                            .height(4.dp)
                            .clip(CircleShape)
                            .background(scheme.surfaceContainerHighest),
                ) {
                    Box(
                        modifier =
                            Modifier.fillMaxWidth(fraction)
                                .fillMaxHeight()
                                .clip(CircleShape)
                                .background(if (index < step - 1) scheme.primary else scheme.secondary),
                    )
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
