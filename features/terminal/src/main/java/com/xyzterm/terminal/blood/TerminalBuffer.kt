package com.xyzterm.terminal.blood

/**
 * Text-oriented screen/scrollback adapter used by search, copy-all and URL tapping.
 *
 * External row 0 is the first viewport row; negative rows address scrollback above it.
 */
class TerminalBuffer(private val emulator: TerminalEmulator) {
    fun getActiveTranscriptRows(): Int = emulator.scrollbackLength.coerceAtMost(Int.MAX_VALUE.toLong()).toInt()

    fun getActiveRows(): Int = emulator.rows

    fun getTranscriptText(): String {
        val out = StringBuilder()
        val scrollback = getActiveTranscriptRows()
        for (row in 0 until scrollback) {
            out.append(emulator.scrollbackRowText(row)).append('\n')
        }
        for (row in 0 until emulator.rows) {
            out.append(emulator.rowText(row)).append('\n')
        }
        return out.toString()
    }

    fun getWordAtLocation(col: Int, row: Int): String {
        if (row !in 0 until emulator.rows) return ""
        val line = emulator.rowText(row)
        if (col !in line.indices) return ""
        var start = col
        while (start > 0 && !line[start - 1].isWhitespace()) start--
        var end = col
        while (end < line.length && !line[end].isWhitespace()) end++
        return line.substring(start, end)
    }

    /**
     * Text between inclusive external coordinates. Follows the inclusive end column/row convention used by
     * [com.xyzterm.terminal.fullScrollbackBounds].
     */
    fun getSelectedText(startCol: Int, startRow: Int, endCol: Int, endRow: Int): String {
        if (startRow > endRow) return ""
        val scrollback = getActiveTranscriptRows()
        val out = StringBuilder()
        for (row in startRow..endRow) {
            val line =
                when {
                    row < 0 -> {
                        val sbRow = scrollback + row
                        if (sbRow in 0 until scrollback) emulator.scrollbackRowText(sbRow) else ""
                    }
                    row < emulator.rows -> emulator.rowText(row)
                    else -> ""
                }
            if (line.isEmpty()) {
                if (row != endRow) out.append('\n')
                continue
            }
            val from = if (row == startRow) startCol.coerceIn(0, line.length) else 0
            val to = if (row == endRow) (endCol + 1).coerceIn(0, line.length) else line.length
            if (from < to) out.append(line, from, to)
            if (row != endRow) out.append('\n')
        }
        return out.toString()
    }
}
