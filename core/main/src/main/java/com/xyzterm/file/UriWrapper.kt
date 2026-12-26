package com.xyzterm.file

import android.net.Uri
import androidx.core.net.toUri
import androidx.documentfile.provider.DocumentFile
import com.xyzterm.utils.application
import java.io.BufferedReader
import java.io.FileNotFoundException
import java.io.IOException
import java.io.InputStream
import java.io.InputStreamReader
import java.io.OutputStream
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext

class UriWrapper : FileObject {
    private var uri: String
    private val isTree: Boolean

    @Transient private var _file: DocumentFile? = null

    var file: DocumentFile
        get() {
            if (_file == null) {
                _file =
                    uri.toUri().getDocumentFile(isTree)
                        ?: throw IllegalArgumentException("cannot resolve document uri: $uri")
            }
            return _file!!
        }
        set(value) {
            _file = value
        }

    constructor(file: DocumentFile) {
        this.file = file
        this.uri = file.uri.toString()
        isTree = file.isDirectory
    }

    @Throws(IllegalArgumentException::class)
    constructor(
        uri: Uri,
        isTree: Boolean,
    ) : this(uri.getDocumentFile(isTree) ?: throw IllegalArgumentException("cannot resolve document uri: $uri"))

    @Throws(FileNotFoundException::class, SecurityException::class)
    override suspend fun getInputStream(): InputStream =
        withContext(Dispatchers.IO) {
            return@withContext application!!.contentResolver?.openInputStream(file.uri)
                ?: throw IOException("Could not open input stream for: ${file.uri}")
        }

    override suspend fun getOutputStream(append: Boolean): OutputStream =
        withContext(Dispatchers.IO) {
            val mode = if (append) "wa" else "wt"
            return@withContext application!!.contentResolver?.openOutputStream(file.uri, mode)
                ?: throw IOException("Could not open output stream for: ${file.uri}")
        }

    override suspend fun readText(): String =
        withContext(Dispatchers.IO) {
            val stream =
                application!!.contentResolver?.openInputStream(file.uri)
                    ?: throw IOException("Could not open input stream for: ${file.uri}")
            stream.use { inputStream ->
                BufferedReader(InputStreamReader(inputStream)).use { reader -> reader.readText() }
            }
        }

    override fun toString(): String {
        return file.uri.toString()
    }

    companion object {
        fun Uri.getDocumentFile(isTree: Boolean): DocumentFile? {
            return if (isTree) {
                DocumentFile.fromTreeUri(application!!, this)
            } else {
                DocumentFile.fromSingleUri(application!!, this)
            }
        }
    }
}
