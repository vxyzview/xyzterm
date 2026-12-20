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
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyRow
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.Add
import androidx.compose.material.icons.filled.Close
import androidx.compose.material.icons.filled.KeyboardArrowDown
import androidx.compose.material.icons.filled.KeyboardArrowUp
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.ExperimentalMaterial3ExpressiveApi
import androidx.compose.material3.FilledIconButton
import androidx.compose.material3.FilterChip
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
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import com.xyzterm.activities.terminal.Terminal
import com.xyzterm.resources.strings
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext

/** Deterministic accent per session name, so one shell keeps its color in the strip and the drawer. */
@Composable
internal fun sessionAccent(name: String): Color {
    val scheme = MaterialTheme.colorScheme
    val palette = listOf(scheme.primary, scheme.tertiary, scheme.secondary, scheme.error)
    val index = ((name.hashCode() % palette.size) + palette.size) % palette.size
    return palette[index]
}

/** One-tap session switching above the terminal; the drawer stays for management. */
@Composable
internal fun SessionTabStrip(
    terminalActivity: Terminal,
    scope: CoroutineScope,
    onNewSession: () -> Unit,
) {
    val service = terminalActivity.sessionBinder?.get()?.getService() ?: return
    val sessions = service.sessionList
    if (sessions.size < 2) return
    val current = service.currentSession.value
    val listState = rememberLazyListState()

    LaunchedEffect(current, sessions.size) {
        val index = sessions.indexOf(current)
        if (index >= 0) listState.animateScrollToItem(index)
    }

    LazyRow(
        state = listState,
        modifier = Modifier.fillMaxWidth(),
        contentPadding = PaddingValues(horizontal = 12.dp, vertical = 4.dp),
        horizontalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        items(sessions, key = { "session:$it" }) { sessionId ->
            val selected = sessionId == current
            FilterChip(
                selected = selected,
                onClick = {
                    if (!selected) scope.launch { terminalActivity.changeSession(sessionId) }
                },
                label = { Text(sessionId, maxLines = 1, overflow = TextOverflow.Ellipsis) },
                leadingIcon = {
                    Box(modifier = Modifier.size(8.dp).background(sessionAccent(sessionId), CircleShape))
                },
                shape = MaterialTheme.shapes.extraLarge,
            )
        }
        item(key = "__new_session__") {
            FilledIconButton(onClick = onNewSession, shape = CircleShape, modifier = Modifier.size(40.dp)) {
                Icon(Icons.Default.Add, stringResource(strings.add_session))
            }
        }
    }
}

internal data class PaletteAction(
    val icon: ImageVector,
    val label: String,
    val onClick: () -> Unit,
)

/** Bottom-sheet action list: everything the terminal can do without leaving it. */
@Composable
internal fun CommandPaletteSheet(
    onDismiss: () -> Unit,
    actions: List<PaletteAction>,
) {
    ModalBottomSheet(onDismissRequest = onDismiss) {
        Column(
            modifier = Modifier.fillMaxWidth().padding(bottom = 28.dp),
            verticalArrangement = Arrangement.spacedBy(2.dp),
        ) {
            Text(
                text = stringResource(strings.actions),
                style = MaterialTheme.typography.headlineSmall,
                fontWeight = FontWeight.ExtraBold,
                modifier = Modifier.padding(horizontal = 24.dp, vertical = 12.dp),
            )
            actions.forEach { action ->
                Surface(
                    onClick = action.onClick,
                    shape = MaterialTheme.shapes.large,
                    color = Color.Transparent,
                    modifier = Modifier.fillMaxWidth().padding(horizontal = 12.dp),
                ) {
                    Row(
                        modifier = Modifier.padding(horizontal = 12.dp, vertical = 10.dp),
                        verticalAlignment = Alignment.CenterVertically,
                    ) {
                        Surface(
                            shape = MaterialTheme.shapes.medium,
                            color = MaterialTheme.colorScheme.secondaryContainer,
                            modifier = Modifier.size(40.dp),
                        ) {
                            Icon(
                                imageVector = action.icon,
                                contentDescription = null,
                                modifier = Modifier.padding(10.dp),
                                tint = MaterialTheme.colorScheme.onSecondaryContainer,
                            )
                        }
                        Spacer(modifier = Modifier.width(14.dp))
                        Text(
                            text = action.label,
                            style = MaterialTheme.typography.titleMedium,
                            fontWeight = FontWeight.SemiBold,
                        )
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
    val needle = query.lowercase()
    return text
        .lineSequence()
        .mapIndexedNotNull { lineIndex, line ->
            if (line.contains(needle, ignoreCase = true)) lineIndex - active else null
        }
        .toList()
}

/** Search bar for the scrollback; jumps the view to each matching row. */
@Composable
internal fun ScrollbackSearchBar(onDismiss: () -> Unit) {
    var query by rememberSaveable { mutableStateOf("") }
    var matches by remember { mutableStateOf(emptyList<Int>()) }
    var index by remember { mutableIntStateOf(0) }

    fun jump(delta: Int) {
        if (matches.isEmpty()) return
        index = ((index + delta) % matches.size + matches.size) % matches.size
        val view = terminalView.get() ?: return
        val emulator = view.mEmulator ?: return
        val active = emulator.getScreen().getActiveTranscriptRows()
        view.setTopRow((matches[index] - 1).coerceIn(-active, emulator.mRows - 1))
    }

    LaunchedEffect(query) {
        // Debounce: the transcript can be megabytes and this recomputes per keystroke.
        delay(150)
        val screen = terminalView.get()?.mEmulator?.getScreen()
        if (screen == null || query.length < 2) {
            matches = emptyList()
        } else {
            // Snapshot on the UI thread, scan off it: the search is O(scrollback)
            // and used to run on main.
            val text = screen.getTranscriptText()
            val active = screen.getActiveTranscriptRows()
            matches = withContext(Dispatchers.Default) { findScrollbackMatches(text, active, query) }
        }
        index = 0
    }

    Surface(
        modifier = Modifier.fillMaxWidth().padding(horizontal = 12.dp, vertical = 6.dp),
        shape = MaterialTheme.shapes.extraLarge,
        color = MaterialTheme.colorScheme.surfaceContainerHigh,
        tonalElevation = 2.dp,
    ) {
        Row(
            modifier = Modifier.padding(start = 16.dp, end = 2.dp).heightIn(min = 56.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            TextField(
                value = query,
                onValueChange = { query = it },
                modifier = Modifier.weight(1f),
                placeholder = { Text(stringResource(strings.search_scrollback)) },
                singleLine = true,
                colors =
                    TextFieldDefaults.colors(
                        focusedContainerColor = Color.Transparent,
                        unfocusedContainerColor = Color.Transparent,
                        focusedIndicatorColor = Color.Transparent,
                        unfocusedIndicatorColor = Color.Transparent,
                    ),
                keyboardOptions = KeyboardOptions(imeAction = ImeAction.Search),
                keyboardActions = KeyboardActions(onSearch = { jump(1) }),
            )
            if (matches.isNotEmpty()) {
                Text(
                    text = "${index + 1}/${matches.size}",
                    style = MaterialTheme.typography.labelMedium,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                )
            }
            IconButton(onClick = { jump(-1) }, enabled = matches.isNotEmpty()) {
                Icon(Icons.Default.KeyboardArrowUp, stringResource(strings.previous))
            }
            IconButton(onClick = { jump(1) }, enabled = matches.isNotEmpty()) {
                Icon(Icons.Default.KeyboardArrowDown, stringResource(strings.next))
            }
            IconButton(onClick = onDismiss) {
                Icon(Icons.Default.Close, stringResource(strings.close))
            }
        }
    }
}
