package com.xyzterm.file

import java.io.File
import java.nio.file.Files
import java.nio.file.LinkOption
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.rules.TemporaryFolder

class FileUtilTest {
    @get:Rule val temp = TemporaryFolder()

    @Test
    fun delete_safely_removes_a_tree() {
        val dir = temp.newFolder("tree")
        File(dir, "a/b").mkdirs()
        File(dir, "a/b/file").writeText("x")

        assertTrue(dir.deleteSafely())
        assertFalse(dir.exists())
    }

    @Test
    fun delete_safely_unlinks_a_symlink_instead_of_descending() {
        val target = temp.newFolder("target")
        File(target, "keep").writeText("x")
        val link = File(temp.root, "link")
        Files.createSymbolicLink(link.toPath(), target.toPath())

        assertTrue(link.deleteSafely())
        assertFalse(Files.exists(link.toPath(), LinkOption.NOFOLLOW_LINKS))
        assertTrue(File(target, "keep").exists())
    }

    @Test
    fun delete_safely_leaves_a_linked_directory_inside_the_tree() {
        val dir = temp.newFolder("outer")
        val target = temp.newFolder("inner")
        File(target, "keep").writeText("x")
        Files.createSymbolicLink(File(dir, "shortcut").toPath(), target.toPath())

        assertTrue(dir.deleteSafely())
        assertFalse(dir.exists())
        assertTrue(File(target, "keep").exists())
    }
}
