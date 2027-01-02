package com.xyzterm.terminal

import kotlinx.coroutines.runBlocking
import org.junit.Assert.assertEquals
import org.junit.Test

class ScrollbackSearchTest {
    private val transcript = "first\nsecond MATCH\nthird\nmatch again\n"

    @Test
    fun `matching rows are relative to the active screen`() {
        // Two active rows: transcript line 0 is external row -2.
        assertEquals(listOf(-1, 1), findScrollbackMatches(transcript, 2, "match"))
    }

    @Test
    fun `the search is case-insensitive`() {
        assertEquals(listOf(-1, 1), findScrollbackMatches(transcript, 2, "MaTcH"))
    }

    @Test
    fun `no match is an empty list`() {
        assertEquals(emptyList<Int>(), findScrollbackMatches(transcript, 2, "zzz"))
    }

    @Test
    fun `the cancellable scan finds the same matches`() = runBlocking {
        assertEquals(listOf(-1, 1), findScrollbackMatchesCancellable(transcript, 2, "match"))
    }
}
