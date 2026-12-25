package com.xyzterm.components.compose.utils

import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.ui.graphics.Shape
import androidx.compose.ui.graphics.RectangleShape
import androidx.compose.ui.unit.dp

/**
 * The structural shape scale for xyzterm.
 *
 * Controls, sheets and dialogs stay restrained through `MaterialTheme.shapes`; cards and icon tiles carry the xyzterm
 * signature - a soft rectangle with one tightened corner. Radii stay small on purpose: over-rounded containers expose
 * the background in their corners and read as holes, especially on edge-to-edge drawers and sheets.
 */
object XyzShapes {
    /** Standard card: 16dp corners with a tight 4dp top-end corner. */
    val Card: Shape = RoundedCornerShape(topStart = 16.dp, topEnd = 4.dp, bottomEnd = 16.dp, bottomStart = 16.dp)

    /** Compact card used inside cards, dialogs and dense rows. */
    val CardSmall: Shape = RoundedCornerShape(topStart = 12.dp, topEnd = 4.dp, bottomEnd = 12.dp, bottomStart = 12.dp)

    /** Leading icon tile: a small square with one clipped corner. */
    val IconTile: Shape = RoundedCornerShape(topStart = 12.dp, topEnd = 12.dp, bottomEnd = 12.dp, bottomStart = 4.dp)

    /** Bottom sheet: only the top edge is rounded. */
    val Sheet: Shape = RoundedCornerShape(topStart = 16.dp, topEnd = 16.dp)

    /** Floating dialog surface. */
    val Dialog: Shape = RoundedCornerShape(20.dp)

    /** Search and text-entry surfaces. */
    val Field: Shape = RoundedCornerShape(16.dp)

    /** Edge-to-edge navigation drawer: square corners so it never leaves gaps at the screen edge. */
    val Sidebar: Shape = RectangleShape

    /** Capsule for chips, session dots, progress tracks and active indicators. */
    val Pill: Shape = RoundedCornerShape(percent = 50)

    /** Extra-key button surface. */
    val Key: Shape = RoundedCornerShape(10.dp)
}
