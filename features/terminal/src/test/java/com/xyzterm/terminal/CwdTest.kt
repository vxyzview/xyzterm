package com.xyzterm.terminal

import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test

class CwdTest {
    private fun cwd(
        start: Int,
        children: Map<Int, List<Int>>,
        cwds: Map<Int, String>,
    ): String? = guestProcessCwd(start, { children[it].orEmpty() }, { cwds[it] })

    @Test
    fun `the deepest single-child chain wins`() {
        assertEquals(
            "/guest/root",
            cwd(
                start = 10,
                children = mapOf(10 to listOf(20), 20 to listOf(30)),
                cwds = mapOf(10 to "/engine", 20 to "/guest", 30 to "/guest/root"),
            ),
        )
    }

    @Test
    fun `a fork stops at the last unambiguous process`() {
        // A shell with two children (background jobs) is ambiguous: its own cwd is the right answer.
        assertEquals(
            "/guest",
            cwd(
                start = 10,
                children = mapOf(10 to listOf(20), 20 to listOf(30, 31)),
                cwds = mapOf(10 to "/engine", 20 to "/guest", 30 to "/a", 31 to "/b"),
            ),
        )
    }

    @Test
    fun `a process with no cwd yields null`() {
        assertNull(cwd(start = 10, children = emptyMap(), cwds = emptyMap()))
    }

    @Test
    fun `the depth is bounded`() {
        // A cycle in a hostile /proc answer must not hang the poll.
        assertEquals(
            "/loop",
            cwd(start = 1, children = mapOf(1 to listOf(2), 2 to listOf(1)), cwds = mapOf(1 to "/loop", 2 to "/loop")),
        )
    }
}
