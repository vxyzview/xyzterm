package com.xyzterm.terminal.blood

/** One literal search match in the Blood VT screen or scrollback. */
data class BloodSearchMatch(
    val row: Long,
    val startCol: Int,
    val endCol: Int,
)

/**
 * Kotlin facade over the Blood `pkg/vt` terminal engine.
 *
 * Each instance boxes one Blood `vt.Terminal` and releases it in [close].
 */
class BloodTerminalEmulator(rows: Int = 24, cols: Int = 80) : AutoCloseable {
    private var handle: Long = BloodTerminalNative.nativeCreate(rows, cols)

    init {
        check(handle != 0L) { "Could not create the Blood terminal engine" }
    }

    val abiVersion: Int
        get() = BloodTerminalNative.nativeAbiVersion()

    val rows: Int
        get() = BloodTerminalNative.nativeRows(requireHandle())

    val cols: Int
        get() = BloodTerminalNative.nativeCols(requireHandle())

    val cursorRow: Int
        get() = BloodTerminalNative.nativeCursorRow(requireHandle())

    val cursorCol: Int
        get() = BloodTerminalNative.nativeCursorCol(requireHandle())

    val cursorVisible: Boolean
        get() = BloodTerminalNative.nativeCursorVisible(requireHandle()) != 0

    val isAltScreen: Boolean
        get() = BloodTerminalNative.nativeIsAltScreen(requireHandle()) != 0

    val scrollbackLength: Long
        get() = BloodTerminalNative.nativeScrollbackLen(requireHandle())

    val title: String
        get() = BloodTerminalNative.nativeTitle(requireHandle())

    fun feed(bytes: ByteArray) {
        if (bytes.isNotEmpty()) {
            BloodTerminalNative.nativeFeed(requireHandle(), bytes)
        }
    }

    fun feed(text: String) {
        feed(text.toByteArray(Charsets.UTF_8))
    }

    fun resize(rows: Int, cols: Int) {
        if (rows > 0 && cols > 0) {
            BloodTerminalNative.nativeResize(requireHandle(), rows, cols)
        }
    }

    fun reset() {
        BloodTerminalNative.nativeReset(requireHandle())
    }

    fun clearScrollback() {
        BloodTerminalNative.nativeClearScrollback(requireHandle())
    }

    fun rowText(row: Int): String {
        if (row < 0) return ""
        return BloodTerminalNative.nativeRowText(requireHandle(), row)
    }

    fun scrollbackRowText(row: Int): String {
        if (row < 0) return ""
        return BloodTerminalNative.nativeScrollbackRowText(requireHandle(), row)
    }

    fun findAll(query: String): List<BloodSearchMatch> {
        if (query.isEmpty()) return emptyList()
        return BloodTerminalNative.nativeFindAll(requireHandle(), query.toByteArray(Charsets.UTF_8))
            .lineSequence()
            .filter { it.isNotBlank() }
            .mapNotNull { line ->
                val parts = line.split(',')
                if (parts.size != 3) return@mapNotNull null
                BloodSearchMatch(
                    row = parts[0].toLongOrNull() ?: return@mapNotNull null,
                    startCol = parts[1].toIntOrNull() ?: return@mapNotNull null,
                    endCol = parts[2].toIntOrNull() ?: return@mapNotNull null,
                )
            }
            .toList()
    }

    override fun close() {
        val current = handle
        if (current != 0L) {
            handle = 0L
            BloodTerminalNative.nativeDestroy(current)
        }
    }

    private fun requireHandle(): Long {
        val current = handle
        check(current != 0L) { "BloodTerminalEmulator is closed" }
        return current
    }
}
