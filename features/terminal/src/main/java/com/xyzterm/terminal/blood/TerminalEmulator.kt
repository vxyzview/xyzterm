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
class TerminalEmulator(rows: Int = 24, cols: Int = 80) : AutoCloseable {
    companion object {
        const val TERMINAL_TRANSCRIPT_ROWS_MIN = 100
        const val TERMINAL_TRANSCRIPT_ROWS_MAX = 50000
        const val DEFAULT_TERMINAL_TRANSCRIPT_ROWS = 2000
        const val TERMINAL_CURSOR_STYLE_BLOCK = 0
        const val TERMINAL_CURSOR_STYLE_UNDERLINE = 1
        const val TERMINAL_CURSOR_STYLE_BAR = 2
        const val DEFAULT_TERMINAL_CURSOR_STYLE = 0
    }

    private var handle: Long = BloodTerminalNative.nativeCreate(rows, cols)

    init {
        check(handle != 0L) { "Could not create the Blood terminal engine" }
    }

    @get:Synchronized
    val abiVersion: Int
        get() = BloodTerminalNative.nativeAbiVersion()

    @get:Synchronized
    val rows: Int
        get() = BloodTerminalNative.nativeRows(requireHandle())

    @get:Synchronized
    val cols: Int
        get() = BloodTerminalNative.nativeCols(requireHandle())

    val mRows: Int
        get() = rows

    val mColumns: Int
        get() = cols

    @get:Synchronized
    val cursorRow: Int
        get() = BloodTerminalNative.nativeCursorRow(requireHandle())

    @get:Synchronized
    val cursorCol: Int
        get() = BloodTerminalNative.nativeCursorCol(requireHandle())

    @get:Synchronized
    val cursorVisible: Boolean
        get() = BloodTerminalNative.nativeCursorVisible(requireHandle()) != 0

    @get:Synchronized
    val isAltScreen: Boolean
        get() = BloodTerminalNative.nativeIsAltScreen(requireHandle()) != 0

    @get:Synchronized
    val scrollbackLength: Long
        get() = BloodTerminalNative.nativeScrollbackLen(requireHandle())

    @get:Synchronized
    val title: String
        get() = BloodTerminalNative.nativeTitle(requireHandle())

    @Synchronized
    fun feed(bytes: ByteArray) {
        if (bytes.isNotEmpty()) {
            BloodTerminalNative.nativeFeed(requireHandle(), bytes)
        }
    }

    fun feed(text: String) {
        feed(text.toByteArray(Charsets.UTF_8))
    }

    @Synchronized
    fun resize(rows: Int, cols: Int) {
        if (rows > 0 && cols > 0) {
            BloodTerminalNative.nativeResize(requireHandle(), rows, cols)
        }
    }

    @Synchronized
    fun reset() {
        BloodTerminalNative.nativeReset(requireHandle())
    }

    @Synchronized
    fun clearScrollback() {
        BloodTerminalNative.nativeClearScrollback(requireHandle())
    }

    @Synchronized
    fun rowText(row: Int): String {
        if (row < 0) return ""
        return BloodTerminalNative.nativeRowText(requireHandle(), row)
    }

    @Synchronized
    fun scrollbackRowText(row: Int): String {
        if (row < 0) return ""
        return BloodTerminalNative.nativeScrollbackRowText(requireHandle(), row)
    }

    @Synchronized fun takeBell(): Boolean = BloodTerminalNative.nativeTakeBell(requireHandle()) != 0

    @Synchronized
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

    fun getScreen(): TerminalBuffer = TerminalBuffer(this)

    @Synchronized
    override fun close() {
        val current = handle
        if (current != 0L) {
            handle = 0L
            BloodTerminalNative.nativeDestroy(current)
        }
    }

    private fun requireHandle(): Long {
        val current = handle
        check(current != 0L) { "TerminalEmulator is closed" }
        return current
    }
}
