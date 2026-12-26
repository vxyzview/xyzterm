package com.xyzterm.file

import java.io.File

fun File.child(fileName: String): File {
    return File(this, fileName)
}

/**
 * True when [fileName] is a single path segment: not empty, not `.` or `..`, and contains no slash or backslash. Guards
 * callers that build paths from untrusted names.
 */
fun isSafeFileName(fileName: String): Boolean =
    fileName.isNotEmpty() && fileName != "." && fileName != ".." && !fileName.contains('/') && !fileName.contains('\\')

fun File.createFileIfNot(): File {
    if (parentFile?.exists()?.not() == true) {
        parentFile!!.mkdirs()
    }
    if (exists().not()) {
        createNewFile()
    }
    return this
}

fun File.createDirIfNot(): File {
    if (exists().not()) {
        mkdirs()
    }
    return this
}

/**
 * Deletes this file or directory without following symlinks: a symlink is unlinked, never descended into, so deleting a
 * shortcut cannot destroy its target's contents. Returns false when anything could not be deleted.
 */
fun File.deleteSafely(): Boolean {
    if (java.nio.file.Files.isSymbolicLink(toPath()) || !isDirectory) return delete()
    return listFiles()?.all { it.deleteSafely() } != false && delete()
}
