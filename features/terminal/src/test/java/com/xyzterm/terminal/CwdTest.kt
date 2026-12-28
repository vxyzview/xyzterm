package com.xyzterm.terminal

import java.nio.file.Files
import java.nio.file.Path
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

    @Test
    fun `guest paths map through sandbox home and local roots`() {
        withTempLayout { alias, sandbox, home, local ->
            assertEquals(
                "/usr/bin",
                guestCwdPath(
                    hostPath = alias.resolve("sandbox/usr/bin").toString(),
                    sandboxRootPath = sandbox.toString(),
                    homePath = home.toString(),
                    localPath = local.toString(),
                ),
            )
            assertEquals(
                "/home/projects",
                guestCwdPath(
                    hostPath = alias.resolve("home/projects").toString(),
                    sandboxRootPath = sandbox.toString(),
                    homePath = home.toString(),
                    localPath = local.toString(),
                ),
            )
            assertEquals(
                "/",
                guestCwdPath(
                    hostPath = alias.toString(),
                    sandboxRootPath = sandbox.toString(),
                    homePath = home.toString(),
                    localPath = local.toString(),
                ),
            )
        }
    }

    @Test
    fun `unmapped host paths are returned unchanged`() {
        withTempLayout { _, sandbox, home, local ->
            assertEquals(
                "/data/data/com.example/not-a-bind",
                guestCwdPath(
                    hostPath = "/data/data/com.example/not-a-bind",
                    sandboxRootPath = sandbox.toString(),
                    homePath = home.toString(),
                    localPath = local.toString(),
                ),
            )
        }
    }

    private fun withTempLayout(block: (alias: Path, sandbox: Path, home: Path, local: Path) -> Unit) {
        val root = Files.createTempDirectory("xyzterm-cwd")
        try {
            val local = root.resolve("local")
            val sandbox = local.resolve("sandbox")
            val home = local.resolve("home")
            Files.createDirectories(sandbox.resolve("usr/bin"))
            Files.createDirectories(home.resolve("projects"))
            val alias = root.resolve("alias")
            Files.createSymbolicLink(alias, local)
            block(alias, sandbox, home, local)
        } finally {
            root.toFile().deleteRecursively()
        }
    }
}
