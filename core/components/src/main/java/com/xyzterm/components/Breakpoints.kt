package com.xyzterm.components

import androidx.compose.ui.unit.dp

/** Single source of truth for the window sizes where the app changes layout. */
object Breakpoints {
    val ExpandedWidth = 840.dp
    val PermanentDrawerWidth = 1080.dp

    /** Preference content stops growing here; on tablets it is centered instead of stretched edge to edge. */
    val ContentMaxWidth = 760.dp
}
