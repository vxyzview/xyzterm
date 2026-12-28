@file:OptIn(androidx.compose.material3.ExperimentalMaterial3Api::class)

package com.xyzterm.components.compose.m3

import androidx.compose.animation.core.Spring
import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.animation.core.spring
import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.interaction.collectIsPressedAsState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.LocalContentColor
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Surface
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.remember
import androidx.compose.ui.Modifier
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.Outline
import androidx.compose.ui.graphics.Shape
import androidx.compose.ui.unit.Density
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.LayoutDirection
import androidx.compose.ui.unit.dp
import com.xyzterm.components.compose.utils.XyzShapes

/**
 * Clickable Surface with the Material 3 Expressive press shape morph: while pressed, rounded surfaces spring from
 * [shape] toward [pressedShape] (12 dp by default), then settle back when released.
 */
@Composable
fun XyzPressableSurface(
    onClick: () -> Unit,
    modifier: Modifier = Modifier,
    enabled: Boolean = true,
    shape: Shape = XyzShapes.Pill,
    pressedShape: Shape = XyzShapes.Pressed,
    color: Color = MaterialTheme.colorScheme.surfaceContainer,
    contentColor: Color = LocalContentColor.current,
    tonalElevation: Dp = 0.dp,
    shadowElevation: Dp = 0.dp,
    border: BorderStroke? = null,
    content: @Composable () -> Unit,
) {
    val interactionSource = remember { MutableInteractionSource() }
    val pressed by interactionSource.collectIsPressedAsState()
    val progress by
        animateFloatAsState(
            targetValue = if (pressed && enabled) 1f else 0f,
            animationSpec =
                spring(
                    dampingRatio = Spring.DampingRatioNoBouncy,
                    stiffness = Spring.StiffnessMedium,
                ),
            label = "pressShapeMorph",
        )
    val animatedShape =
        remember(shape, pressedShape, progress) {
            if (shape is RoundedCornerShape && pressedShape is RoundedCornerShape) {
                MorphShape(shape, pressedShape, progress)
            } else if (progress > 0.5f) {
                pressedShape
            } else {
                shape
            }
        }

    Surface(
        onClick = onClick,
        modifier = modifier,
        enabled = enabled,
        shape = animatedShape,
        color = color,
        contentColor = contentColor,
        tonalElevation = tonalElevation,
        shadowElevation = shadowElevation,
        border = border,
        interactionSource = interactionSource,
        content = content,
    )
}

/** Interpolates two rounded outlines through [Outline.Rounded] so custom Surface shapes morph smoothly. */
private class MorphShape(
    private val from: Shape,
    private val to: Shape,
    private val progress: Float,
) : Shape {
    override fun createOutline(
        size: Size,
        layoutDirection: LayoutDirection,
        density: Density,
    ): Outline {
        val start = from.createOutline(size, layoutDirection, density)
        val end = to.createOutline(size, layoutDirection, density)
        if (start is Outline.Rounded && end is Outline.Rounded) {
            return Outline.Rounded(
                androidx.compose.ui.geometry.lerp(start.roundRect, end.roundRect, progress),
            )
        }
        return if (progress >= 0.5f) end else start
    }
}
