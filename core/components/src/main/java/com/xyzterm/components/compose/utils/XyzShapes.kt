package com.xyzterm.components.compose.utils

import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.ExperimentalMaterial3ExpressiveApi
import androidx.compose.material3.MaterialShapes
import androidx.compose.material3.toShape
import androidx.compose.runtime.Composable
import androidx.compose.ui.graphics.RectangleShape
import androidx.compose.ui.graphics.Shape
import androidx.compose.ui.unit.dp

/**
 * The structural shape scale for xyzterm.
 *
 * Material 3 Expressive favors large, soft, rounded surfaces. Every shape keeps the same radius on the left and right
 * so edge-to-edge containers never expose a gap.
 */
object XyzShapes {
    /** Standard card. */
    val Card: Shape = RoundedCornerShape(24.dp)

    /** Compact card used inside cards, dialogs and dense rows. */
    val CardSmall: Shape = RoundedCornerShape(18.dp)

    /** Leading icon tile. */
    val IconTile: Shape = RoundedCornerShape(18.dp)

    /** Bottom sheet: only the top edge is rounded. */
    val Sheet: Shape = RoundedCornerShape(topStart = 28.dp, topEnd = 28.dp)

    /** Floating dialog surface. */
    val Dialog: Shape = RoundedCornerShape(28.dp)

    /** Search and text-entry surfaces. */
    val Field: Shape = RoundedCornerShape(28.dp)

    /** Edge-to-edge navigation drawer: square corners so it never leaves gaps at the screen edge. */
    val Sidebar: Shape = RectangleShape

    /** Capsule for chips, session dots, progress tracks and active indicators. */
    val Pill: Shape = RoundedCornerShape(percent = 50)

    /** Material 3 Expressive cookie shape for leading icons and hero tiles. */
    @OptIn(ExperimentalMaterial3ExpressiveApi::class)
    @Composable
    fun cookieShape(): Shape = MaterialShapes.Cookie9Sided.toShape()

    /** Larger cookie shape for empty-state and success heroes. */
    @OptIn(ExperimentalMaterial3ExpressiveApi::class)
    @Composable
    fun heroShape(): Shape = MaterialShapes.Cookie12Sided.toShape()
}
