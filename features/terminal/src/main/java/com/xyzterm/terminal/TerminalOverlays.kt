@file:OptIn(ExperimentalMaterial3Api::class, ExperimentalMaterial3ExpressiveApi::class)

package com.xyzterm.terminal

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyRow
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.ExperimentalMaterial3ExpressiveApi
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.ModalBottomSheet
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextField
import androidx.compose.material3.TextFieldDefaults
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import com.xyzterm.activities.terminal.Terminal
import com.xyzterm.components.compose.m3.XyzPressableSurface
import com.xyzterm.components.compose.m3.XyzSearchField
import com.xyzterm.components.compose.m3.rowTitle
import com.xyzterm.components.compose.utils.XyzShapes
import com.xyzterm.icons.Icon
import com.xyzterm.icons.XyzIcon
import com.xyzterm.icons.XyzIcons
import com.xyzterm.resources.strings
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.currentCoroutineContext
import kotlinx.coroutines.delay
import kotlinx.coroutines.ensureActive
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext

/** Deterministic accent per session name, so one shell keeps its color in the strip and the drawer. */
@Composable
internal fun sessionAccent(name: String): Color {
    val scheme = MaterialTheme.colorScheme
    val palette = listOf(scheme.tertiary, scheme.onSurfaceVariant, scheme.secondary, scheme.error)
    val index = ((name.hashCode() % palette.size) + palette.size) % palette.size
    return palette[index]
}

/** One tab's outer/inner corner shape: the selected tab is always a 20 dp capsule. */
private fun tabShape(index: Int, count: Int, selected: Boolean): RoundedCornerShape =
    when {
        selected -> RoundedCornerShape(20.dp)
        count <= 1 -> RoundedCornerShape(20.dp)
        index == 0 -> RoundedCornerShape(topStart = 20.dp, bottomStart = 20.dp, topEnd = 8.dp, bottomEnd = 8.dp)
        index == count - 1 -> RoundedCornerShape(topStart = 8.dp, bottomStart = 8.dp, topEnd = 20.dp, bottomEnd = 20.dp)
        else -> RoundedCornerShape(8.dp)
    }

/** Session switcher above the terminal, as connected pills on surfaceContainerHigh. */
@Composable
internal fun SessionTabStrip(
    terminalActivity: Terminal,
    scope: CoroutineScope,
) {
    val service = terminalActivity.sessionBinder?.get()?.getService() ?: return
    val sessions = service.sessionList
    if (sessions.isEmpty()) return
    val current = service.currentSession.value
    val listState = rememberLazyListState()

    LaunchedEffect(current, sessions.size) {
        val index = sessions.indexOf(current)
        if (index >= 0) listState.animateScrollToItem(index)
    }

    LazyRow(
        state = listState,
        modifier = Modifier.fillMaxWidth(),
        contentPadding = PaddingValues(start = 12.dp, end = 12.dp, bottom = 8.dp),
        horizontalArrangement = Arrangement.spacedBy(2.dp),
    ) {
        items(sessions.size, key = { "session:${sessions[it]}" }) { index ->
            val sessionId = sessions[index]
            val selected = sessionId == current
            val dotColor = if (selected) MaterialTheme.colorScheme.onPrimary else sessionAccent(sessionId)
            XyzPressableSurface(
                onClick = {
                    if (!selected) scope.launch { terminalActivity.changeSession(sessionId) }
                },
                modifier = Modifier.height(40.dp),
                shape = tabShape(index, sessions.size, selected),
                pressedShape = RoundedCornerShape(12.dp),
                color =
                    if (selected) {
                        MaterialTheme.colorScheme.primary
                    } else {
                        MaterialTheme.colorScheme.surfaceContainerHigh
                    },
                contentColor =
                    if (selected) {
                        MaterialTheme.colorScheme.onPrimary
                    } else {
                        MaterialTheme.colorScheme.onSurface
                    },
            ) {
                Row(
                    modifier = Modifier.height(40.dp).padding(horizontal = 18.dp),
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(8.dp),
                ) {
                    Box(modifier = Modifier.size(8.dp).background(dotColor, RoundedCornerShape(4.dp)))
                    Text(
                        text = sessionId,
                        fontSize = 14.sp,
                        fontWeight = if (selected) FontWeight.ExtraBold else FontWeight.SemiBold,
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis,
                    )
                }
            }
        }
    }
}

data class PaletteAction(
    val icon: Icon,
    val label: String,
    val shortcut: String? = null,
    val showsChevron: Boolean = false,
    val onClick: () -> Unit,
)

/** Bottom-sheet action list: everything the terminal can do without leaving it. */
@Composable
internal fun CommandPaletteSheet(
    onDismiss: () -> Unit,
    actions: List<PaletteAction>,
) {
    ModalBottomSheet(
        onDismissRequest = onDismiss,
        shape = XyzShapes.Sheet,
        containerColor = MaterialTheme.colorScheme.surfaceContainerLow,
        dragHandle = {
            Box(modifier = Modifier.fillMaxWidth().padding(top = 14.dp), contentAlignment = Alignment.Center) {
                Box(
                    modifier =
                        Modifier.size(width = 32.dp, height = 4.dp)
                            .background(MaterialTheme.colorScheme.outline, RoundedCornerShape(2.dp)),
                )
            }
        },
    ) {
        CommandPaletteContent(actions)
    }
}

/** The action list itself, without the bottom-sheet window, so it can be previewed and screenshot-tested. */
@Composable
fun CommandPaletteContent(actions: List<PaletteAction>) {
    var query by rememberSaveable { mutableStateOf("") }
    val trimmed = query.trim()
    val searching = trimmed.isNotEmpty()
    val filtered = if (!searching) actions else actions.filter { it.label.contains(trimmed, ignoreCase = true) }
    val quickActions = if (!searching) actions.take(3) else emptyList()
    val listActions = if (!searching) actions.drop(3) else filtered

    Column(
        modifier = Modifier.fillMaxWidth().verticalScroll(rememberScrollState()).padding(bottom = 16.dp),
        verticalArrangement = Arrangement.spacedBy(0.dp),
    ) {
        Text(
            text = stringResource(strings.actions),
            style = MaterialTheme.typography.headlineSmall.copy(fontSize = 26.sp, lineHeight = 30.sp),
            fontWeight = FontWeight.ExtraBold,
            modifier = Modifier.padding(start = 24.dp, end = 24.dp, bottom = 14.dp),
        )
        XyzSearchField(
            value = query,
            onValueChange = { query = it },
            placeholder = stringResource(strings.search_actions),
            onClear = { query = "" },
            testTag = "command-palette-search",
            modifier = Modifier.padding(horizontal = 12.dp).padding(bottom = 10.dp),
        )

        if (quickActions.isNotEmpty()) {
            Row(
                modifier = Modifier.fillMaxWidth().padding(horizontal = 12.dp).padding(bottom = 10.dp),
                horizontalArrangement = Arrangement.spacedBy(3.dp),
            ) {
                quickActions.forEachIndexed { index, action ->
                    val shape =
                        when {
                            quickActions.size == 1 -> RoundedCornerShape(28.dp)
                            index == 0 ->
                                RoundedCornerShape(
                                    topStart = 28.dp,
                                    bottomStart = 28.dp,
                                    topEnd = 12.dp,
                                    bottomEnd = 12.dp,
                                )
                            index == quickActions.lastIndex ->
                                RoundedCornerShape(
                                    topStart = 12.dp,
                                    bottomStart = 12.dp,
                                    topEnd = 28.dp,
                                    bottomEnd = 28.dp,
                                )
                            else -> RoundedCornerShape(12.dp)
                        }
                    val primary = index == 0
                    XyzPressableSurface(
                        onClick = action.onClick,
                        modifier = Modifier.weight(1f).height(96.dp),
                        shape = shape,
                        pressedShape = RoundedCornerShape(12.dp),
                        color =
                            if (primary) {
                                MaterialTheme.colorScheme.primary
                            } else {
                                MaterialTheme.colorScheme.secondaryContainer
                            },
                        contentColor =
                            if (primary) {
                                MaterialTheme.colorScheme.onPrimary
                            } else {
                                MaterialTheme.colorScheme.onSecondaryContainer
                            },
                    ) {
                        Column(
                            modifier = Modifier.padding(horizontal = 4.dp),
                            horizontalAlignment = Alignment.CenterHorizontally,
                            verticalArrangement = Arrangement.spacedBy(6.dp, Alignment.CenterVertically),
                        ) {
                            XyzIcon(
                                icon = action.icon,
                                modifier = Modifier.size(28.dp),
                                contentDescription = null,
                                tint =
                                    if (primary) MaterialTheme.colorScheme.onPrimary
                                    else MaterialTheme.colorScheme.onSecondaryContainer,
                            )
                            Text(
                                text = action.label,
                                fontSize = 13.sp,
                                fontWeight = FontWeight.Bold,
                                maxLines = 1,
                                overflow = TextOverflow.Ellipsis,
                            )
                            Text(
                                text = action.shortcut ?: "\u00A0",
                                fontSize = 10.sp,
                                fontWeight = FontWeight.SemiBold,
                                fontFamily = FontFamily.Monospace,
                                color =
                                    (if (primary) MaterialTheme.colorScheme.onPrimary
                                        else MaterialTheme.colorScheme.onSecondaryContainer)
                                        .copy(alpha = 0.85f),
                                maxLines = 1,
                                overflow = TextOverflow.Ellipsis,
                            )
                        }
                    }
                }
            }
        }

        if (listActions.isEmpty() && searching) {
            Text(
                text = stringResource(strings.no_actions_found),
                style = MaterialTheme.typography.bodyMedium,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
                modifier = Modifier.padding(horizontal = 24.dp, vertical = 12.dp),
            )
        }

        Column(
            modifier = Modifier.fillMaxWidth().padding(horizontal = 12.dp),
            verticalArrangement = Arrangement.spacedBy(2.dp),
        ) {
            listActions.forEachIndexed { index, action ->
                val shape = XyzShapes.segmentedItem(index, listActions.size)
                XyzPressableSurface(
                    onClick = action.onClick,
                    modifier = Modifier.fillMaxWidth(),
                    shape = shape,
                    pressedShape = RoundedCornerShape(12.dp),
                    color = MaterialTheme.colorScheme.surfaceContainer,
                ) {
                    Row(
                        modifier = Modifier.heightIn(min = 64.dp).padding(horizontal = 16.dp, vertical = 14.dp),
                        verticalAlignment = Alignment.CenterVertically,
                    ) {
                        Surface(
                            shape = XyzShapes.cookieShape(),
                            color = MaterialTheme.colorScheme.secondaryContainer,
                            modifier = Modifier.size(40.dp),
                        ) {
                            Box(contentAlignment = Alignment.Center) {
                                XyzIcon(
                                    icon = action.icon,
                                    modifier = Modifier.size(20.dp),
                                    contentDescription = null,
                                    tint = MaterialTheme.colorScheme.onSecondaryContainer,
                                )
                            }
                        }
                        Spacer(modifier = Modifier.width(16.dp))
                        Text(
                            text = action.label,
                            style = MaterialTheme.typography.rowTitle,
                            modifier = Modifier.weight(1f),
                            maxLines = 1,
                            overflow = TextOverflow.Ellipsis,
                        )
                        if (action.showsChevron) {
                            Icon(
                                imageVector = XyzIcons.ChevronRight,
                                contentDescription = null,
                                tint = MaterialTheme.colorScheme.onSurfaceVariant,
                                modifier = Modifier.size(22.dp),
                            )
                        }
                    }
                }
            }
        }
    }
}

/**
 * Rows (external coordinates) containing [query], oldest first. External row 0 is the first visible screen line;
 * transcript lines above it are negative, matching [com.termux.view.TerminalView.setTopRow].
 *
 * [text] is the transcript and [active] its active rows, so the scan runs off the UI thread on a snapshot.
 */
internal fun findScrollbackMatches(
    text: String,
    active: Int,
    query: String,
): List<Int> {
    return text
        .lineSequence()
        .mapIndexedNotNull { lineIndex, line ->
            if (line.contains(query, ignoreCase = true)) lineIndex - active else null
        }
        .toList()
}

/** Same scan as [findScrollbackMatches], with a cancellation checkpoint per line. */
internal suspend fun findScrollbackMatchesCancellable(
    text: String,
    active: Int,
    query: String,
): List<Int> {
    val matches = ArrayList<Int>()
    var lineIndex = 0
    text.lineSequence().forEach { line ->
        currentCoroutineContext().ensureActive()
        if (line.contains(query, ignoreCase = true)) matches += lineIndex - active
        lineIndex++
    }
    return matches
}

/** Search bar for the scrollback; jumps the view to each matching row. */
@Composable
internal fun ScrollbackSearchBar(onDismiss: () -> Unit) {
    var query by rememberSaveable { mutableStateOf("") }
    var matches by remember { mutableStateOf(emptyList<Int>()) }
    var index by remember { mutableIntStateOf(0) }
    // The emulator is main-thread only, so copy the transcript once when the bar opens instead of
    // re-copying the whole scrollback on every keystroke.
    val snapshot =
        remember {
            terminalView.get()?.mEmulator?.getScreen()?.let { screen ->
                screen.getTranscriptText() to screen.getActiveTranscriptRows()
            }
        }

    fun jump(delta: Int) {
        if (matches.isEmpty()) return
        index = ((index + delta) % matches.size + matches.size) % matches.size
        val view = terminalView.get() ?: return
        val emulator = view.mEmulator ?: return
        val active = emulator.getScreen().getActiveTranscriptRows()
        view.setTopRow((matches[index] - 1).coerceIn(-active, emulator.mRows - 1))
    }

    LaunchedEffect(query, snapshot) {
        // Debounce: the transcript can be megabytes and this recomputes per keystroke.
        delay(150)
        if (snapshot == null || query.length < 2) {
            matches = emptyList()
        } else {
            val (text, active) = snapshot
            matches =
                withContext(Dispatchers.Default) {
                    findScrollbackMatchesCancellable(text, active, query)
                }
        }
        index = 0
    }

    Surface(
        modifier = Modifier.fillMaxWidth().padding(horizontal = 12.dp).padding(bottom = 8.dp),
        shape = RoundedCornerShape(32.dp),
        color = MaterialTheme.colorScheme.surfaceContainerHigh,
        contentColor = MaterialTheme.colorScheme.onSurface,
    ) {
        Row(
            modifier = Modifier.padding(start = 18.dp, end = 8.dp).height(64.dp),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(4.dp),
        ) {
            Icon(
                imageVector = XyzIcons.Search,
                contentDescription = null,
                tint = MaterialTheme.colorScheme.onSurfaceVariant,
                modifier = Modifier.size(22.dp),
            )
            TextField(
                value = query,
                onValueChange = { query = it },
                modifier = Modifier.weight(1f),
                placeholder = {
                    Text(
                        text = stringResource(strings.search_scrollback),
                        fontSize = 17.sp,
                        fontWeight = FontWeight.SemiBold,
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                    )
                },
                singleLine = true,
                textStyle =
                    MaterialTheme.typography.bodyLarge.copy(
                        fontSize = 17.sp,
                        fontWeight = FontWeight.SemiBold,
                        color = MaterialTheme.colorScheme.onSurface,
                    ),
                colors =
                    TextFieldDefaults.colors(
                        focusedContainerColor = Color.Transparent,
                        unfocusedContainerColor = Color.Transparent,
                        focusedIndicatorColor = Color.Transparent,
                        unfocusedIndicatorColor = Color.Transparent,
                        cursorColor = MaterialTheme.colorScheme.primary,
                    ),
            )
            if (matches.isNotEmpty()) {
                Text(
                    text = "${index + 1}/${matches.size}",
                    fontSize = 13.sp,
                    fontWeight = FontWeight.Bold,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                    modifier = Modifier.padding(horizontal = 6.dp),
                )
            }
            IconButton(onClick = { jump(-1) }, enabled = matches.isNotEmpty(), modifier = Modifier.size(40.dp)) {
                Icon(
                    XyzIcons.ChevronUp,
                    stringResource(strings.previous),
                    modifier = Modifier.size(22.dp),
                    tint = MaterialTheme.colorScheme.onSurfaceVariant,
                )
            }
            IconButton(onClick = { jump(1) }, enabled = matches.isNotEmpty(), modifier = Modifier.size(40.dp)) {
                Icon(
                    XyzIcons.ChevronDown,
                    stringResource(strings.next),
                    modifier = Modifier.size(22.dp),
                    tint = MaterialTheme.colorScheme.onSurfaceVariant,
                )
            }
            XyzPressableSurface(
                onClick = onDismiss,
                modifier = Modifier.size(44.dp),
                shape = XyzShapes.Pill,
                pressedShape = RoundedCornerShape(12.dp),
                color = MaterialTheme.colorScheme.secondaryContainer,
                contentColor = MaterialTheme.colorScheme.onSecondaryContainer,
            ) {
                Box(contentAlignment = Alignment.Center) {
                    Icon(
                        imageVector = XyzIcons.Close,
                        contentDescription = stringResource(strings.close),
                        modifier = Modifier.size(22.dp),
                    )
                }
            }
        }
    }
}
