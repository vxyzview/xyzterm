package com.xyzterm.settings.terminal

import android.content.Intent
import android.net.Uri
import android.text.format.Formatter
import androidx.activity.compose.LocalActivity
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.appcompat.app.AppCompatActivity
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import com.xyzterm.DefaultScope
import com.xyzterm.activities.settings.SettingsActivity
import com.xyzterm.components.InfoBlock
import com.xyzterm.components.SettingsItem
import com.xyzterm.components.SingleInputDialog
import com.xyzterm.components.compose.m3.XyzButton
import com.xyzterm.components.compose.m3.XyzButtonSize
import com.xyzterm.components.compose.m3.XyzIconButton
import com.xyzterm.components.compose.m3.XyzIconTile
import com.xyzterm.components.compose.m3.XyzPressableSurface
import com.xyzterm.components.compose.m3.XyzSegmentedButtons
import com.xyzterm.components.compose.m3.rowDescription
import com.xyzterm.components.compose.m3.rowTitle
import com.xyzterm.components.compose.preferences.base.PreferenceGroup
import com.xyzterm.components.compose.preferences.base.PreferenceLayout
import com.xyzterm.components.compose.utils.XyzShapes
import com.xyzterm.components.compose.utils.pressScale
import com.xyzterm.file.toFileObject
import com.xyzterm.icons.XyzIcons
import com.xyzterm.resources.getFilledString
import com.xyzterm.resources.getString
import com.xyzterm.resources.strings
import com.xyzterm.settings.Settings
import com.xyzterm.terminal.AutoBackupJobService
import com.xyzterm.terminal.AutoBackupPassphrase
import com.xyzterm.terminal.BackupCrypto
import com.xyzterm.terminal.PassphraseState
import com.xyzterm.terminal.SessionService
import com.xyzterm.terminal.TerminalBackup
import com.xyzterm.utils.LoadingPopup
import com.xyzterm.utils.dialogRes
import com.xyzterm.utils.getTempDir
import com.xyzterm.utils.toast
import java.io.File
import java.io.FileOutputStream
import java.text.DateFormat
import java.util.Date
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.NonCancellable
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext

/** Single home for the terminal backup settings: create, export, restore and auto-backup. */
@Composable
fun TerminalBackupsScreen() {
    val context = LocalContext.current
    val activity = LocalActivity.current as? AppCompatActivity

    // Bumped after every create/delete/restore to re-list the backup directory.
    var refreshTrigger by remember { mutableIntStateOf(0) }
    var backups by remember { mutableStateOf(emptyList<File>()) }
    var pendingEncrypted by remember { mutableStateOf<File?>(null) }
    var passphrase by remember { mutableStateOf("") }

    var exportPassphrase by remember { mutableStateOf<String?>(null) }
    var pendingRestoreFile by remember { mutableStateOf<File?>(null) }
    var restorePassphrase by remember { mutableStateOf("") }
    var autoBackupPhrase by remember { mutableStateOf("") }
    var showAutoBackupPhrase by remember { mutableStateOf(false) }

    LaunchedEffect(refreshTrigger) {
        backups =
            withContext(Dispatchers.IO) {
                TerminalBackup.backupDir()
                    .listFiles { f ->
                        f.name.startsWith("terminal-backup-") &&
                            (f.name.endsWith(".tar.gz") || f.name.endsWith(".tar.gz.enc"))
                    }
                    ?.sortedByDescending { it.name }
                    .orEmpty()
            }
    }

    fun closeSessionsForBackup(onClosed: () -> Unit = {}, onCancelled: () -> Unit = {}) {
        val service = SessionService.instance
        if (service == null || !service.hasActiveWork()) {
            onClosed()
            return
        }
        dialogRes(
            activity = activity,
            title = strings.close_sessions.getString(),
            msg = strings.close_sessions_for_backup_msg.getString(),
            okRes = strings.close_sessions,
            icon = XyzIcons.Terminal,
            onCancel = { onCancelled() },
            onOk = {
                service.closeAllSessionsForBackup()
                refreshTrigger++
                onClosed()
            },
        )
    }

    fun withSessionsClosed(onReady: () -> Unit) {
        if (SessionService.instance?.hasActiveWork() == true) {
            closeSessionsForBackup(onReady)
        } else {
            onReady()
        }
    }

    fun launchExportUnlocked(passphrase: String) {
        (activity as? SettingsActivity)?.fileManager?.let { fileManager ->
            fileManager.createNewFile(
                mimeType = "application/octet-stream",
                title = if (passphrase.isEmpty()) "terminal-backup.tar.gz" else "terminal-backup.tar.gz.enc",
            ) { fileObject ->
                DefaultScope.launch(Dispatchers.IO) {
                    if (fileObject == null) return@launch
                    val targetFile = File.createTempFile("terminal-backup-", ".tar.gz", getTempDir())
                    val encryptedFile = File.createTempFile("terminal-backup-", ".tar.gz.enc", getTempDir())
                    val loading = LoadingPopup(activity, null)
                    withContext(Dispatchers.Main) { runCatching { loading.show() } }

                    try {
                        val ok = TerminalBackup.create(targetFile)
                        val toCopy =
                            if (!ok) {
                                null
                            } else if (passphrase.isEmpty()) {
                                targetFile
                            } else {
                                runCatching {
                                    BackupCrypto.encrypt(targetFile, encryptedFile, passphrase)
                                    encryptedFile
                                }
                                    .onFailure { it.printStackTrace() }
                                    .getOrNull()
                            }
                        var copied = false
                        if (toCopy != null) {
                            copied =
                                runCatching {
                                    toCopy.inputStream().use { input ->
                                        fileObject.getOutputStream(false).use { output -> input.copyTo(output) }
                                    }
                                }
                                    .onFailure { it.printStackTrace() }
                                    .isSuccess
                        }
                        if (copied) TerminalBackup.recordManualBackupSuccess()

                        withContext(Dispatchers.Main + NonCancellable) {
                            try {
                                loading.hide()
                            } catch (e: Exception) {}
                            when {
                                copied -> toast(strings.success)
                                ok -> toast(strings.export_failed)
                                else -> toast(strings.failed)
                            }
                        }
                    } catch (e: CancellationException) {
                        throw e
                    } catch (e: Exception) {
                        withContext(Dispatchers.Main + NonCancellable) {
                            try {
                                loading.hide()
                            } catch (e: Exception) {}
                            toast(strings.setup_failed.getFilledString(e.message))
                        }
                    } finally {
                        withContext(NonCancellable) {
                            targetFile.delete()
                            encryptedFile.delete()
                        }
                    }
                }
            }
        }
    }

    fun launchExport(passphrase: String) {
        withSessionsClosed({ launchExportUnlocked(passphrase) })
    }

    fun startRestoreFromUri(uri: Uri) {
        val loading = LoadingPopup(activity, null)
        loading.show()

        DefaultScope.launch(Dispatchers.IO) {
            val fileObject = uri.toFileObject(expectedIsFile = true)

            val tempFile = File.createTempFile("terminal-backup-", ".tar.gz", getTempDir())
            var handedOff = false

            try {
                fileObject.getInputStream().use { inputStream ->
                    FileOutputStream(tempFile).use { outputStream -> inputStream.copyTo(outputStream) }
                }

                if (BackupCrypto.isEncrypted(tempFile)) {
                    handedOff = true
                    withContext(Dispatchers.Main) {
                        try {
                            loading.hide()
                        } catch (e: Exception) {}
                        pendingRestoreFile = tempFile
                        restorePassphrase = ""
                    }
                    return@launch
                }

                // Extraction happens into a staging dir inside restore();
                // the live sandbox is only replaced on success.
                val error = TerminalBackup.restore(tempFile)

                withContext(Dispatchers.Main + NonCancellable) {
                    try {
                        loading.hide()
                    } catch (e: Exception) {}
                    if (error == null) {
                        // Running sessions keep the old rootfs mapped.
                        toast(strings.restart_required)
                    } else {
                        toast(strings.setup_failed.getFilledString(error))
                    }
                }
            } catch (e: CancellationException) {
                throw e
            } catch (e: Exception) {
                withContext(Dispatchers.Main + NonCancellable) {
                    try {
                        loading.hide()
                    } catch (e: Exception) {}
                    toast(strings.setup_failed.getFilledString(e.message))
                }
            } finally {
                if (!handedOff) withContext(NonCancellable) { tempFile.delete() }
            }
        }
    }

    val restore =
        rememberLauncherForActivityResult(ActivityResultContracts.GetContent()) { uri ->
            if (uri != null) {
                withSessionsClosed({ startRestoreFromUri(uri) })
            }
        }

    val pickBackupFolder =
        rememberLauncherForActivityResult(ActivityResultContracts.OpenDocumentTree()) { uri ->
            if (uri != null) {
                // takePersistableUriPermission throws when the picker did not
                // grant persistable access — treat that as a failed selection.
                val persisted = runCatching {
                    context.contentResolver.takePersistableUriPermission(
                        uri,
                        Intent.FLAG_GRANT_READ_URI_PERMISSION or Intent.FLAG_GRANT_WRITE_URI_PERMISSION,
                    )
                }
                    .isSuccess
                Settings.backup_tree_uri = if (persisted) uri.toString() else ""
                toast(if (persisted) strings.success else strings.failed)
            }
        }

    PreferenceLayout(label = stringResource(strings.manage_backups), backArrowVisible = true) {
        val hasActiveSessions = SessionService.instance?.hasActiveWork() == true
        val lastBackupIsLight = Settings.last_backup_light
        val lastBackupDate =
            if (Settings.last_backup_at > 0L) {
                DateFormat.getDateTimeInstance(DateFormat.MEDIUM, DateFormat.SHORT)
                    .format(Date(Settings.last_backup_at))
            } else {
                stringResource(strings.never)
            }

        // Hero status card: last backup + primary actions.
        Surface(
            modifier = Modifier.fillMaxWidth().padding(start = 12.dp, end = 12.dp, bottom = 2.dp),
            shape = RoundedCornerShape(32.dp),
            color = MaterialTheme.colorScheme.primaryContainer,
            contentColor = MaterialTheme.colorScheme.onPrimaryContainer,
        ) {
            Column(
                modifier = Modifier.fillMaxWidth().padding(20.dp),
                verticalArrangement = Arrangement.spacedBy(12.dp),
            ) {
                Row(
                    modifier = Modifier.fillMaxWidth().padding(bottom = 4.dp),
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(16.dp),
                ) {
                    XyzIconTile(
                        icon = XyzIcons.Archive,
                        size = 64.dp,
                        iconSize = 30.dp,
                        shape = XyzShapes.cookieShape(),
                        containerColor = MaterialTheme.colorScheme.primary,
                        contentColor = MaterialTheme.colorScheme.onPrimary,
                    )
                    Column {
                        Text(
                            text =
                                if (Settings.last_backup_at > 0L) {
                                    stringResource(
                                        strings.last_backup_summary,
                                        stringResource(
                                            if (lastBackupIsLight) {
                                                strings.backup_mode_light
                                            } else {
                                                strings.backup_mode_full
                                            },
                                        ),
                                    )
                                } else {
                                    stringResource(strings.no_backup_yet)
                                },
                            fontSize = 13.sp,
                            lineHeight = 18.sp,
                            fontWeight = FontWeight.Bold,
                        )
                        Text(
                            text = lastBackupDate,
                            fontSize = 24.sp,
                            lineHeight = 30.sp,
                            fontWeight = FontWeight.ExtraBold,
                        )
                    }
                }

                XyzButton(
                    text = stringResource(strings.backup_now),
                    icon = XyzIcons.Archive,
                    height = XyzButtonSize.Large,
                    modifier = Modifier.fillMaxWidth(),
                    onClick = {
                        val runBackup: () -> Unit = {
                            val loading = LoadingPopup(activity, null)
                            loading.show()
                            DefaultScope.launch(Dispatchers.IO) {
                                val ok = runCatching {
                                    TerminalBackup.autoBackup()
                                }
                                    .getOrElse {
                                        it.printStackTrace()
                                        false
                                    }
                                withContext(Dispatchers.Main + NonCancellable) {
                                    try {
                                        loading.hide()
                                    } catch (e: Exception) {}
                                    if (ok) {
                                        toast(strings.success)
                                    } else {
                                        toast(strings.failed)
                                    }
                                }
                                refreshTrigger++
                            }
                        }
                        if (hasActiveSessions) {
                            closeSessionsForBackup { runBackup() }
                        } else {
                            runBackup()
                        }
                    },
                )

                if (hasActiveSessions) {
                    XyzPressableSurface(
                        onClick = { closeSessionsForBackup() },
                        shape = RoundedCornerShape(20.dp),
                        pressedShape = XyzShapes.Pressed,
                        color = MaterialTheme.colorScheme.surfaceContainerHigh,
                        contentColor = MaterialTheme.colorScheme.onSurface,
                        modifier = Modifier.fillMaxWidth().height(40.dp),
                    ) {
                        Row(
                            modifier = Modifier.fillMaxWidth(),
                            verticalAlignment = Alignment.CenterVertically,
                            horizontalArrangement = Arrangement.Center,
                        ) {
                            Text(
                                text = stringResource(strings.close_sessions_for_backup),
                                fontSize = 14.sp,
                                lineHeight = 20.sp,
                                fontWeight = FontWeight.Bold,
                                maxLines = 1,
                            )
                        }
                    }
                }
            }
        }

        if (Settings.last_backup_error.isNotEmpty()) {
            InfoBlock(
                text = stringResource(strings.last_backup_failed, Settings.last_backup_error),
                icon = XyzIcons.Warning,
                containerColor = MaterialTheme.colorScheme.errorContainer,
                contentColor = MaterialTheme.colorScheme.onErrorContainer,
                modifier = Modifier.padding(top = 12.dp),
            )
        }

        PreferenceGroup {
            PreferenceTemplateRow(
                icon = XyzIcons.Upload,
                label = stringResource(strings.export_to_file),
                description = stringResource(strings.export_to_file_desc),
                onClick = { exportPassphrase = "" },
            )
            PreferenceTemplateRow(
                icon = XyzIcons.Download,
                label = stringResource(strings.restore_from_file),
                description = stringResource(strings.restore_terminal),
                onClick = { restore.launch("*/*") },
            )
        }

        PreferenceGroup(heading = stringResource(strings.auto_backup)) {
            SettingsItem(
                label = stringResource(strings.auto_backup),
                description = stringResource(strings.auto_backup_desc),
                default = Settings.auto_backup,
                icon = XyzIcons.Archive,
                sideEffect = {
                    Settings.auto_backup = it
                    if (it) {
                        AutoBackupJobService.reschedule(context)
                    } else {
                        AutoBackupJobService.cancel(context)
                    }
                },
            )

            OptionCard(
                title = stringResource(strings.auto_backup_interval),
                description = stringResource(strings.auto_backup_interval_desc),
            ) {
                XyzSegmentedButtons(
                    options = listOf(1, 3, 6, 12, 24),
                    selected = Settings.auto_backup_interval_hours,
                    onSelect = {
                        Settings.auto_backup_interval_hours = it
                        if (Settings.auto_backup) AutoBackupJobService.reschedule(context)
                    },
                    height = 40.dp,
                    label = { "$it h" },
                )
            }

            OptionCard(
                title = stringResource(strings.auto_backup_keep),
                description = stringResource(strings.auto_backup_keep_desc),
            ) {
                XyzSegmentedButtons(
                    options = listOf(1, 3, 5, 10),
                    selected = Settings.auto_backup_keep,
                    onSelect = { Settings.auto_backup_keep = it },
                    height = 40.dp,
                    label = { it.toString() },
                )
            }

            OptionCard(
                title = stringResource(strings.backup_mode),
                description = stringResource(strings.backup_mode_desc),
            ) {
                XyzSegmentedButtons(
                    options = listOf("full", "light"),
                    selected = Settings.backup_mode,
                    onSelect = { Settings.backup_mode = it },
                    height = 40.dp,
                    label = {
                        stringResource(
                            if (it == "full") strings.backup_mode_full else strings.backup_mode_light,
                        )
                    },
                )
            }

            PreferenceTemplateRow(
                icon = XyzIcons.Folder,
                label = stringResource(strings.backup_folder),
                description = stringResource(strings.backup_folder_desc),
                onClick = { pickBackupFolder.launch(null) },
            )

            PreferenceTemplateRow(
                icon = XyzIcons.Lock,
                label = stringResource(strings.auto_backup_encrypt),
                description = stringResource(strings.auto_backup_encrypt_desc),
                onClick = {
                    autoBackupPhrase =
                        when (val state = AutoBackupPassphrase.getState()) {
                            is PassphraseState.Ready -> state.phrase
                            else -> ""
                        }
                    showAutoBackupPhrase = true
                },
            )
        }

        PreferenceGroup(heading = stringResource(strings.saved_backups)) {
            if (backups.isEmpty()) {
                Column(
                    modifier = Modifier.fillMaxWidth().padding(start = 28.dp, end = 28.dp, top = 20.dp, bottom = 24.dp),
                    horizontalAlignment = Alignment.CenterHorizontally,
                    verticalArrangement = Arrangement.spacedBy(20.dp),
                ) {
                    XyzIconTile(
                        icon = XyzIcons.Archive,
                        size = 112.dp,
                        iconSize = 48.dp,
                        shape = XyzShapes.heroShape(),
                    )
                    Text(
                        text = stringResource(strings.no_backups_yet),
                        fontSize = 15.sp,
                        lineHeight = 22.sp,
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                        textAlign = TextAlign.Center,
                    )
                }
            } else {
                backups.forEachIndexed { index, backup ->
                    BackupItem(
                        backup = backup,
                        shape = XyzShapes.segmentedItem(index, backups.size),
                        onRestore = {
                            dialogRes(
                                activity = activity,
                                title = strings.restore.getString(),
                                msg = backup.name,
                                okRes = strings.restore,
                                icon = XyzIcons.Download,
                                monospace = true,
                                onCancel = {},
                                onOk = {
                                    if (BackupCrypto.isEncrypted(backup)) {
                                        pendingEncrypted = backup
                                        passphrase = ""
                                    } else {
                                        withSessionsClosed {
                                            val loading = LoadingPopup(activity, null)
                                            loading.show()
                                            DefaultScope.launch(Dispatchers.IO) {
                                                val error = runCatching {
                                                    TerminalBackup.restore(backup)
                                                }
                                                    .getOrElse { it.message ?: "restore failed" }
                                                withContext(Dispatchers.Main + NonCancellable) {
                                                    try {
                                                        loading.hide()
                                                    } catch (e: Exception) {}
                                                    if (error == null) {
                                                        // Running sessions keep the old rootfs mapped.
                                                        toast(strings.restart_required)
                                                    } else {
                                                        toast(strings.setup_failed.getFilledString(error))
                                                    }
                                                }
                                                refreshTrigger++
                                            }
                                        }
                                    }
                                },
                            )
                        },
                        onDelete = {
                            dialogRes(
                                activity = activity,
                                title = strings.delete.getString(),
                                msg = backup.name,
                                okRes = strings.delete,
                                icon = XyzIcons.Trash,
                                monospace = true,
                                onCancel = {},
                                onOk = {
                                    DefaultScope.launch(Dispatchers.IO) {
                                        val ok = runCatching { backup.delete() }.getOrDefault(false)
                                        withContext(Dispatchers.Main + NonCancellable) {
                                            toast(if (ok) strings.success else strings.failed)
                                        }
                                        refreshTrigger++
                                    }
                                },
                            )
                        },
                    )
                }

                Text(
                    text = stringResource(strings.tap_backup_to_restore),
                    fontSize = 12.5.sp,
                    lineHeight = 18.sp,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                    modifier = Modifier.padding(start = 28.dp, end = 28.dp, top = 10.dp),
                )
            }
        }

        Spacer(modifier = Modifier.height(24.dp))

        val encryptedBackup = pendingEncrypted
        if (encryptedBackup != null) {
            SingleInputDialog(
                title = stringResource(strings.backup_unlock),
                inputLabel = stringResource(strings.backup_passphrase),
                inputValue = passphrase,
                onInputValueChange = { passphrase = it },
                confirmEnabled = passphrase.isNotEmpty(),
                isPassword = true,
                icon = XyzIcons.Lock,
                onConfirm = {
                    val phrase = passphrase
                    withSessionsClosed {
                        pendingEncrypted = null
                        passphrase = ""
                        DefaultScope.launch(Dispatchers.IO) {
                            val loading = LoadingPopup(activity, null)
                            withContext(Dispatchers.Main) { runCatching { loading.show() } }
                            val plain = File.createTempFile("terminal-backup-decrypted-", ".tar.gz", getTempDir())
                            val error = runCatching {
                                BackupCrypto.decrypt(encryptedBackup, plain, phrase)
                                TerminalBackup.restore(plain)
                            }
                                .getOrElse { it.message ?: "restore failed" }
                            withContext(Dispatchers.Main + NonCancellable) {
                                try {
                                    loading.hide()
                                } catch (e: Exception) {}
                                if (error == null) {
                                    toast(strings.restart_required)
                                } else {
                                    toast(strings.setup_failed.getFilledString(error))
                                }
                            }
                            withContext(NonCancellable) { plain.delete() }
                            refreshTrigger++
                        }
                    }
                },
                onDismiss = {
                    pendingEncrypted = null
                    passphrase = ""
                },
            )
        }

        if (exportPassphrase != null) {
            SingleInputDialog(
                title = stringResource(strings.backup_encrypt),
                inputLabel = stringResource(strings.backup_passphrase),
                inputValue = exportPassphrase.orEmpty(),
                onInputValueChange = { exportPassphrase = it },
                confirmEnabled = exportPassphrase?.isNotEmpty() == true,
                isPassword = true,
                icon = XyzIcons.Lock,
                onConfirm = {
                    val phrase = exportPassphrase.orEmpty()
                    exportPassphrase = null
                    launchExport(phrase)
                },
                onDismiss = { exportPassphrase = null },
            )
        }

        val encryptedRestoreFile = pendingRestoreFile
        if (encryptedRestoreFile != null) {
            SingleInputDialog(
                title = stringResource(strings.backup_unlock),
                inputLabel = stringResource(strings.backup_passphrase),
                inputValue = restorePassphrase,
                onInputValueChange = { restorePassphrase = it },
                confirmEnabled = restorePassphrase.isNotEmpty(),
                isPassword = true,
                icon = XyzIcons.Lock,
                onConfirm = {
                    val phrase = restorePassphrase
                    withSessionsClosed {
                        pendingRestoreFile = null
                        restorePassphrase = ""
                        DefaultScope.launch(Dispatchers.IO) {
                            val loading = LoadingPopup(activity, null)
                            withContext(Dispatchers.Main) { runCatching { loading.show() } }
                            val plain = File.createTempFile("terminal-backup-decrypted-", ".tar.gz", getTempDir())
                            val error = runCatching {
                                BackupCrypto.decrypt(encryptedRestoreFile, plain, phrase)
                                TerminalBackup.restore(plain)
                            }
                                .getOrElse { it.message ?: "restore failed" }
                            withContext(Dispatchers.Main + NonCancellable) {
                                try {
                                    loading.hide()
                                } catch (e: Exception) {}
                                if (error == null) {
                                    toast(strings.restart_required)
                                } else {
                                    toast(strings.setup_failed.getFilledString(error))
                                }
                            }
                            withContext(NonCancellable) {
                                encryptedRestoreFile.delete()
                                plain.delete()
                            }
                        }
                    }
                },
                onDismiss = {
                    encryptedRestoreFile.delete()
                    pendingRestoreFile = null
                    restorePassphrase = ""
                },
            )
        }

        if (showAutoBackupPhrase) {
            SingleInputDialog(
                title = stringResource(strings.auto_backup_encrypt),
                inputLabel = stringResource(strings.auto_backup_encrypt_desc),
                inputValue = autoBackupPhrase,
                onInputValueChange = { autoBackupPhrase = it },
                isPassword = true,
                icon = XyzIcons.Lock,
                onConfirm = {
                    if (autoBackupPhrase.isBlank()) {
                        AutoBackupPassphrase.clear()
                    } else {
                        AutoBackupPassphrase.save(autoBackupPhrase)
                    }
                    autoBackupPhrase = ""
                    showAutoBackupPhrase = false
                    toast(strings.success)
                },
                onDismiss = {
                    autoBackupPhrase = ""
                    showAutoBackupPhrase = false
                },
            )
        }
    }
}

@Composable
private fun PreferenceTemplateRow(
    icon: androidx.compose.ui.graphics.vector.ImageVector,
    label: String,
    description: String,
    onClick: () -> Unit,
) {
    com.xyzterm.components.compose.preferences.base.PreferenceTemplate(
        modifier = Modifier.clickable(onClick = onClick),
        title = { Text(text = label) },
        description = { Text(text = description) },
        startWidget = {
            XyzIconTile(icon = icon, size = 40.dp, iconSize = 20.dp)
        },
        endWidget = {
            Icon(
                imageVector = XyzIcons.ChevronRight,
                contentDescription = null,
                tint = MaterialTheme.colorScheme.onSurfaceVariant,
                modifier = Modifier.size(22.dp),
            )
        },
    )
}

@Composable
private fun OptionCard(
    title: String,
    description: String,
    content: @Composable () -> Unit,
) {
    Column(
        modifier =
            Modifier.fillMaxWidth()
                .clip(XyzShapes.ListItem)
                .background(MaterialTheme.colorScheme.surfaceContainer)
                .padding(16.dp),
        verticalArrangement = Arrangement.spacedBy(12.dp),
    ) {
        Column {
            Text(text = title, style = MaterialTheme.typography.rowTitle)
            Text(
                text = description,
                style = MaterialTheme.typography.rowDescription,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
            )
        }
        content()
    }
}

@Composable
private fun BackupItem(
    backup: File,
    shape: androidx.compose.ui.graphics.Shape,
    onRestore: () -> Unit,
    onDelete: () -> Unit,
) {
    val context = LocalContext.current
    val date =
        remember(backup.absolutePath) {
            DateFormat.getDateTimeInstance(DateFormat.MEDIUM, DateFormat.SHORT).format(Date(backup.lastModified()))
        }
    val size = remember(backup.absolutePath) { Formatter.formatShortFileSize(context, backup.length()) }
    val isLight = backup.name.contains(".light.")
    val isEncrypted = BackupCrypto.isEncrypted(backup)
    val mode = stringResource(if (isLight) strings.backup_mode_light else strings.backup_mode_full)
    val encryptedLabel = stringResource(strings.encrypted_label)
    val details = buildString {
        append(size).append(" · ").append(mode)
        if (isEncrypted) append(" · ").append(encryptedLabel)
    }

    com.xyzterm.components.compose.preferences.base.PreferenceTemplate(
        modifier = Modifier.clickable(onClick = onRestore).pressScale(),
        shape = shape,
        title = { Text(text = date) },
        description = { Text(text = details) },
        startWidget = {
            XyzIconTile(
                icon = if (isEncrypted) XyzIcons.Lock else XyzIcons.Archive,
                size = 40.dp,
                iconSize = 20.dp,
                containerColor =
                    if (isEncrypted) {
                        MaterialTheme.colorScheme.tertiaryContainer
                    } else {
                        MaterialTheme.colorScheme.secondaryContainer
                    },
                contentColor =
                    if (isEncrypted) {
                        MaterialTheme.colorScheme.onTertiaryContainer
                    } else {
                        MaterialTheme.colorScheme.onSecondaryContainer
                    },
            )
        },
        endWidget = {
            XyzIconButton(
                icon = XyzIcons.Trash,
                contentDescription = stringResource(strings.delete),
                onClick = onDelete,
                size = 48.dp,
                iconSize = 22.dp,
                containerColor = androidx.compose.ui.graphics.Color.Transparent,
                contentColor = MaterialTheme.colorScheme.onSurfaceVariant,
            )
        },
    )
}
