@file:OptIn(androidx.compose.material3.ExperimentalMaterial3ExpressiveApi::class)

package com.xyzterm.settings.terminal

import android.os.SystemClock
import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.outlined.KeyboardArrowRight
import androidx.compose.material.icons.filled.CheckCircle
import androidx.compose.material.icons.filled.Close
import androidx.compose.material3.Icon
import androidx.compose.material3.LoadingIndicator
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.rotate
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import com.xyzterm.components.compose.preferences.base.PreferenceGroup
import com.xyzterm.components.compose.preferences.base.PreferenceLayout
import com.xyzterm.components.compose.preferences.base.PreferenceTemplate
import com.xyzterm.components.compose.utils.XyzShapes
import com.xyzterm.components.compose.utils.pressScale
import com.xyzterm.icons.LucideCircleQuestionMark
import com.xyzterm.resources.getString
import com.xyzterm.resources.strings
import com.xyzterm.theme.greenStatus
import com.xyzterm.utils.copyToClipboard
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.coroutineScope
import kotlinx.coroutines.launch

enum class CheckStatus {
    PENDING,
    LOADING,
    SUCCESS,
    FAILED,
}

data class Check(
    val label: String,
    val status: CheckStatus = CheckStatus.PENDING,
    val logs: List<String> = emptyList(),
    val isExpanded: Boolean = false,
    val run: suspend (printLog: (String) -> Unit) -> Boolean,
)

@Composable
fun TerminalCheckScreen() {
    val checks = terminalChecks()
    var runId by remember { mutableIntStateOf(0) }

    LaunchedEffect(runId) {
        checks.indices.forEach { index ->
            checks[index] = checks[index].copy(status = CheckStatus.PENDING, logs = emptyList(), isExpanded = false)
        }
        // Checks have independent timeouts and spawn their own processes: run
        // them together instead of making the user wait ~90 s serially.
        coroutineScope {
            checks.forEachIndexed { index, check ->
                launch(Dispatchers.IO) {
                    checks[index] = check.copy(status = CheckStatus.LOADING, logs = emptyList())
                    val pendingLogs = mutableListOf<String>()
                    var lastEmit = 0L

                    fun publish() {
                        checks[index] = checks[index].copy(logs = pendingLogs.toList())
                    }

                    val success =
                        try {
                            check.run { log ->
                                pendingLogs += log
                                val now = SystemClock.elapsedRealtime()
                                if (now - lastEmit >= 200L) {
                                    lastEmit = now
                                    publish()
                                }
                            }
                        } catch (e: CancellationException) {
                            throw e
                        } catch (e: Exception) {
                            pendingLogs += "Crash: ${e.localizedMessage}"
                            false
                        }

                    checks[index] =
                        checks[index].copy(
                            status = if (success) CheckStatus.SUCCESS else CheckStatus.FAILED,
                            logs = pendingLogs.toList(),
                            isExpanded = !success,
                        )
                }
            }
        }
    }

    PreferenceLayout(
        label = stringResource(strings.terminal_health),
        backArrowVisible = true,
        actions = {
            TextButton(
                onClick = {
                    val report =
                        checks.joinToString("\n\n") { check ->
                            buildString {
                                append(check.label)
                                append(" [")
                                append(check.status.name)
                                append("]")
                                check.logs.forEach { log ->
                                    append("\n> ")
                                    append(log)
                                }
                            }
                        }
                    copyToClipboard(strings.terminal_health.getString(), report)
                },
            ) {
                Text(stringResource(strings.copy))
            }
            TextButton(onClick = { runId++ }) { Text(stringResource(strings.retry)) }
        },
    ) {
        checks.forEachIndexed { index, check ->
            TerminalCheckRow(
                check = check,
                onToggle = { checks[index] = check.copy(isExpanded = !check.isExpanded) },
            )
        }
    }
}

/** One expandable terminal-health row; static so screenshot tests can render each status. */
@Composable
fun TerminalCheckRow(check: Check, onToggle: () -> Unit, modifier: Modifier = Modifier) {
    PreferenceGroup(modifier = modifier) {
        PreferenceTemplate(
            modifier = Modifier.clickable(onClick = onToggle).pressScale(),
            title = {
                Text(
                    text = check.label,
                    style = MaterialTheme.typography.titleMedium,
                    fontWeight = FontWeight.Bold,
                )
            },
            startWidget = { StatusIcon(status = check.status) },
            endWidget = {
                val rotation by
                    animateFloatAsState(
                        targetValue = if (check.isExpanded) 90f else 0f,
                        label = "ChevronRotation",
                    )

                Icon(
                    imageVector = Icons.AutoMirrored.Outlined.KeyboardArrowRight,
                    contentDescription = stringResource(if (check.isExpanded) strings.collapse else strings.expand),
                    modifier = Modifier.rotate(rotation).size(24.dp),
                )
            },
        )

        if (check.isExpanded) {
            Box(
                modifier =
                    Modifier.padding(start = 20.dp, end = 20.dp, bottom = 16.dp)
                        .fillMaxWidth()
                        .clip(XyzShapes.CardSmall)
                        .background(MaterialTheme.colorScheme.surfaceContainerHigh)
                        .padding(14.dp),
            ) {
                Column {
                    if (check.logs.isEmpty()) {
                        Text(
                            text = stringResource(strings.no_logs),
                            style = MaterialTheme.typography.labelSmall,
                            color = MaterialTheme.colorScheme.onSurfaceVariant,
                        )
                    } else {
                        check.logs.forEach { log ->
                            Text(
                                text = if (log.startsWith(">")) log else "> $log",
                                style =
                                    MaterialTheme.typography.bodySmall.copy(
                                        fontFamily = FontFamily.Monospace,
                                        lineHeight = MaterialTheme.typography.bodySmall.lineHeight,
                                    ),
                                color =
                                    if (
                                        log.contains("Error", ignoreCase = true) ||
                                            log.contains("Fail", ignoreCase = true) ||
                                            log.contains("Crash", ignoreCase = true)
                                    )
                                        MaterialTheme.colorScheme.error
                                    else MaterialTheme.colorScheme.onSurfaceVariant,
                            )
                        }
                    }
                }
            }
        }
    }
}

@Composable
private fun StatusIcon(status: CheckStatus) {
    Box(modifier = Modifier.size(24.dp), contentAlignment = Alignment.Center) {
        when (status) {
            CheckStatus.PENDING -> {
                Icon(
                    imageVector = LucideCircleQuestionMark,
                    contentDescription = stringResource(strings.pending),
                    tint = MaterialTheme.colorScheme.onSurfaceVariant,
                    modifier = Modifier.size(20.dp),
                )
            }

            CheckStatus.LOADING -> {
                LoadingIndicator(
                    modifier = Modifier.size(16.dp),
                    color = MaterialTheme.colorScheme.primary,
                )
            }

            CheckStatus.SUCCESS -> {
                Icon(
                    imageVector = Icons.Default.CheckCircle,
                    contentDescription = stringResource(strings.success),
                    tint = MaterialTheme.colorScheme.greenStatus,
                    modifier = Modifier.size(20.dp),
                )
            }

            CheckStatus.FAILED -> {
                Icon(
                    imageVector = Icons.Default.Close,
                    contentDescription = stringResource(strings.failed),
                    tint = MaterialTheme.colorScheme.error,
                    modifier = Modifier.size(20.dp),
                )
            }
        }
    }
}
