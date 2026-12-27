package com.xyzterm.settings.debugOptions

import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.unit.dp
import androidx.core.content.pm.PackageInfoCompat
import com.xyzterm.BuildConfig
import com.xyzterm.components.compose.m3.XyzSegmentedButtons
import com.xyzterm.resources.getString
import com.xyzterm.resources.strings
import com.xyzterm.settings.Settings
import com.xyzterm.utils.application
import com.xyzterm.utils.getPackageInfoCompat
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.flow.filter
import kotlinx.coroutines.withContext

@Composable
fun AppLogs() {
    var logLevel by remember { mutableStateOf(LogLevel.INFO) }
    var logText by remember { mutableStateOf(strings.loading.getString()) }
    var refreshTrigger by remember { mutableIntStateOf(0) }

    LaunchedEffect(logLevel, refreshTrigger) { withContext(Dispatchers.IO) { logText = buildLogs(logLevel) } }

    val logFlow =
        remember(logLevel) {
            if (Settings.enable_logcat) {
                LogcatService.logFlow.filter { it.matchesLogLevel(logLevel) }
            } else {
                null
            }
        }

    LogScreen(
        logText = logText,
        issueTitle = "App Logs Report",
        copyLabel = "app_logs",
        flow = logFlow,
        onDelete = {
            LogCollector.clearLogs()
            synchronized(LogcatService.logcatLogs) { LogcatService.logcatLogs.clear() }
            refreshTrigger++
        },
    ) {
        XyzSegmentedButtons(
            options = LogLevel.entries,
            selected = logLevel,
            onSelect = { logLevel = it },
            label = { it.label },
            height = 44.dp,
            modifier = Modifier.fillMaxWidth(),
        )
    }
}

private fun buildLogs(logLevel: LogLevel): String {
    val entries =
        if (Settings.enable_logcat) {
            val logsCopy = synchronized(LogcatService.logcatLogs) { LogcatService.logcatLogs.toList() }
            logsCopy.filter { line -> line.matchesLogLevel(logLevel) }.takeLast(1000).joinToString("\n")
        } else {
            LogCollector.logs
                .filter { it.level.ordinal <= logLevel.ordinal }
                .joinToString("\n") { "[${it.level.name.uppercase()}] ${it.message}" }
        }

    val packageInfo = with(application!!) { packageManager.getPackageInfoCompat(packageName, 0) }
    val versionName = packageInfo.versionName
    val versionCode = PackageInfoCompat.getLongVersionCode(packageInfo)

    return buildString {
        append("[REPORT] App version: ").append(versionName).appendLine()
        append("[REPORT] Version code: ").append(versionCode).appendLine()
        append("[REPORT] Commit hash: ").append(BuildConfig.GIT_COMMIT_HASH.take(8)).appendLine()

        appendLine()

        append(entries)
    }
}

private fun String.matchesLogLevel(level: LogLevel): Boolean {
    if (isEmpty()) return true

    val idx = indexOf('/')
    if (idx != 1) return true

    val priority =
        when (this[0]) {
            'V',
            'D' -> 5
            'I' -> 3
            'W' -> 2
            'E',
            'F' -> 1
            else -> 5
        }

    return priority <= level.value
}
