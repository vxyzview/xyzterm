@file:OptIn(androidx.compose.material3.ExperimentalMaterial3ExpressiveApi::class)

package com.xyzterm.settings.terminal

import android.os.SystemClock
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Icon
import androidx.compose.material3.LoadingIndicator
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.PathEffect
import androidx.compose.ui.graphics.Shape
import androidx.compose.ui.graphics.StrokeCap
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import com.xyzterm.components.compose.m3.XyzIconTile
import com.xyzterm.components.compose.m3.XyzPressableSurface
import com.xyzterm.components.compose.preferences.base.PreferenceLayout
import com.xyzterm.components.compose.utils.XyzShapes
import com.xyzterm.icons.XyzIcons
import com.xyzterm.resources.getString
import com.xyzterm.resources.strings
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
        bottomBar = {
            Box(
                modifier = Modifier.fillMaxWidth().navigationBarsPadding().padding(bottom = 24.dp),
                contentAlignment = Alignment.Center,
            ) {
                Surface(
                    shape = RoundedCornerShape(40.dp),
                    color = MaterialTheme.colorScheme.primaryContainer,
                    contentColor = MaterialTheme.colorScheme.onPrimaryContainer,
                    shadowElevation = 6.dp,
                ) {
                    Row(
                        modifier = Modifier.padding(8.dp),
                        horizontalArrangement = Arrangement.spacedBy(4.dp),
                        verticalAlignment = Alignment.CenterVertically,
                    ) {
                        XyzPressableSurface(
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
                            shape = XyzShapes.Pill,
                            color = androidx.compose.ui.graphics.Color.Transparent,
                            contentColor = MaterialTheme.colorScheme.onPrimaryContainer,
                        ) {
                            Row(
                                modifier = Modifier.height(56.dp).padding(horizontal = 24.dp),
                                verticalAlignment = Alignment.CenterVertically,
                                horizontalArrangement = Arrangement.spacedBy(8.dp),
                            ) {
                                Icon(
                                    imageVector = XyzIcons.Copy,
                                    contentDescription = null,
                                    modifier = Modifier.size(21.dp),
                                )
                                Text(
                                    text = stringResource(strings.copy),
                                    fontSize = 17.sp,
                                    fontWeight = FontWeight.Bold,
                                )
                            }
                        }
                        XyzPressableSurface(
                            onClick = { runId++ },
                            shape = XyzShapes.Pill,
                            color = MaterialTheme.colorScheme.primary,
                            contentColor = MaterialTheme.colorScheme.onPrimary,
                        ) {
                            Row(
                                modifier = Modifier.height(56.dp).padding(horizontal = 24.dp),
                                verticalAlignment = Alignment.CenterVertically,
                                horizontalArrangement = Arrangement.spacedBy(8.dp),
                            ) {
                                Icon(
                                    imageVector = XyzIcons.Refresh,
                                    contentDescription = null,
                                    modifier = Modifier.size(21.dp),
                                )
                                Text(
                                    text = stringResource(strings.retry),
                                    fontSize = 17.sp,
                                    fontWeight = FontWeight.Bold,
                                )
                            }
                        }
                    }
                }
            }
        },
    ) {
        checks.forEachIndexed { index, check ->
            TerminalCheckRow(
                check = check,
                onToggle = { checks[index] = check.copy(isExpanded = !check.isExpanded) },
                shape = XyzShapes.segmentedItem(index, checks.size),
                containerModifier = Modifier.padding(horizontal = 12.dp),
            )
            if (index != checks.lastIndex) {
                Spacer(modifier = Modifier.height(2.dp))
            }
        }
        Spacer(modifier = Modifier.height(32.dp))
    }
}

/** One expandable terminal-health row; static so screenshot tests can render each status. */
@Composable
fun TerminalCheckRow(
    check: Check,
    onToggle: () -> Unit,
    modifier: Modifier = Modifier,
    shape: Shape = XyzShapes.Card,
    containerModifier: Modifier = Modifier,
) {
    Surface(
        modifier = modifier.then(containerModifier).fillMaxWidth(),
        shape = shape,
        color = MaterialTheme.colorScheme.surfaceContainer,
    ) {
        Column(modifier = Modifier.fillMaxWidth()) {
            Row(
                modifier =
                    Modifier.fillMaxWidth().clickable(onClick = onToggle).padding(horizontal = 16.dp, vertical = 14.dp),
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(16.dp),
            ) {
                StatusIcon(status = check.status)
                Column(modifier = Modifier.weight(1f)) {
                    Text(
                        text = check.label,
                        fontSize = 17.sp,
                        lineHeight = 22.sp,
                        fontWeight = FontWeight.SemiBold,
                        color = MaterialTheme.colorScheme.onSurface,
                    )
                    when (check.status) {
                        CheckStatus.FAILED -> {
                            Text(
                                text = stringResource(strings.failed),
                                fontSize = 13.5.sp,
                                lineHeight = 18.sp,
                                color = MaterialTheme.colorScheme.error,
                            )
                        }
                        CheckStatus.PENDING -> {
                            Text(
                                text = stringResource(strings.pending),
                                fontSize = 13.5.sp,
                                lineHeight = 18.sp,
                                color = MaterialTheme.colorScheme.onSurfaceVariant,
                            )
                        }
                        else -> {}
                    }
                }
                Icon(
                    imageVector = if (check.isExpanded) XyzIcons.ChevronUp else XyzIcons.ChevronRight,
                    contentDescription = stringResource(if (check.isExpanded) strings.collapse else strings.expand),
                    tint = MaterialTheme.colorScheme.onSurfaceVariant,
                    modifier = Modifier.size(22.dp),
                )
            }

            if (check.isExpanded) {
                Box(
                    modifier =
                        Modifier.padding(start = 16.dp, end = 16.dp, bottom = 14.dp)
                            .fillMaxWidth()
                            .clip(RoundedCornerShape(16.dp))
                            .background(MaterialTheme.colorScheme.surfaceContainerLowest)
                            .padding(horizontal = 14.dp, vertical = 12.dp),
                ) {
                    Column {
                        if (check.logs.isEmpty()) {
                            Text(
                                text = stringResource(strings.no_logs),
                                fontSize = 12.sp,
                                lineHeight = 18.sp,
                                color = MaterialTheme.colorScheme.onSurfaceVariant,
                            )
                        } else {
                            check.logs.forEach { log ->
                                Text(
                                    text = if (log.startsWith(">")) log else "> $log",
                                    fontFamily = FontFamily.Monospace,
                                    fontSize = 12.sp,
                                    lineHeight = 18.sp,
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
}

@Composable
private fun StatusIcon(status: CheckStatus) {
    when (status) {
        CheckStatus.PENDING -> {
            val outline = MaterialTheme.colorScheme.outline
            Canvas(modifier = Modifier.size(36.dp)) {
                drawCircle(
                    color = outline,
                    radius = size.minDimension / 2f - 1.dp.toPx(),
                    style =
                        Stroke(
                            width = 2.dp.toPx(),
                            cap = StrokeCap.Round,
                            pathEffect = PathEffect.dashPathEffect(floatArrayOf(4.dp.toPx(), 4.dp.toPx())),
                        ),
                )
            }
        }
        CheckStatus.LOADING -> {
            Box(modifier = Modifier.size(36.dp), contentAlignment = Alignment.Center) {
                LoadingIndicator(
                    modifier = Modifier.size(28.dp),
                    color = MaterialTheme.colorScheme.primary,
                )
            }
        }
        CheckStatus.SUCCESS -> {
            XyzIconTile(
                icon = XyzIcons.Check,
                size = 36.dp,
                iconSize = 20.dp,
                containerColor = MaterialTheme.colorScheme.tertiaryContainer,
                contentColor = MaterialTheme.colorScheme.onTertiaryContainer,
            )
        }
        CheckStatus.FAILED -> {
            XyzIconTile(
                icon = XyzIcons.Close,
                size = 36.dp,
                iconSize = 20.dp,
                containerColor = MaterialTheme.colorScheme.errorContainer,
                contentColor = MaterialTheme.colorScheme.onErrorContainer,
            )
        }
    }
}
