package com.xyzterm.terminal.blood

/**
 * JNI declarations implemented by the Blood package under `features/terminal/blood`.
 *
 * The native library is built as `libxyzterm_blood.so` for `arm64-v8a`.
 */
internal object BloodTerminalNative {
    init {
        System.loadLibrary("xyzterm_blood")
    }

    external fun nativeAbiVersion(): Int

    external fun nativeCreate(rows: Int, cols: Int): Long

    external fun nativeDestroy(handle: Long)

    external fun nativeFeed(handle: Long, data: ByteArray)

    external fun nativeResize(handle: Long, rows: Int, cols: Int)

    external fun nativeReset(handle: Long)

    external fun nativeClearScrollback(handle: Long)

    external fun nativeRowText(handle: Long, row: Int): String

    external fun nativeScrollbackRowText(handle: Long, row: Int): String

    external fun nativeTitle(handle: Long): String

    external fun nativeRows(handle: Long): Int

    external fun nativeCols(handle: Long): Int

    external fun nativeCursorRow(handle: Long): Int

    external fun nativeCursorCol(handle: Long): Int

    external fun nativeCursorVisible(handle: Long): Int

    external fun nativeIsAltScreen(handle: Long): Int

    external fun nativeScrollbackLen(handle: Long): Long

    external fun nativeTakeBell(handle: Long): Int

    external fun nativeFindAll(handle: Long, query: ByteArray): String
}
