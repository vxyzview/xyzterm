package com.xyzterm.file

import android.net.Uri
import android.os.Build
import android.os.Environment
import com.xyzterm.utils.PathUtils.toPath
import java.io.File
import java.io.InputStream
import java.io.OutputStream
import java.io.Serializable

/** Minimal file handle used by the settings and backup pickers. */
interface FileObject : Serializable {
    suspend fun getInputStream(): InputStream

    suspend fun getOutputStream(append: Boolean): OutputStream

    suspend fun readText(): String
}

fun Uri.toFileObject(expectedIsFile: Boolean): FileObject {
    // First, try to resolve to a real File (for direct access when possible)
    val file = File(this.toPath())
    // _data is chosen by the provider, not by us: only trust it under public storage.
    // Anything else (in particular this app's own private dirs) goes through the SAF wrapper.
    val publicPath = runCatching { file.canonicalPath.startsWith(PUBLIC_STORAGE) }.getOrDefault(false)

    // On Android 11+, force Uri if we lack full storage access (scoped storage rules)
    if (needsUriFallback() || !publicPath) {
        return UriWrapper(this, !expectedIsFile)
    }

    // If File access works and matches expectations (file vs. dir), use it
    if (file.exists() && file.canRead() && file.canWrite() && expectedIsFile == file.isFile) {
        return FileWrapper(file)
    }

    // Fallback to Uri for safety/compatibility
    return UriWrapper(this, !expectedIsFile)
}

private fun needsUriFallback(): Boolean {
    return Build.VERSION.SDK_INT >= Build.VERSION_CODES.R && !Environment.isExternalStorageManager()
}

/** Where a provider-supplied `_data` path is trusted as a real file. */
private const val PUBLIC_STORAGE = "/storage/"
