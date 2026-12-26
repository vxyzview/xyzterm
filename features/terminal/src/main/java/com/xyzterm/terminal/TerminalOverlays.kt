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
import androidx.compose.material.icons.filled.Search
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.ExperimentalMaterial3ExpressiveApi
import androidx.compose.material3.FilledIconButton
import androidx.compose.material3.FilterChip
import androidx.compose.material3.FilterChipDefaults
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
import androidx.compose.ui.graphics.vector.rememberVectorPainter
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import com.xyzterm.activities.terminal.Terminal
import com.xyzterm.components.EmptyState
import com.xyzterm.components.Keycap
import com.xyzterm.components.OnboardingPromptGlyph
import com.xyzterm.components.compose.utils.XyzShapes
import com.xyzterm.components.compose.utils.cardBorder
import com.xyzterm.components.compose.utils.pressScale
import com.xyzterm.icons.XyzIcon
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
    val palette = listOf(scheme.primary, scheme.tertiary, scheme.secondary)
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
        contentPadding = PaddingValues(horizontal = 16.dp, vertical = 6.dp),
        horizontalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        items(sessions, key = { "session:$it" }) { sessionId ->
            val selected = sessionId == current
            FilterChip(
                selected = selected,
                onClick = {
                    if (!selected) scope.launch { terminalActivity.changeSession(sessionId) }
                },
                label = {
                    Text(
                        text = sessionId,
                        style = MaterialTheme.typography.labelLarge,
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis,
                    )
                },
                leadingIcon = {
                    Box(modifier = Modifier.size(8.dp).background(sessionAccent(sessionId), CircleShape))
                },
                shape = XyzShapes.Pill,
                colors =
                    FilterChipDefaults.filterChipColors(
                        containerColor = MaterialTheme.colorScheme.surfaceContainerHigh,
                        labelColor = MaterialTheme.colorScheme.onSurfaceVariant,
                        selectedContainerColor = MaterialTheme.colorScheme.primaryContainer,
                        selectedLabelColor = MaterialTheme.colorScheme.onPrimaryContainer,
                        selectedLeadingIconColor = MaterialTheme.colorScheme.onPrimaryContainer,
                    ),
            )
        }
        item(key = "__new_session__") {
            FilledIconButton(onClick = onNewSession, shape = XyzShapes.Pill, modifier = Modifier.size(40.dp)) {
                Icon(Icons.Default.Add, stringResource(strings.add_session))
            }
        }
    }
}

data class PaletteAction(
    val icon: com.xyzterm.icons.Icon,
    val label: String,
    val shortcut: String? = null,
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
    ) {
        CommandPaletteContent(actions)
    }
}

/** The action list itself, without the bottom-sheet window, so it can be previewed and screenshot-tested. */
@Composable
fun CommandPaletteContent(actions: List<PaletteAction>) {
    var query by rememberSaveable { mutableStateOf("") }
    val filtered =
        if (query.isBlank()) {
            actions
        } else {
            actions.filter { it.label.contains(query.trim(), ignoreCase = true) }
        }
    Column(
        modifier = Modifier.fillMaxWidth().padding(bottom = 28.dp),
        verticalArrangement = Arrangement.spacedBy(12.dp),
    ) {
        Row(
            modifier = Modifier.padding(start = 24.dp, end = 24.dp, top = 4.dp),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(14.dp),
        ) {
            Surface(
                modifier = Modifier.size(48.dp),
                shape = XyzShapes.cookieShape(),
                color = MaterialTheme.colorScheme.primaryContainer,
                contentColor = MaterialTheme.colorScheme.onPrimaryContainer,
            ) {
                Box(contentAlignment = Alignment.Center) {
                    OnboardingPromptGlyph(
                        modifier = Modifier.size(26.dp),
                        color = MaterialTheme.colorScheme.onPrimaryContainer,
                    )
                }
            }
            Text(
                text = stringResource(strings.actions),
                style = MaterialTheme.typography.headlineSmall,
                fontWeight = FontWeight.Bold,
            )
        }
        TextField(
            value = query,
            onValueChange = { query = it },
            modifier = Modifier.fillMaxWidth().padding(horizontal = 16.dp).testTag("command-palette-search"),
            placeholder = { Text(stringResource(strings.search_actions)) },
            leadingIcon = { Icon(Icons.Default.Search, contentDescription = null) },
            trailingIcon = {
                if (query.isNotEmpty()) {
                    IconButton(onClick = { query = "" }) {
                        Icon(Icons.Default.Close, contentDescription = stringResource(strings.close))
                    }
                }
            },
            singleLine = true,
            shape = XyzShapes.Field,
            colors =
                TextFieldDefaults.colors(
                    focusedContainerColor = MaterialTheme.colorScheme.surfaceContainerHigh,
                    unfocusedContainerColor = MaterialTheme.colorScheme.surfaceContainerHigh,
                    focusedIndicatorColor = Color.Transparent,
                    unfocusedIndicatorColor = Color.Transparent,
                ),
        )
        if (filtered.isEmpty()) {
            EmptyState(
                painter = rememberVectorPainter(Icons.Default.Search),
                text = stringResource(strings.no_actions_found),
                actionLabel = stringResource(strings.clear_search),
                onAction = { query = "" },
            )
        } else {
            Column(
                modifier = Modifier.fillMaxWidth().padding(horizontal = 16.dp),
                verticalArrangement = Arrangement.spacedBy(8.dp),
            ) {
                filtered.forEach { action ->
                    Surface(
                        onClick = action.onClick,
                        shape = XyzShapes.CardSmall,
                        color = MaterialTheme.colorScheme.surfaceContainer,
                        border = cardBorder(),
                        modifier = Modifier.fillMaxWidth().pressScale(),
                    ) {
                        Row(
                            modifier = Modifier.padding(horizontal = 14.dp, vertical = 12.dp),
                            verticalAlignment = Alignment.CenterVertically,
                        ) {
                            Surface(
                                shape = XyzShapes.cookieShape(),
                                color = MaterialTheme.colorScheme.secondaryContainer,
                                modifier = Modifier.size(44.dp),
                            ) {
                                XyzIcon(
                                    icon = action.icon,
                                    contentDescription = null,
                                    modifier = Modifier.padding(11.dp),
                                    tint = MaterialTheme.colorScheme.onSecondaryContainer,
                                )
                            }
                            Spacer(modifier = Modifier.width(14.dp))
                            Text(
                                text = action.label,
                                style = MaterialTheme.typography.titleMedium,
                                fontWeight = FontWeight.SemiBold,
                                modifier = Modifier.weight(1f),
                                maxLines = 1,
                                overflow = TextOverflow.Ellipsis,
                            )
                            if (!action.shortcut.isNullOrBlank()) {
                                Keycap(text = action.shortcut, modifier = Modifier.padding(start = 8.dp))
                            }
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
            // The emulator is main-thread only (TerminalView resizes the buffer from
            // onSizeChanged), so take the snapshot here and scan the copy off the UI thread.
            val (text, active) = screen.getTranscriptText() to screen.getActiveTranscriptRows()
            matches =
                withContext(Dispatchers.Default) {
                    findScrollbackMatches(text, active, query)
                }
        }
        index = 0
    }

    Surface(
        modifier = Modifier.fillMaxWidth().padding(horizontal = 12.dp, vertical = 6.dp),
        shape = XyzShapes.Field,
        color = MaterialTheme.colorScheme.surfaceContainerHigh,
        border = cardBorder(),
    ) {
        Row(
            modifier = Modifier.padding(start = 16.dp, end = 4.dp).heightIn(min = 56.dp),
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
                Surface(
                    shape = XyzShapes.Pill,
                    color = MaterialTheme.colorScheme.secondaryContainer,
                    contentColor = MaterialTheme.colorScheme.onSecondaryContainer,
                ) {
                    Text(
                        text = "${index + 1}/${matches.size}",
                        style = MaterialTheme.typography.labelMedium,
                        modifier = Modifier.padding(horizontal = 10.dp, vertical = 4.dp),
                    )
                }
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
