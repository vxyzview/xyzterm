package com.xyzterm.settings.editor

import android.net.Uri
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.padding
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.outlined.Warning
import androidx.compose.material3.Button
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.unit.dp
import com.xyzterm.DefaultScope
import com.xyzterm.components.InfoBlock
import com.xyzterm.components.ResetButton
import com.xyzterm.components.compose.preferences.base.LocalIsExpandedScreen
import com.xyzterm.components.compose.preferences.base.PreferenceScaffold
import com.xyzterm.file.child
import com.xyzterm.file.isSafeFileName
import com.xyzterm.file.sandboxDir
import com.xyzterm.resources.strings
import com.xyzterm.settings.Settings
import com.xyzterm.utils.DEFAULT_TERMINAL_FONT_PATH
import com.xyzterm.utils.FontCache
import com.xyzterm.utils.toast
import java.io.File
import java.io.FileOutputStream
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext

@Composable
fun TerminalFontScreen() {
    val context = LocalContext.current
    val etcFontExists = sandboxDir().child("etc/font.ttf").exists()
    var fontPath by remember { mutableStateOf(Settings.terminal_font_path) }

    // Preview the effective font: the custom pick if set, else the bundled default.
    val previewTypeface =
        remember(fontPath) {
            if (fontPath.isNotEmpty()) {
                FontCache.getTypeface(context, fontPath, Settings.is_terminal_font_asset)
                    ?: FontCache.getTypeface(context, DEFAULT_TERMINAL_FONT_PATH, true)
            } else {
                FontCache.getTypeface(context, DEFAULT_TERMINAL_FONT_PATH, true)
            }
        }

    val filePickerLauncher =
        rememberLauncherForActivityResult(
            contract = ActivityResultContracts.GetContent(),
            onResult = { uri: Uri? ->
                if (uri != null) {
                    // Font files can be multi-MB: copy off the main thread.
                    DefaultScope.launch(Dispatchers.IO) {
                        runCatching {
                            var fileName = "terminal-font.ttf"

                            context.contentResolver.query(uri, null, null, null, null)?.use { cursor ->
                                if (cursor.moveToFirst()) {
                                    val nameIndex = cursor.getColumnIndex(android.provider.OpenableColumns.DISPLAY_NAME)
                                    if (nameIndex != -1) {
                                        fileName = cursor.getString(nameIndex)
                                    }
                                }
                            }

                            // DISPLAY_NAME comes from the picked provider: a name like
                            // "../../local/bin/sandbox" would write outside fonts/.
                            val safeName = fileName.takeIf { isSafeFileName(it) } ?: "terminal-font.ttf"
                            val destinationFile = File(context.filesDir, "fonts/$safeName")
                            destinationFile.parentFile?.mkdirs()
                            // A re-picked font often lands on the same path — drop the
                            // stale cache entry or the preview keeps the old glyphs.
                            FontCache.invalidate(destinationFile.absolutePath)
                            if (destinationFile.exists().not()) {
                                destinationFile.createNewFile()
                            }
                            context.contentResolver.openInputStream(uri).use { inputStream ->
                                FileOutputStream(destinationFile).use { outputStream ->
                                    inputStream?.copyTo(outputStream)
                                }
                            }

                            Settings.terminal_font_path = destinationFile.absolutePath
                            Settings.is_terminal_font_asset = false
                            // Parse the TTF here; the preview's remember() runs on Main.
                            FontCache.loadFont(context, destinationFile.absolutePath, false)
                            withContext(Dispatchers.Main) { fontPath = destinationFile.absolutePath }
                        }
                            .onFailure {
                                it.printStackTrace()
                                toast(strings.failed)
                            }
                    }
                }
            },
        )

    PreferenceScaffold(
        label = stringResource(strings.manage_terminal_font),
        isExpandedScreen = LocalIsExpandedScreen.current,
        actions = {
            // Only way back to the bundled default once a custom font is set.
            ResetButton {
                if (fontPath.isNotEmpty()) {
                    FontCache.invalidate(fontPath)
                }
                Settings.terminal_font_path = ""
                fontPath = ""
            }
        },
    ) { paddingValues ->
        Column(modifier = Modifier.fillMaxSize().padding(paddingValues)) {
            if (etcFontExists) {
                InfoBlock(
                    icon = { Icon(Icons.Outlined.Warning, contentDescription = null) },
                    text = stringResource(strings.terminal_font_warning),
                    warning = true,
                )
            }

            Text(
                text = stringResource(strings.font_preview),
                fontFamily = previewTypeface?.let { FontFamily(it) },
                style = MaterialTheme.typography.titleLarge,
                modifier = Modifier.padding(16.dp),
            )

            Row(modifier = Modifier.padding(16.dp), verticalAlignment = Alignment.CenterVertically) {
                Button(onClick = { filePickerLauncher.launch("font/*") }) { Text(stringResource(strings.open)) }
            }

            Text(
                text = fontPath.ifEmpty { DEFAULT_TERMINAL_FONT_PATH },
                style = MaterialTheme.typography.bodyMedium,
                modifier = Modifier.padding(horizontal = 16.dp),
            )
        }
    }
}
