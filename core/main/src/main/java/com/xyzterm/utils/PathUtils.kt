package com.xyzterm.utils

import android.content.Context
import android.net.Uri
import android.os.Build
import android.os.Environment
import android.os.storage.StorageManager
import android.provider.DocumentsContract
import java.io.File

object PathUtils {
    private fun primaryStorageRoot(context: Context): File =
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R) {
            context.getSystemService(StorageManager::class.java)?.primaryStorageVolume?.directory
                ?: primaryStorageRootLegacy()
        } else {
            primaryStorageRootLegacy()
        }

    @Suppress("DEPRECATION")
    private fun primaryStorageRootLegacy(): File = Environment.getExternalStorageDirectory()

    fun Uri.toPath(): String {
        // internalConvertUriToPath already returns filesystem paths. Do not
        // rewrite "/document" anywhere in them: a real path like
        // Download/document.pdf would become Download/storage.pdf.
        return internalConvertUriToPath(application!!, this)
    }

    private fun internalConvertUriToPath(context: Context, uri: Uri?): String {
        uri?.let {
            when {
                DocumentsContract.isTreeUri(it) -> {
                    // Handle tree URI
                    val docId = DocumentsContract.getTreeDocumentId(it)
                    return when {
                        docId.startsWith("primary:") -> {
                            // Internal storage
                            "${primaryStorageRoot(context)}/${docId.substringAfter("primary:")}"
                        }

                        else -> {
                            // External storage (SD card)
                            val split = docId.split(":")
                            "/storage/${split[0]}/${split.getOrElse(1) { "" }}"
                        }
                    }
                }

                DocumentsContract.isDocumentUri(context, it) -> {
                    // Handle document URI
                    val docId = DocumentsContract.getDocumentId(it)
                    when {
                        isExternalStorageDocument(it) -> {
                            val split = docId.split(":")
                            val type = split[0]
                            if ("primary".equals(type, ignoreCase = true)) {
                                return "${primaryStorageRoot(context)}/${
                                    split.getOrElse(
                                        1,
                                    ) { "" }
                                }"
                            } else {
                                // Handle SD card
                                return "/storage/$type/${split.getOrElse(1) { "" }}"
                            }
                        }

                        isDownloadsDocument(it) -> {
                            // The document's real location first: a display
                            // name alone can name a different file (a backup
                            // in Download/sub/ vs one in Download/).
                            getDataColumn(context, it, null, null)?.let { path ->
                                return path
                            }
                            // Without it, don't guess by name: the caller falls
                            // back to the SAF wrapper, which reads the picked
                            // document itself.
                            return "${primaryStorageRoot(context)}/${Environment.DIRECTORY_DOWNLOADS}/"
                        }

                        isMediaDocument(it) -> {
                            val split = docId.split(":")
                            val type = split[0]
                            var contentUri: Uri? = null
                            when (type) {
                                "image" -> contentUri = android.provider.MediaStore.Images.Media.EXTERNAL_CONTENT_URI

                                "video" -> contentUri = android.provider.MediaStore.Video.Media.EXTERNAL_CONTENT_URI

                                "audio" -> contentUri = android.provider.MediaStore.Audio.Media.EXTERNAL_CONTENT_URI
                            }
                            val selection = "_id=?"
                            val selectionArgs = arrayOf(split[1])
                            return getDataColumn(context, contentUri, selection, selectionArgs)
                                ?: "/storage/emulated/0/media/"
                        }
                    }
                }

                "content".equals(it.scheme, ignoreCase = true) -> {
                    // Handle content URI
                    return getDataColumn(context, it, null, null) ?: "/storage/emulated/0/"
                }

                "file".equals(it.scheme, ignoreCase = true) -> {
                    // Handle file URI
                    return it.path ?: "/storage/emulated/0/"
                }

                else -> {}
            }
        }
        return "/storage/emulated/0/"
    }

    private fun getDataColumn(context: Context, uri: Uri?, selection: String?, selectionArgs: Array<String>?): String? {
        val column = "_data"
        val projection = arrayOf(column)
        try {
            context.contentResolver.query(uri!!, projection, selection, selectionArgs, null)?.use { cursor ->
                if (cursor.moveToFirst()) {
                    val columnIndex = cursor.getColumnIndexOrThrow(column)
                    return cursor.getString(columnIndex)
                }
            }
        } catch (e: Exception) {
            // Log the exception or handle it as needed
        }
        return null
    }

    private fun isExternalStorageDocument(uri: Uri): Boolean {
        return "com.android.externalstorage.documents" == uri.authority
    }

    private fun isDownloadsDocument(uri: Uri): Boolean {
        return "com.android.providers.downloads.documents" == uri.authority
    }

    private fun isMediaDocument(uri: Uri): Boolean {
        return "com.android.providers.media.documents" == uri.authority
    }
}
