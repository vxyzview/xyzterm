package com.xyzterm.settings.terminal

import android.content.Intent
import android.net.Uri
import android.text.format.Formatter
import androidx.activity.compose.LocalActivity
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.appcompat.app.AppCompatActivity
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.Add
import androidx.compose.material.icons.filled.Lock
import androidx.compose.material.icons.filled.Refresh
import androidx.compose.material.icons.filled.Share
import androidx.compose.material.icons.outlined.Delete
import androidx.compose.material3.Button
import androidx.compose.material3.FilledTonalButton
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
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
import androidx.compose.ui.graphics.vector.rememberVectorPainter
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.pluralStringResource
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import com.xyzterm.DefaultScope
import com.xyzterm.activities.settings.SettingsActivity
import com.xyzterm.components.EmptyState
import com.xyzterm.components.InfoBlock
import com.xyzterm.components.PreferenceList
import com.xyzterm.components.SettingsItem
import com.xyzterm.components.SingleInputDialog
import com.xyzterm.components.XyzIconTile
import com.xyzterm.components.compose.preferences.base.PreferenceGroup
import com.xyzterm.components.compose.preferences.base.PreferenceLayout
import com.xyzterm.components.compose.preferences.base.PreferenceTemplate
import com.xyzterm.components.compose.utils.XyzShapes
import com.xyzterm.components.compose.utils.cardBorder
import com.xyzterm.components.compose.utils.pressScale
import com.xyzterm.file.toFileObject
import com.xyzterm.resources.getFilledString
import com.xyzterm.resources.getString
import com.xyzterm.resources.plurals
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
        val lastBackupSummary =
            if (Settings.last_backup_at > 0L) {
                val formattedDate = DateFormat.getDateTimeInstance().format(Date(Settings.last_backup_at))
                stringResource(
                    strings.last_backup_status,
                    formattedDate,
                    stringResource(
                        if (Settings.last_backup_light) strings.backup_mode_light else strings.backup_mode_full,
                    ),
                )
            } else {
                stringResource(strings.no_backups_yet)
            }

        Surface(
            modifier = Modifier.fillMaxWidth().padding(horizontal = 16.dp),
            shape = XyzShapes.Card,
            color = MaterialTheme.colorScheme.surfaceContainer,
            border = cardBorder(),
        ) {
            Column(
                modifier = Modifier.fillMaxWidth().padding(20.dp),
                verticalArrangement = Arrangement.spacedBy(14.dp),
            ) {
                Row(
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(16.dp),
                ) {
                    XyzIconTile(
                        icon = Icons.Default.Refresh,
                        contentDescription = null,
                        size = 56.dp,
                        iconSize = 28.dp,
                        shape = XyzShapes.heroShape(),
                        containerColor = MaterialTheme.colorScheme.primaryContainer,
                        contentColor = MaterialTheme.colorScheme.onPrimaryContainer,
                    )
                    Column(modifier = Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(2.dp)) {
                        Text(
                            text = stringResource(strings.backup),
                            style = MaterialTheme.typography.titleLarge,
                        )
                        Text(
                            text = lastBackupSummary,
                            style = MaterialTheme.typography.bodyMedium,
                            color = MaterialTheme.colorScheme.onSurfaceVariant,
                        )
                    }
                }

                if (Settings.last_backup_error.isNotEmpty()) {
                    Text(
                        text = stringResource(strings.last_backup_failed, Settings.last_backup_error),
                        style = MaterialTheme.typography.labelLarge,
                        color = MaterialTheme.colorScheme.error,
                    )
                }

                Button(
                    modifier = Modifier.fillMaxWidth().height(52.dp),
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
                ) {
                    Icon(
                        imageVector = Icons.Default.Refresh,
                        contentDescription = null,
                        modifier = Modifier.size(20.dp),
                    )
                    Spacer(modifier = Modifier.width(8.dp))
                    Text(stringResource(strings.backup_now), style = MaterialTheme.typography.titleMedium)
                }

                if (hasActiveSessions) {
                    FilledTonalButton(
                        modifier = Modifier.fillMaxWidth().height(48.dp),
                        onClick = { closeSessionsForBackup() },
                    ) {
                        Text(stringResource(strings.close_sessions_for_backup))
                    }
                }
            }
        }

        PreferenceGroup(heading = stringResource(strings.backup)) {
            SettingsItem(
                label = stringResource(strings.backup),
                description = stringResource(strings.terminal_backup),
                showSwitch = false,
                default = false,
                startWidget = {
                    XyzIconTile(icon = Icons.Default.Share, contentDescription = null)
                },
                sideEffect = { exportPassphrase = "" },
            )

            SettingsItem(
                label = stringResource(strings.restore),
                description = stringResource(strings.restore_terminal),
                showSwitch = false,
                default = false,
                startWidget = {
                    XyzIconTile(icon = Icons.Default.Refresh, contentDescription = null)
                },
                sideEffect = { restore.launch("*/*") },
            )
        }

        PreferenceGroup(heading = stringResource(strings.auto_backup)) {
            SettingsItem(
                label = stringResource(strings.auto_backup),
                description = stringResource(strings.auto_backup_desc),
                default = Settings.auto_backup,
                sideEffect = {
                    Settings.auto_backup = it
                    if (it) {
                        AutoBackupJobService.reschedule(context)
                    } else {
                        AutoBackupJobService.cancel(context)
                    }
                },
            )

            PreferenceList(
                label = stringResource(strings.auto_backup_interval),
                description = stringResource(strings.auto_backup_interval_desc),
                items =
                    listOf(1, 3, 6, 12, 24).map {
                        it to pluralStringResource(plurals.auto_backup_interval_value, it, it)
                    },
                selectedItem = Settings.auto_backup_interval_hours,
                onItemSelected = {
                    Settings.auto_backup_interval_hours = it
                    if (Settings.auto_backup) AutoBackupJobService.reschedule(context)
                },
            )

            PreferenceList(
                label = stringResource(strings.auto_backup_keep),
                description = stringResource(strings.auto_backup_keep_desc),
                items =
                    listOf(1, 3, 5, 10).map {
                        it to pluralStringResource(plurals.auto_backup_keep_value, it, it)
                    },
                selectedItem = Settings.auto_backup_keep,
                onItemSelected = { Settings.auto_backup_keep = it },
            )

            PreferenceList(
                label = stringResource(strings.backup_mode),
                description = stringResource(strings.backup_mode_desc),
                items =
                    listOf(
                        "full" to stringResource(strings.backup_mode_full),
                        "light" to stringResource(strings.backup_mode_light),
                    ),
                selectedItem = Settings.backup_mode,
                onItemSelected = { Settings.backup_mode = it },
            )

            SettingsItem(
                label = stringResource(strings.backup_folder),
                description = stringResource(strings.backup_folder_desc),
                showSwitch = false,
                default = false,
                sideEffect = { pickBackupFolder.launch(null) },
            )

            SettingsItem(
                label = stringResource(strings.auto_backup_encrypt),
                description = stringResource(strings.auto_backup_encrypt_desc),
                showSwitch = false,
                default = false,
                sideEffect = {
                    autoBackupPhrase =
                        when (val state = AutoBackupPassphrase.getState()) {
                            is PassphraseState.Ready -> state.phrase
                            else -> ""
                        }
                    showAutoBackupPhrase = true
                },
            )
        }

        PreferenceGroup(heading = stringResource(strings.manage_backups)) {
            InfoBlock(text = stringResource(strings.manage_backups_desc))

            if (backups.isEmpty()) {
                EmptyState(
                    painter = rememberVectorPainter(Icons.Default.Add),
                    text = stringResource(strings.no_backups_yet),
                )
            }

            backups.forEach { backup ->
                BackupItem(
                    backup = backup,
                    onRestore = {
                        dialogRes(
                            activity = activity,
                            title = strings.restore.getString(),
                            msg = backup.name,
                            okRes = strings.restore,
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
        }

        val encryptedBackup = pendingEncrypted
        if (encryptedBackup != null) {
            SingleInputDialog(
                title = stringResource(strings.backup_unlock),
                inputLabel = stringResource(strings.backup_passphrase),
                inputValue = passphrase,
                onInputValueChange = { passphrase = it },
                confirmEnabled = passphrase.isNotEmpty(),
                isPassword = true,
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
private fun BackupItem(backup: File, onRestore: () -> Unit, onDelete: () -> Unit) {
    val context = LocalContext.current
    val details =
        remember(backup.absolutePath) {
            Formatter.formatShortFileSize(context, backup.length()) +
                " · " +
                DateFormat.getDateTimeInstance().format(Date(backup.lastModified()))
        }

    // Tap anywhere on the entry to restore; trash icon deletes.
    PreferenceTemplate(
        modifier = Modifier.clickable(onClick = onRestore).pressScale(),
        startWidget = {
            XyzIconTile(
                icon = if (backup.name.endsWith(".enc")) Icons.Default.Lock else Icons.Default.Refresh,
                contentDescription = null,
            )
        },
        title = {
            Text(
                text = backup.name,
                fontWeight = FontWeight.Bold,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
            )
        },
        description = { Text(text = details) },
        endWidget = {
            IconButton(onClick = onDelete) {
                Icon(
                    imageVector = Icons.Outlined.Delete,
                    contentDescription = stringResource(strings.delete),
                    tint = MaterialTheme.colorScheme.onSurfaceVariant,
                )
            }
        },
    )
}
