package com.xyzterm.components.compose.utils

import androidx.compose.foundation.shape.CircleShape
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
 * Material 3 Expressive favors large, soft surfaces and organic MaterialShapes tiles. Every rounded container keeps the
 * same radius on opposing edges so edge-to-edge sheets and drawers never expose a gap.
 */
object XyzShapes {
    /** Standard standalone card. */
    val Card: Shape = RoundedCornerShape(28.dp)

    /** Compact card used inside cards, dialogs and dense rows. */
    val CardSmall: Shape = RoundedCornerShape(20.dp)

    /** Outer surface for a grouped preference list. */
    val Group: Shape = RoundedCornerShape(28.dp)

    /** Bottom sheet: only the top edge is rounded. */
    val Sheet: Shape = RoundedCornerShape(topStart = 32.dp, topEnd = 32.dp)

    /** Floating dialog surface. */
    val Dialog: Shape = RoundedCornerShape(32.dp)

    /** Search and text-entry surfaces. */
    val Field: Shape = RoundedCornerShape(28.dp)

    /** Modal navigation drawer: rounded on the edge that faces the app content. */
    val Drawer: Shape = RoundedCornerShape(topEnd = 32.dp, bottomEnd = 32.dp)

    /** Edge-to-edge permanent navigation drawer: square corners so it never leaves gaps. */
    val Sidebar: Shape = RectangleShape

    /** Capsule for chips, buttons, progress tracks and active indicators. */
    val Pill: Shape = CircleShape

    /** Material 3 Expressive cookie shape for leading icons and compact tiles. */
    @OptIn(ExperimentalMaterial3ExpressiveApi::class)
    @Composable
    fun cookieShape(): Shape = MaterialShapes.Cookie9Sided.toShape()

    /** Badge shape for small status marks and keycaps. */
    @OptIn(ExperimentalMaterial3ExpressiveApi::class)
    @Composable
    fun badgeShape(): Shape = MaterialShapes.Cookie6Sided.toShape()

    /** Larger cookie shape for brand marks, empty states and success heroes. */
    @OptIn(ExperimentalMaterial3ExpressiveApi::class)
    @Composable
    fun heroShape(): Shape = MaterialShapes.Cookie12Sided.toShape()
}
