package com.xyzterm.file

import java.io.File

fun File.child(fileName: String): File {
    return File(this, fileName)
}

/**
 * Like [child], but rejects path-traversal segments (`..`, `/`, `\`, `.`). Guards callers that build paths from
 * untrusted names (e.g. session ids from a BROWSABLE deep link). Throws IllegalArgumentException on a bad segment.
 */
fun isSafeFileName(fileName: String): Boolean =
    fileName.isNotEmpty() && fileName != "." && fileName != ".." && !fileName.contains('/') && !fileName.contains('\\')

fun File.childSafe(fileName: String): File {
    require(isSafeFileName(fileName)) { "invalid path segment: $fileName" }
    return File(this, fileName)
}

fun File.createFileIfNot(): File {
    if (parentFile?.exists()?.not() == true) {
        parentFile!!.mkdirs()
    }
    if (exists().not()) {
        createNewFile()
    }
    return this
}

suspend fun FileObject.createFileIfNot(): FileObject {
    if (getParentFile()?.exists()?.not() == true) {
        getParentFile()!!.mkdirs()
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

suspend fun FileObject.createDirIfNot(): FileObject {
    if (exists().not()) {
        mkdirs()
    }
    return this
}
