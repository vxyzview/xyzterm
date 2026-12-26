package com.xyzterm.file

import android.app.Activity
import android.content.Intent
import android.net.Uri
import androidx.activity.ComponentActivity
import androidx.activity.result.ActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.lifecycle.lifecycleScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext

class FileManager(private val activity: ComponentActivity) {

    // Generic activity result handler
    private val activityResultLauncher =
        activity.registerForActivityResult(ActivityResultContracts.StartActivityForResult()) { result ->
            activityResultCallback?.invoke(result)
            activityResultCallback = null
        }
    private var activityResultCallback: ((ActivityResult) -> Unit)? = null

    private fun launchActivityForResult(intent: Intent, callback: (ActivityResult) -> Unit) {
        activityResultCallback = callback
        activityResultLauncher.launch(intent)
    }

    fun requestOpenFile(mimeType: String = "*/*", callback: (Uri?) -> Unit) {
        Intent(Intent.ACTION_OPEN_DOCUMENT).apply {
            addCategory(Intent.CATEGORY_OPENABLE)
            type = mimeType
            launchActivityForResult(this) { result ->
                if (result.resultCode == Activity.RESULT_OK) {
                    callback(result.data?.data)
                } else {
                    callback(null)
                }
            }
        }
    }

    fun createNewFile(mimeType: String, title: String, callback: (FileObject?) -> Unit = {}) {
        launchActivityForResult(
            Intent(Intent.ACTION_CREATE_DOCUMENT).apply {
                type = mimeType
                putExtra(Intent.EXTRA_TITLE, title)
            },
        ) { result ->
            if (result.resultCode == Activity.RESULT_OK) {
                this.activity.lifecycleScope.launch(Dispatchers.IO) {
                    val uri = result.data?.data

                    val fileObject = uri?.toFileObject(expectedIsFile = true)
                    withContext(Dispatchers.Main) { callback(fileObject) }
                }
            } else {
                callback(null)
            }
        }
    }
}
