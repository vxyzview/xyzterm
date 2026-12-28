package com.xyzterm.settings.editor

import android.net.Uri
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import com.xyzterm.DefaultScope
import com.xyzterm.components.InfoBlock
import com.xyzterm.components.compose.m3.XyzButton
import com.xyzterm.components.compose.m3.XyzButtonSize
import com.xyzterm.components.compose.m3.XyzIconButton
import com.xyzterm.components.compose.m3.XyzIconTile
import com.xyzterm.components.compose.preferences.base.PreferenceLayout
import com.xyzterm.components.compose.preferences.base.PreferenceTemplate
import com.xyzterm.file.child
import com.xyzterm.file.isSafeFileName
import com.xyzterm.file.sandboxDir
import com.xyzterm.icons.XyzIcons
import com.xyzterm.resources.strings
import com.xyzterm.settings.Settings
import com.xyzterm.theme.currentTerminalColors
import com.xyzterm.theme.terminalColor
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

    val effectivePath = fontPath.ifEmpty { DEFAULT_TERMINAL_FONT_PATH }
    val displayName = effectivePath.substringAfterLast('/')

    PreferenceLayout(
        label = stringResource(strings.manage_terminal_font),
        backArrowVisible = true,
        actions = {
            XyzIconButton(
                icon = XyzIcons.Restore,
                contentDescription = stringResource(strings.reset_all),
                onClick = {
                    if (fontPath.isNotEmpty()) {
                        FontCache.invalidate(fontPath)
                    }
                    Settings.terminal_font_path = ""
                    fontPath = ""
                },
            )
        },
        bottomBar = {
            Box(
                modifier =
                    Modifier.fillMaxWidth()
                        .navigationBarsPadding()
                        .imePadding()
                        .padding(start = 16.dp, end = 16.dp, top = 8.dp, bottom = 24.dp),
            ) {
                XyzButton(
                    text = stringResource(strings.open),
                    icon = XyzIcons.Folder,
                    height = XyzButtonSize.Large,
                    onClick = { filePickerLauncher.launch("font/*") },
                    modifier = Modifier.fillMaxWidth(),
                )
            }
        },
    ) {
        if (etcFontExists) {
            InfoBlock(
                text = stringResource(strings.terminal_font_warning),
                warning = true,
            )
        }

        val palette = currentTerminalColors()
        val previewBackground = MaterialTheme.colorScheme.surface
        val previewAccent = palette.terminalColor("color3", MaterialTheme.colorScheme.primary)
        val previewForeground = palette.terminalColor("foreground", MaterialTheme.colorScheme.onSurface)
        val previewSecondary = palette.terminalColor("color4", MaterialTheme.colorScheme.secondary)
        Column(
            modifier =
                Modifier.fillMaxWidth()
                    .padding(start = 12.dp, end = 12.dp, top = 12.dp)
                    .clip(RoundedCornerShape(40.dp))
                    .background(previewBackground)
                    .border(1.dp, MaterialTheme.colorScheme.outlineVariant, RoundedCornerShape(40.dp))
                    .padding(horizontal = 20.dp, vertical = 24.dp),
            verticalArrangement = Arrangement.spacedBy(14.dp),
        ) {
            val previewFamily = previewTypeface?.let { FontFamily(it) }
            Text(
                text = "Aa",
                fontFamily = previewFamily,
                fontSize = 44.sp,
                lineHeight = 48.sp,
                fontWeight = FontWeight.SemiBold,
                color = previewAccent,
            )
            Text(
                text = "AaBbCc 0123",
                fontFamily = previewFamily,
                fontSize = 18.sp,
                lineHeight = 26.sp,
                color = previewForeground,
            )
            Text(
                text = "~$ ls -la | grep xyz",
                fontFamily = previewFamily,
                fontSize = 14.sp,
                lineHeight = 22.sp,
                color = previewSecondary,
            )
        }

        Box(modifier = Modifier.padding(start = 12.dp, end = 12.dp, top = 12.dp)) {
            PreferenceTemplate(
                modifier = Modifier.fillMaxWidth(),
                shape = com.xyzterm.components.compose.utils.XyzShapes.Card,
                containerColor = MaterialTheme.colorScheme.surfaceContainer,
                title = { Text(text = displayName, maxLines = 1) },
                description = {
                    Text(
                        text = effectivePath,
                        fontFamily = FontFamily.Monospace,
                        fontSize = 12.sp,
                        lineHeight = 18.sp,
                    )
                },
                startWidget = {
                    XyzIconTile(
                        icon = XyzIcons.Font,
                        size = 40.dp,
                        iconSize = 20.dp,
                    )
                },
                endWidget = {
                    Icon(
                        imageVector = XyzIcons.Check,
                        contentDescription = null,
                        tint = MaterialTheme.colorScheme.primary,
                        modifier = Modifier.padding(end = 4.dp),
                    )
                },
            )
        }

        Spacer(modifier = Modifier.height(16.dp))
    }
}
