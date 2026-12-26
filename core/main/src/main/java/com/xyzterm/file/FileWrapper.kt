package com.xyzterm.file

import java.io.File
import java.io.FileInputStream
import java.io.FileOutputStream
import java.io.InputStream
import java.io.OutputStream
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext

class FileWrapper(var file: File) : FileObject {
    override suspend fun getInputStream(): InputStream =
        withContext(Dispatchers.IO) {
            return@withContext FileInputStream(file)
        }

    override suspend fun getOutputStream(append: Boolean): OutputStream =
        withContext(Dispatchers.IO) {
            return@withContext if (append) {
                FileOutputStream(file, true)
            } else {
                FileOutputStream(file, false)
            }
        }

    override suspend fun readText(): String =
        withContext(Dispatchers.IO) {
            return@withContext file.readText()
        }
}
