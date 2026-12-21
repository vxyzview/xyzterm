package com.xyzterm

import android.content.ComponentName
import android.content.Context
import android.content.pm.PackageManager
import android.content.res.AssetFileDescriptor
import android.database.Cursor
import android.database.MatrixCursor
import android.graphics.Point
import android.os.CancellationSignal
import android.os.ParcelFileDescriptor
import android.provider.DocumentsContract
import android.provider.DocumentsProvider
import android.util.Log
import android.webkit.MimeTypeMap
import com.xyzterm.file.deleteSafely
import com.xyzterm.file.sandboxHomeDir
import com.xyzterm.resources.getString
import com.xyzterm.resources.strings
import com.xyzterm.settings.Settings
import java.io.File
import java.io.FileNotFoundException
import java.io.IOException
import java.util.Collections
import java.util.LinkedList
import java.util.Locale

/**
 * True when [candidate] is [root] itself or a descendant of it, after resolving links. The separator boundary keeps a
 * sibling prefix (homeXYZ) out; anything unreadable answers false (fail closed).
 */
internal fun isContained(root: File, candidate: File): Boolean = runCatching {
    val rootPath = root.canonicalPath
    val candidatePath = candidate.canonicalPath
    candidatePath == rootPath || candidatePath.startsWith("$rootPath${File.separator}")
}
    .getOrDefault(false)

class DocumentProvider : DocumentsProvider() {
    override fun queryRoots(projection: Array<String>?): Cursor {
        val result = MatrixCursor(projection ?: DEFAULT_ROOT_PROJECTION)
        // The component starts disabled, but a documents connection can be
        // bound before the setting is applied (or survive its disable): the
        // setting is the authority, not the component state.
        if (!Settings.expose_home_dir) return result
        val BASE_DIR = sandboxHomeDir(context!!)

        val applicationName = strings.app_name.getString()

        val row = result.newRow()
        row.add(DocumentsContract.Root.COLUMN_ROOT_ID, getDocIdForFile(BASE_DIR))
        row.add(DocumentsContract.Root.COLUMN_DOCUMENT_ID, getDocIdForFile(BASE_DIR))
        row.add(DocumentsContract.Root.COLUMN_SUMMARY, null)
        row.add(
            DocumentsContract.Root.COLUMN_FLAGS,
            DocumentsContract.Root.FLAG_SUPPORTS_CREATE or
                DocumentsContract.Root.FLAG_SUPPORTS_SEARCH or
                DocumentsContract.Root.FLAG_SUPPORTS_IS_CHILD,
        )
        row.add(DocumentsContract.Root.COLUMN_TITLE, applicationName)
        row.add(DocumentsContract.Root.COLUMN_MIME_TYPES, ALL_MIME_TYPES)
        row.add(DocumentsContract.Root.COLUMN_AVAILABLE_BYTES, BASE_DIR.freeSpace)
        row.add(DocumentsContract.Root.COLUMN_ICON, R.mipmap.ic_launcher)
        return result
    }

    @Throws(FileNotFoundException::class)
    override fun queryDocument(documentId: String, projection: Array<String>?): Cursor {
        val result = MatrixCursor(projection ?: DEFAULT_DOCUMENT_PROJECTION)
        includeFile(result, documentId, null)
        return result
    }

    @Throws(FileNotFoundException::class)
    override fun queryChildDocuments(
        parentDocumentId: String,
        projection: Array<String>?,
        sortOrder: String?, // Changed from non-nullable to nullable
    ): Cursor {
        val result = MatrixCursor(projection ?: DEFAULT_DOCUMENT_PROJECTION)
        val parent = getFileForDocId(parentDocumentId)
        val files = parent.listFiles()
        if (files != null) {
            for (file in files) {
                includeFile(result, null, file)
            }
        } else {
            Log.e("DocumentsProvider", "Unable to list files in $parentDocumentId")
        }
        return result
    }

    @Throws(FileNotFoundException::class)
    override fun openDocument(documentId: String, mode: String, signal: CancellationSignal?): ParcelFileDescriptor {
        val file = getFileForDocId(documentId)
        val accessMode = ParcelFileDescriptor.parseMode(mode)
        return ParcelFileDescriptor.open(file, accessMode)
    }

    @Throws(FileNotFoundException::class)
    override fun openDocumentThumbnail(
        documentId: String,
        sizeHint: Point,
        signal: CancellationSignal,
    ): AssetFileDescriptor {
        val file = getFileForDocId(documentId)
        val pfd = ParcelFileDescriptor.open(file, ParcelFileDescriptor.MODE_READ_ONLY)
        return AssetFileDescriptor(pfd, 0, file.length())
    }

    override fun onCreate(): Boolean {
        return true
    }

    @Throws(FileNotFoundException::class)
    override fun createDocument(parentDocumentId: String, mimeType: String, displayName: String): String {
        // ponytail: reject path components (incl. "."/"..") so a name with no
        // separator but a ".." segment can't resolve outside sandboxHomeDir.
        if (displayName.contains("/") || displayName.contains("\\") || displayName == "." || displayName == "..") {
            throw FileNotFoundException("Invalid display name: $displayName")
        }
        val parent = getFileForDocId(parentDocumentId)
        var newFile = File(parent, displayName)
        var noConflictId = 2
        while (newFile.exists()) {
            newFile = File(parent, displayName + " (" + noConflictId++ + ")")
        }
        // ponytail: re-verify containment after building the target — a crafted
        // combined name could still escape; mirror getFileForDocId's check.
        if (!isContained(sandboxHomeDir(), newFile)) {
            throw FileNotFoundException("Invalid display name: $displayName")
        }
        try {
            val succeeded =
                if (DocumentsContract.Document.MIME_TYPE_DIR == mimeType) {
                    newFile.mkdir()
                } else {
                    newFile.createNewFile()
                }
            if (!succeeded) {
                throw FileNotFoundException("Failed to create document with id " + newFile.absolutePath)
            }
        } catch (e: IOException) {
            throw FileNotFoundException("Failed to create document with id " + newFile.absolutePath)
        }
        return getDocIdForFile(newFile)
    }

    @Throws(FileNotFoundException::class)
    override fun deleteDocument(documentId: String) {
        val file = getFileForDocId(documentId)
        // The home root is the whole user data set; deleting it must not be possible by accident.
        if (isHomeRoot(file)) throw FileNotFoundException("Refusing to delete the home root: $documentId")
        // deleteSafely() so a symlinked folder loses only the link, never the target's contents.
        if (!file.deleteSafely()) {
            throw FileNotFoundException("Failed to delete document with id $documentId")
        }
    }

    @Throws(FileNotFoundException::class)
    override fun getDocumentType(documentId: String): String {
        val file = getFileForDocId(documentId)
        return getMimeType(file)
    }

    @Throws(FileNotFoundException::class)
    override fun querySearchDocuments(rootId: String, query: String, projection: Array<String>?): Cursor {
        val result = MatrixCursor(projection ?: DEFAULT_DOCUMENT_PROJECTION)
        val parent = getFileForDocId(rootId)

        // This example implementation searches file names for the query and doesn't rank search
        // results, so we can stop as soon as we find a sufficient number of matches.  Other
        // implementations might rank results and use other data about files, rather than the file
        // name, to produce a match.
        val pending = LinkedList<File>()
        pending.add(parent)
        val home = sandboxHomeDir().canonicalPath
        // A symlink loop inside $HOME would otherwise re-list the same directory forever.
        val visited = HashSet<String>()
        val normalizedQuery = query.lowercase(Locale.getDefault())

        val MAX_SEARCH_RESULTS = 50
        while (!pending.isEmpty() && result.count < MAX_SEARCH_RESULTS) {
            val file = pending.removeFirst()
            // Avoid directories outside the $HOME directory linked with symlinks (to avoid e.g. search
            // through the whole SD card). The root itself canonicalizes to exactly $HOME.
            val canonical =
                try {
                    file.canonicalPath
                } catch (e: IOException) {
                    // Fail closed: on canonicalization error, skip rather than search outside $HOME.
                    continue
                }
            if (canonical != home && !canonical.startsWith("$home${File.separator}")) continue
            if (file.isDirectory) {
                if (visited.add(canonical)) file.listFiles()?.let { Collections.addAll(pending, *it) }
            } else {
                if (file.name.lowercase(Locale.getDefault()).contains(normalizedQuery)) {
                    includeFile(result, null, file)
                }
            }
        }

        return result
    }

    override fun isChildDocument(parentDocumentId: String, documentId: String): Boolean {
        if (!Settings.expose_home_dir) return false
        return runCatching {
                val home = sandboxHomeDir()
                val parent = File(parentDocumentId)
                val child = File(documentId)
                // ponytail: canonical containment, not naive string prefix (a name like
                // "homeX" would have matched the old prefix check), and never outside home:
                // ids are forgeable paths, so probing /data or symlink targets must answer false.
                isContained(home, parent) &&
                    isContained(home, child) &&
                    child.canonicalPath != parent.canonicalPath &&
                    isContained(parent, child)
            }
            .getOrDefault(false)
    }

    /**
     * Add a representation of a file to a cursor.
     *
     * @param result the cursor to modify
     * @param docId the document ID representing the desired file (may be null if given file)
     * @param file the File object representing the desired file (may be null if given docID)
     */
    @Throws(FileNotFoundException::class)
    private fun includeFile(result: MatrixCursor, docId: String?, file: File?) {
        var docId = docId
        var file = file
        if (docId == null) {
            docId = getDocIdForFile(file!!)
        } else {
            file = getFileForDocId(docId)
        }

        var flags = 0
        if (file.isDirectory) {
            if (file.canWrite()) flags = flags or DocumentsContract.Document.FLAG_DIR_SUPPORTS_CREATE
        } else if (file.canWrite()) {
            flags = flags or DocumentsContract.Document.FLAG_SUPPORTS_WRITE
        }
        // The home root itself is not a user document: offering delete/rename on it would let a
        // client wipe or strand the whole home with one call (see deleteDocument/renameDocument).
        if (!isHomeRoot(file) && file.parentFile?.canWrite() == true) {
            flags = flags or DocumentsContract.Document.FLAG_SUPPORTS_DELETE
            flags = flags or DocumentsContract.Document.FLAG_SUPPORTS_RENAME
        }

        val displayName = file.name
        val mimeType = getMimeType(file)
        if (mimeType.startsWith("image/")) flags = flags or DocumentsContract.Document.FLAG_SUPPORTS_THUMBNAIL

        val columns = result.columnNames
        val row = result.newRow()
        val values =
            listOf(
                DocumentsContract.Document.COLUMN_DOCUMENT_ID to docId,
                DocumentsContract.Document.COLUMN_DISPLAY_NAME to displayName,
                DocumentsContract.Document.COLUMN_SIZE to file.length(),
                DocumentsContract.Document.COLUMN_MIME_TYPE to mimeType,
                DocumentsContract.Document.COLUMN_LAST_MODIFIED to file.lastModified(),
                DocumentsContract.Document.COLUMN_FLAGS to flags,
                DocumentsContract.Document.COLUMN_ICON to R.mipmap.ic_launcher,
            )
        for ((name, value) in values) {
            // MatrixCursor rejects a column outside the caller's projection.
            if (name in columns) row.add(name, value)
        }
    }

    @Throws(FileNotFoundException::class)
    override fun renameDocument(documentId: String, displayName: String): String {
        val file = getFileForDocId(documentId)
        // Renaming the home root would strand every file at local/<new name> while sandboxHomeDir()
        // silently recreates an empty home.
        if (isHomeRoot(file)) throw FileNotFoundException("Refusing to rename the home root: $documentId")
        val parent =
            file.parentFile ?: throw FileNotFoundException("Failed to rename root document with id $documentId")

        if (displayName.isNullOrBlank()) {
            throw FileNotFoundException("Failed to rename document with id $documentId")
        }

        if (displayName == file.name) {
            return documentId
        }

        if (displayName.contains(File.separator) || displayName == "." || displayName == "..") {
            throw FileNotFoundException("Invalid display name for rename: $displayName")
        }

        val target = File(parent, displayName)
        if (target.exists()) {
            throw FileNotFoundException("Target already exists: ${target.absolutePath}")
        }

        if (!file.renameTo(target)) {
            throw FileNotFoundException("Failed to rename document with id $documentId")
        }

        return getDocIdForFile(target)
    }

    companion object {
        fun isDocumentProviderEnabled(context: Context): Boolean {
            val componentName = ComponentName(context, DocumentProvider::class.java)
            val state = context.packageManager.getComponentEnabledSetting(componentName)
            // The manifest declares the provider disabled, so DEFAULT means off.
            return state == PackageManager.COMPONENT_ENABLED_STATE_ENABLED
        }

        fun setDocumentProviderEnabled(context: Context, enabled: Boolean) {
            if (isDocumentProviderEnabled(context) == enabled) {
                return
            }
            val componentName = ComponentName(context, DocumentProvider::class.java)
            val newState =
                if (enabled) PackageManager.COMPONENT_ENABLED_STATE_ENABLED
                else PackageManager.COMPONENT_ENABLED_STATE_DISABLED

            // DONT_KILL_APP: the provider's enabled state is read fresh by the system on the next
            // query, so there is no reason to kill the process (and every running shell with it).
            context.packageManager.setComponentEnabledSetting(
                componentName,
                newState,
                PackageManager.DONT_KILL_APP,
            )
        }

        private const val ALL_MIME_TYPES = "*/*"

        // The default columns to return information about a root if no specific
        // columns are requested in a query.
        private val DEFAULT_ROOT_PROJECTION =
            arrayOf(
                DocumentsContract.Root.COLUMN_ROOT_ID,
                DocumentsContract.Root.COLUMN_MIME_TYPES,
                DocumentsContract.Root.COLUMN_FLAGS,
                DocumentsContract.Root.COLUMN_ICON,
                DocumentsContract.Root.COLUMN_TITLE,
                DocumentsContract.Root.COLUMN_SUMMARY,
                DocumentsContract.Root.COLUMN_DOCUMENT_ID,
                DocumentsContract.Root.COLUMN_AVAILABLE_BYTES,
            )

        // The default columns to return information about a document if no specific
        // columns are requested in a query.
        private val DEFAULT_DOCUMENT_PROJECTION =
            arrayOf(
                DocumentsContract.Document.COLUMN_DOCUMENT_ID,
                DocumentsContract.Document.COLUMN_MIME_TYPE,
                DocumentsContract.Document.COLUMN_DISPLAY_NAME,
                DocumentsContract.Document.COLUMN_LAST_MODIFIED,
                DocumentsContract.Document.COLUMN_FLAGS,
                DocumentsContract.Document.COLUMN_SIZE,
            )

        /**
         * Get the document id given a file. This document id must be consistent across time as other applications may
         * save the ID and use it to reference documents later.
         *
         * The reverse of @{link #getFileForDocId}.
         */
        private fun getDocIdForFile(file: File): String {
            return file.absolutePath
        }

        /** Get the file given a document id (the reverse of [.getDocIdForFile]). */
        @Throws(FileNotFoundException::class)
        private fun getFileForDocId(docId: String): File {
            // Every document operation resolves its id here: one guard covers
            // them all when the user stops exposing the home.
            if (!Settings.expose_home_dir) {
                throw FileNotFoundException("home directory is not exposed")
            }
            val f = File(docId)
            if (!f.exists()) throw FileNotFoundException(f.absolutePath + " not found")
            // ponytail: the doc id is just an absolute path; contain it to the home
            // root so a privileged caller (or an app-built id from untrusted input)
            // cannot read/write/rename/delete outside sandboxHomeDir.
            val home = sandboxHomeDir()
            // ponytail: allow the home root itself but contain every descendant by a
            // separator boundary, so a sibling prefix (homeXYZ) can't pass as inside.
            if (!isContained(home, f)) {
                throw FileNotFoundException(f.absolutePath + " outside home")
            }
            return f
        }

        /** True when [file] resolves to the exposed home root itself, not a document inside it. */
        private fun isHomeRoot(file: File): Boolean = runCatching {
            file.canonicalPath == sandboxHomeDir().canonicalPath
        }
            .getOrDefault(false)

        private fun getMimeType(file: File): String {
            if (file.isDirectory) {
                return DocumentsContract.Document.MIME_TYPE_DIR
            } else {
                val name = file.name
                val lastDot = name.lastIndexOf('.')
                if (lastDot >= 0) {
                    val extension = name.substring(lastDot + 1).lowercase(Locale.getDefault())
                    val mime = MimeTypeMap.getSingleton().getMimeTypeFromExtension(extension)
                    if (mime != null) return mime
                }
                return "application/octet-stream"
            }
        }
    }
}
