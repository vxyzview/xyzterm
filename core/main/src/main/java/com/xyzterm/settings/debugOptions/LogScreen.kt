package com.xyzterm.settings.debugOptions

import android.content.Intent
import android.os.SystemClock
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.RowScope
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.selection.SelectionContainer
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.luminance
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.AnnotatedString
import androidx.compose.ui.text.SpanStyle
import androidx.compose.ui.text.buildAnnotatedString
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.withStyle
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.core.net.toUri
import com.xyzterm.activities.settings.SettingsActivity
import com.xyzterm.components.compose.m3.XyzPressableSurface
import com.xyzterm.components.compose.m3.buttonLabel
import com.xyzterm.components.compose.preferences.base.PreferenceScaffold
import com.xyzterm.components.compose.utils.XyzShapes
import com.xyzterm.crashhandler.CrashHandler.logErrorOrExit
import com.xyzterm.icons.XyzIcons
import com.xyzterm.resources.getString
import com.xyzterm.resources.strings
import com.xyzterm.utils.copyToClipboard
import com.xyzterm.utils.dialogRes
import java.net.URLEncoder
import java.nio.charset.StandardCharsets
import kotlinx.coroutines.flow.Flow

/** Cap for the live log text: the screen is a tail, not a record. */
private const val MAX_LOG_CHARS = 200_000

/** Batch live logcat lines instead of re-laying out the whole log on every line. */
private const val LOG_FLUSH_MS = 250L

private val LOG_TAG_REGEX = Regex("^\\[(INFO|WARN|ERROR|DEBUG|VERBOSE|REPORT)]")

@Composable
fun LogScreen(
    logText: String,
    issueTitle: String,
    copyLabel: String,
    flow: Flow<String>? = null,
    onDelete: (() -> Unit)? = null,
    toolbarButtons: @Composable RowScope.() -> Unit,
) {
    // Keyed on logText so a new filter level replaces the buffer instead of
    // the screen keeping the stale initial text forever.
    var logs by remember(logText) { mutableStateOf(logText) }

    // Logcat can emit hundreds of lines per second. Appending to the whole
    // String on every line causes O(n^2) copies and re-layout; batch publishes.
    LaunchedEffect(flow, logText) {
        val buffer = StringBuilder(logText)
        var lastEmit = 0L
        flow?.collect { newLine ->
            buffer.append(newLine).append('\n')
            // Keep only the tail: this screen shows recent logs, and an open
            // screen must not grow until the app OOMs.
            if (buffer.length > MAX_LOG_CHARS) {
                buffer.delete(0, buffer.length - MAX_LOG_CHARS / 2)
            }
            val now = SystemClock.elapsedRealtime()
            if (now - lastEmit >= LOG_FLUSH_MS) {
                lastEmit = now
                logs = buffer.toString()
            }
        }
    }

    PreferenceScaffold(
        label = stringResource(strings.logs),
    ) { paddingValues ->
        Box(modifier = Modifier.fillMaxSize().padding(paddingValues)) {
            Column(modifier = Modifier.fillMaxSize()) {
                Row(
                    modifier = Modifier.fillMaxWidth().padding(horizontal = 12.dp, vertical = 4.dp),
                    verticalAlignment = Alignment.CenterVertically,
                    content = toolbarButtons,
                )
                val isDarkLogCard = MaterialTheme.colorScheme.surfaceContainerLowest.luminance() < 0.5f
                val annotated = remember(logs, isDarkLogCard) { colorizeLogs(logs, isDarkLogCard) }
                Surface(
                    modifier = Modifier.fillMaxWidth().weight(1f).padding(start = 12.dp, end = 12.dp, bottom = 108.dp),
                    shape = RoundedCornerShape(28.dp),
                    color = MaterialTheme.colorScheme.surfaceContainerLowest,
                ) {
                    SelectionContainer {
                        Text(
                            text = annotated,
                            modifier = Modifier.fillMaxSize().padding(16.dp).verticalScroll(rememberScrollState()),
                            fontFamily = FontFamily.Monospace,
                            fontSize = 12.sp,
                            lineHeight = 18.sp,
                            color = MaterialTheme.colorScheme.onSurface,
                        )
                    }
                }
            }

            // Floating toolbar, as on the board: 8 dp padding, capsule surface, 48 dp delete icon + text actions.
            Surface(
                modifier = Modifier.align(Alignment.BottomCenter).padding(bottom = 20.dp),
                shape = RoundedCornerShape(40.dp),
                color = MaterialTheme.colorScheme.primaryContainer,
                contentColor = MaterialTheme.colorScheme.onPrimaryContainer,
                shadowElevation = 8.dp,
            ) {
                Row(
                    modifier = Modifier.padding(8.dp),
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(6.dp),
                ) {
                    if (onDelete != null) {
                        XyzPressableSurface(
                            onClick = onDelete,
                            modifier = Modifier.size(48.dp),
                            shape = XyzShapes.Pill,
                            color = Color.Transparent,
                            contentColor = MaterialTheme.colorScheme.onPrimaryContainer,
                        ) {
                            Box(contentAlignment = Alignment.Center) {
                                Icon(
                                    imageVector = XyzIcons.Trash,
                                    contentDescription = stringResource(strings.delete),
                                    modifier = Modifier.size(24.dp),
                                )
                            }
                        }
                    }
                    LogToolbarAction(
                        icon = XyzIcons.Copy,
                        label = stringResource(strings.copy),
                        color = MaterialTheme.colorScheme.onPrimaryContainer,
                        containerColor = Color.Transparent,
                        onClick = { copyToClipboard(copyLabel, logs, true) },
                    )
                    LogToolbarAction(
                        icon = XyzIcons.Send,
                        label = stringResource(strings.report_issue),
                        color = MaterialTheme.colorScheme.onPrimary,
                        containerColor = MaterialTheme.colorScheme.primary,
                        onClick = {
                            runCatching { reportLogs(logs, issueTitle, copyLabel) }.onFailure { logErrorOrExit(it) }
                        },
                    )
                }
            }
        }
    }
}

@Composable
private fun LogToolbarAction(
    icon: androidx.compose.ui.graphics.vector.ImageVector,
    label: String,
    color: Color,
    containerColor: Color,
    onClick: () -> Unit,
) {
    XyzPressableSurface(
        onClick = onClick,
        shape = XyzShapes.Pill,
        color = containerColor,
        contentColor = color,
    ) {
        Row(
            modifier = Modifier.padding(horizontal = 18.dp).height(40.dp),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(8.dp),
        ) {
            Icon(imageVector = icon, contentDescription = null, modifier = Modifier.size(18.dp))
            Text(text = label, style = MaterialTheme.typography.buttonLabel)
        }
    }
}

private val infoColor = Color(0xFF9CCFD8)
private val warnColor = Color(0xFFD4AB88)
private val errorColor = Color(0xFFFFB4AB)
private val debugColor = Color(0xFFD3C4B4)

private val infoColorLight = Color(0xFF006874)
private val warnColorLight = Color(0xFF8B5000)
private val errorColorLight = Color(0xFFBA1A1A)
private val debugColorLight = Color(0xFF6F6255)

private fun colorizeLogs(logs: String, dark: Boolean): AnnotatedString = buildAnnotatedString {
    logs.lineSequence().forEachIndexed { index, line ->
        if (index > 0) append('\n')
        val match = LOG_TAG_REGEX.find(line)
        if (match != null) {
            val tag = match.value
            val color =
                when (match.groupValues[1]) {
                    "WARN" -> if (dark) warnColor else warnColorLight
                    "ERROR" -> if (dark) errorColor else errorColorLight
                    "DEBUG",
                    "VERBOSE" -> if (dark) debugColor else debugColorLight
                    else -> if (dark) infoColor else infoColorLight
                }
            withStyle(SpanStyle(color = color, fontWeight = FontWeight.SemiBold)) { append(tag) }
            append(line.substring(tag.length))
        } else {
            append(line)
        }
    }
}

private fun reportLogs(logText: String, issueTitle: String, copyLabel: String) {
    val context = SettingsActivity.instance ?: return

    val encodedTitle = URLEncoder.encode(issueTitle, StandardCharsets.UTF_8.toString())
    val urlStart = "https://github.com/vxyzview/xyzterm/issues/new?title=$encodedTitle&body="
    val url = urlStart + URLEncoder.encode("```log \n${logText}\n ```", StandardCharsets.UTF_8.toString())
    if (url.length > 2048) {
        val trimmedUrl =
            urlStart + URLEncoder.encode("```log \nPaste the logs here\n ```", StandardCharsets.UTF_8.toString())
        dialogRes(
            activity = context,
            title = strings.logs_too_long.getString(),
            msg = strings.logs_too_long_desc.getString(),
            okRes = strings.continue_action,
            onOk = {
                copyToClipboard(copyLabel, logText, true)
                val browserIntent = Intent(Intent.ACTION_VIEW, trimmedUrl.toUri())
                context.startActivity(browserIntent)
            },
            cancelable = false,
        )
        return
    }

    val browserIntent = Intent(Intent.ACTION_VIEW, url.toUri())
    context.startActivity(browserIntent)
}
