package com.xyzterm.terminal.blood

/** Selection bounding box in window coordinates, used to anchor the floating action toolbar. */
data class TerminalSelectionState(
    val left: Float,
    val top: Float,
    val right: Float,
    val bottom: Float,
)
