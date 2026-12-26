package com.xyzterm.resources

import org.junit.Assert.assertEquals
import org.junit.Test

class FillPlaceholdersTest {
    @Test
    fun formats_exit_code() {
        assertEquals(
            "Session ended (exit code 7)",
            "Session ended (exit code %1\$d)".fillPlaceholders(7),
        )
    }

    @Test
    fun formats_signal() {
        assertEquals(
            "Session ended (signal 9)",
            "Session ended (signal %1\$d)".fillPlaceholders(9),
        )
    }

    @Test
    fun formats_multiple_args() {
        assertEquals(
            "Page 2 of 5",
            "Page %1\$d of %2\$d".fillPlaceholders(2, 5),
        )
    }
}
