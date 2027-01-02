package com.xyzterm.terminal

/** End column and row are inclusive. */
internal fun fullScrollbackBounds(
    transcriptRows: Int,
    columns: Int,
    screenRows: Int,
): IntArray = intArrayOf(0, -transcriptRows, columns - 1, screenRows - 1)
