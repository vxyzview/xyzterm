package com.xyzterm.components.compose.utils

import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Outline
import androidx.compose.ui.graphics.Path
import androidx.compose.ui.graphics.Shape
import androidx.compose.ui.unit.Density
import androidx.compose.ui.unit.LayoutDirection
import androidx.compose.ui.unit.dp

/**
 * The structural shape scale for xyzterm, matching the Material 3 Expressive design boards.
 *
 * The foundation scale is XS 8, S 12, M 16, L 24, XL 32. Segmented lists use 24 dp outer corners and 6 dp inner corners
 * with 2 dp gaps: wrap the list in [SegmentOuter] and give every row [ListItem].
 */
object XyzShapes {
    /** Foundation scale. */
    val ExtraSmall: Shape = RoundedCornerShape(8.dp)

    val Small: Shape = RoundedCornerShape(12.dp)
    val Medium: Shape = RoundedCornerShape(16.dp)
    val Large: Shape = RoundedCornerShape(24.dp)
    val ExtraLarge: Shape = RoundedCornerShape(32.dp)

    /** Standard card. */
    val Card: Shape = Large

    /** Compact card used inside cards, dialogs and dense rows. */
    val CardSmall: Shape = Medium

    /** Corner shape a pill/button morphs to while pressed (Material 3 Expressive shape morph). */
    val Pressed: Shape = RoundedCornerShape(12.dp)

    /** One row inside a segmented list: inner corners are 6 dp, the list clips the outer 24 dp corners. */
    val ListItem: Shape = RoundedCornerShape(6.dp)

    /** Clip for a segmented list. The individual rows carry [ListItem] (6 dp), the group clips the outer 24 dp. */
    val SegmentOuter: Shape = RoundedCornerShape(24.dp)

    /** Outer/inner corners for a row at [index] of [count] in a segmented list that is not clipped by a container. */
    fun segmentedItem(index: Int, count: Int): Shape =
        when {
            count <= 1 -> RoundedCornerShape(24.dp)
            index == 0 ->
                RoundedCornerShape(
                    topStart = 24.dp,
                    topEnd = 24.dp,
                    bottomStart = 6.dp,
                    bottomEnd = 6.dp,
                )
            index == count - 1 ->
                RoundedCornerShape(
                    topStart = 6.dp,
                    topEnd = 6.dp,
                    bottomStart = 24.dp,
                    bottomEnd = 24.dp,
                )
            else -> RoundedCornerShape(6.dp)
        }

    /** Bottom sheet: only the top edge is rounded. */
    val Sheet: Shape = RoundedCornerShape(topStart = 28.dp, topEnd = 28.dp)

    /** Floating dialog surface. */
    val Dialog: Shape = RoundedCornerShape(28.dp)

    /** Search and text-entry surfaces. */
    val Field: Shape = RoundedCornerShape(28.dp)

    /** Edge-to-edge navigation drawer: rounded on the inner edge only. */
    val Sidebar: Shape = RoundedCornerShape(topEnd = 28.dp, bottomEnd = 28.dp)

    /** Capsule for chips, session dots, progress tracks and active indicators. */
    val Pill: Shape = RoundedCornerShape(percent = 50)

    /** Material 3 Expressive 9-lobe cookie shape for leading icons and small hero tiles. */
    fun cookieShape(): Shape = CookieShape(eightLobe = true)

    /** Larger 12-lobe cookie shape for empty-state and success heroes. */
    fun heroShape(): Shape = CookieShape(eightLobe = false)
}

/**
 * The board's cookie outline, transcribed as normalized quadratic segments in a 0..1 box.
 *
 * The 8-lobe variant is the board's 40 dp tile path divided by 40; the 12-lobe variant is the 120 dp hero path divided
 * by 120.
 */
private val Cookie9: List<FloatArray> =
    listOf(
            floatArrayOf(13.8f, 3.1f),
            floatArrayOf(20.0f, -3.1f, 26.2f, 3.1f),
            floatArrayOf(34.8f, 2.3f, 35.6f, 11.0f),
            floatArrayOf(42.7f, 16.0f, 37.7f, 23.1f),
            floatArrayOf(40.0f, 31.5f, 31.6f, 33.8f),
            floatArrayOf(27.9f, 41.7f, 20.0f, 38.0f),
            floatArrayOf(12.1f, 41.7f, 8.4f, 33.8f),
            floatArrayOf(0.0f, 31.5f, 2.3f, 23.1f),
            floatArrayOf(-2.7f, 16.0f, 4.4f, 11.0f),
            floatArrayOf(5.2f, 2.3f, 13.8f, 3.1f),
        )
        .map { it.map { v -> v / 40f }.toFloatArray() }

private val Cookie12: List<FloatArray> =
    listOf(
            floatArrayOf(45.7f, 6.7f),
            floatArrayOf(60.0f, -6.7f, 74.3f, 6.7f),
            floatArrayOf(93.3f, 2.3f, 99.0f, 21.0f),
            floatArrayOf(117.7f, 26.7f, 113.3f, 45.7f),
            floatArrayOf(126.7f, 60.0f, 113.3f, 74.3f),
            floatArrayOf(117.7f, 93.3f, 99.0f, 99.0f),
            floatArrayOf(93.3f, 117.7f, 74.3f, 113.3f),
            floatArrayOf(60.0f, 126.7f, 45.7f, 113.3f),
            floatArrayOf(26.7f, 117.7f, 21.0f, 99.0f),
            floatArrayOf(2.3f, 93.3f, 6.7f, 74.3f),
            floatArrayOf(-6.7f, 60.0f, 6.7f, 45.7f),
            floatArrayOf(2.3f, 26.7f, 21.0f, 21.0f),
            floatArrayOf(26.7f, 2.3f, 45.7f, 6.7f),
        )
        .map { it.map { v -> v / 120f }.toFloatArray() }

private class CookieShape(private val eightLobe: Boolean) : Shape {
    override fun createOutline(
        size: Size,
        layoutDirection: LayoutDirection,
        density: Density,
    ): Outline {
        val points = if (eightLobe) Cookie9 else Cookie12
        val path = Path()
        val w = size.width
        val h = size.height
        val start = points.first()
        path.moveTo(start[0] * w, start[1] * h)
        points.drop(1).forEach { quad ->
            path.quadraticTo(quad[0] * w, quad[1] * h, quad[2] * w, quad[3] * h)
        }
        path.close()
        return Outline.Generic(path)
    }
}
