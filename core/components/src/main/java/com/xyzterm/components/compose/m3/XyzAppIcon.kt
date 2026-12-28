package com.xyzterm.components.compose.m3

import androidx.compose.foundation.Canvas
import androidx.compose.runtime.Composable
import androidx.compose.ui.Modifier
import androidx.compose.ui.geometry.CornerRadius
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.Path
import androidx.compose.ui.graphics.StrokeCap
import androidx.compose.ui.graphics.StrokeJoin
import androidx.compose.ui.graphics.drawscope.Stroke

/**
 * The xyzterm app icon from the design boards: a 108x108 rounded plate (#1A1816, rx 30) carrying the tan terminal
 * prompt (#D4AB88, 11 dp round stroke). Shared by the About hero so it matches the launcher icon exactly.
 */
@Composable
fun XyzAppIcon(modifier: Modifier = Modifier) {
    Canvas(modifier = modifier) {
        val side = size.minDimension
        val scale = side / 108f
        val left = (size.width - side) / 2f
        val top = (size.height - side) / 2f
        val ink = Color(0xFFD4AB88)
        drawRoundRect(
            color = Color(0xFF1A1816),
            topLeft = Offset(left, top),
            size = Size(side, side),
            cornerRadius = CornerRadius(30f * scale, 30f * scale),
        )
        val chevron =
            Path().apply {
                moveTo(left + 34f * scale, top + 38f * scale)
                lineTo(left + 49f * scale, top + 54f * scale)
                lineTo(left + 34f * scale, top + 70f * scale)
            }
        drawPath(
            path = chevron,
            color = ink,
            style = Stroke(width = 11f * scale, cap = StrokeCap.Round, join = StrokeJoin.Round),
        )
        drawLine(
            color = ink,
            start = Offset(left + 59f * scale, top + 70f * scale),
            end = Offset(left + 76f * scale, top + 70f * scale),
            strokeWidth = 11f * scale,
            cap = StrokeCap.Round,
        )
    }
}
