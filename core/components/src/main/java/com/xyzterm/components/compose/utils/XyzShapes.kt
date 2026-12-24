package com.xyzterm.components.compose.utils

import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.ui.graphics.Shape
import androidx.compose.ui.unit.dp

/**
 * The structural shape scale for xyzterm.
 *
 * Controls, sheets and dialogs stay soft through `MaterialTheme.shapes`; cards and icon tiles carry the xyzterm
 * signature - a generous squircle with one tightened corner, so a surface reads as a tag rather than a generic rounded
 * rectangle. Keep this small: the shapes are shared by every screen.
 */
object XyzShapes {
    /** Standard card: 28dp squircle with a 10dp top-end corner. */
    val Card: Shape = RoundedCornerShape(topStart = 28.dp, topEnd = 10.dp, bottomEnd = 28.dp, bottomStart = 28.dp)

    /** Compact card used inside cards, dialogs and dense rows. */
    val CardSmall: Shape = RoundedCornerShape(topStart = 22.dp, topEnd = 8.dp, bottomEnd = 22.dp, bottomStart = 22.dp)

    /** Leading icon tile: a small square with one clipped corner. */
    val IconTile: Shape = RoundedCornerShape(topStart = 18.dp, topEnd = 18.dp, bottomEnd = 18.dp, bottomStart = 7.dp)

    /** Bottom sheet: only the top edge is rounded, and generously so. */
    val Sheet: Shape = RoundedCornerShape(topStart = 36.dp, topEnd = 36.dp)

    /** Capsule for chips, session dots, progress tracks and active indicators. */
    val Pill: Shape = RoundedCornerShape(percent = 50)

    /** Extra-key button surface. */
    val Key: Shape = RoundedCornerShape(14.dp)
}
