package com.xyzterm.terminal

import android.view.KeyEvent
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.pager.HorizontalPager
import androidx.compose.foundation.pager.rememberPagerState
import androidx.compose.foundation.selection.selectable
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.filled.Send
import androidx.compose.material3.FilledIconButton
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextField
import androidx.compose.material3.TextFieldDefaults
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.toArgb
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.unit.dp
import androidx.compose.ui.viewinterop.AndroidView
import com.xyzterm.components.compose.utils.XyzShapes
import com.xyzterm.resources.strings
import com.xyzterm.settings.DEFAULT_TERMINAL_EXTRA_KEYS
import com.xyzterm.settings.Settings
import com.xyzterm.terminal.virtualkeys.VirtualKeysConstants
import com.xyzterm.terminal.virtualkeys.VirtualKeysInfo
import com.xyzterm.terminal.virtualkeys.VirtualKeysListener
import com.xyzterm.terminal.virtualkeys.VirtualKeysView
import com.xyzterm.utils.toast
import java.lang.ref.WeakReference
import kotlinx.coroutines.launch

/**
 * The two-page input area under the terminal: page 0 is the extra-keys row, page 1 a quick text-input field. Swipe
 * between them, or use the two expressive pill tabs below the pager.
 */
@Composable
fun ExtraKeysPager(onSurfaceColor: Int) {
    // Height derives from the key-row count so each key keeps a >=48dp touch
    // target (a11y minimum): 52dp per row minus the 2dp gap around each key.
    // The default matrix has 2 rows -> 104dp; landscape also grows instead of
    // collapsing. The input page uses the same height so the two pager pages align.
    //
    // Parse the extra-keys matrix once per settings change, not on every
    // recomposition (the JSONArray constructor is slow enough to jank the
    // terminal screen when sessions/theme/state churn).
    val extraKeysRowCount =
        remember(Settings.terminal_extra_keys) {
            runCatching { org.json.JSONArray(Settings.terminal_extra_keys).length() }.getOrElse { 2 }
        }
    // Hidden entirely when disabled or the matrix is empty — an empty row
    // would still reserve space and a swipe zone.
    val showExtraKeys = Settings.terminal_show_extra_keys && extraKeysRowCount > 0
    if (!showExtraKeys) return

    val pagerState = rememberPagerState(pageCount = { 2 })
    val scope = rememberCoroutineScope()
    val keyRowHeight = (extraKeysRowCount * 52).coerceAtLeast(52).dp
    val extraKeysLabel = stringResource(strings.extra_keys)
    val keyBackground = MaterialTheme.colorScheme.surfaceContainerHigh.toArgb()
    val keyPressed = MaterialTheme.colorScheme.primaryContainer.toArgb()

    Column(Modifier.fillMaxWidth()) {
        HorizontalPager(
            state = pagerState,
            modifier = Modifier.fillMaxWidth().height(keyRowHeight),
        ) { page ->
            when (page) {
                0 -> {
                    // Tracks the last key matrix applied to the view so the update
                    // block only reloads when the setting actually changed.
                    var appliedExtraKeys by remember { mutableStateOf(Settings.terminal_extra_keys) }
                    AndroidView(
                        factory = { context ->
                            VirtualKeysView(context, null).apply {
                                virtualKeysView = WeakReference(this)
                                virtualKeysViewClient =
                                    terminalView.get()?.mTermSession?.let { VirtualKeysListener(it) }

                                setButtonColors(onSurfaceColor, onSurfaceColor, keyBackground, keyPressed)

                                runCatching {
                                    reload(
                                        VirtualKeysInfo(
                                            Settings.terminal_extra_keys,
                                            "",
                                            VirtualKeysConstants.CONTROL_CHARS_ALIASES,
                                        ),
                                    )
                                }
                                    .onFailure {
                                        toast(strings.invalid_terminal_extra_keys)
                                        reload(
                                            VirtualKeysInfo(
                                                DEFAULT_TERMINAL_EXTRA_KEYS,
                                                "",
                                                VirtualKeysConstants.CONTROL_CHARS_ALIASES,
                                            ),
                                        )
                                    }
                            }
                        },
                        update = { view ->
                            val current = Settings.terminal_extra_keys
                            if (current != appliedExtraKeys) {
                                appliedExtraKeys = current
                                runCatching {
                                    view.reload(
                                        VirtualKeysInfo(current, "", VirtualKeysConstants.CONTROL_CHARS_ALIASES),
                                    )
                                }
                                    .onFailure {
                                        toast(strings.invalid_terminal_extra_keys)
                                        view.reload(
                                            VirtualKeysInfo(
                                                DEFAULT_TERMINAL_EXTRA_KEYS,
                                                "",
                                                VirtualKeysConstants.CONTROL_CHARS_ALIASES,
                                            ),
                                        )
                                    }
                            }
                        },
                        modifier =
                            Modifier.fillMaxWidth().height(keyRowHeight).semantics {
                                contentDescription = extraKeysLabel
                            },
                    )
                }

                1 -> {
                    var text by rememberSaveable { mutableStateOf("") }
                    val focusRequester = remember { FocusRequester() }

                    fun send() {
                        if (text.isEmpty()) {
                            // Dispatch enter key events if text is empty
                            val eventDown = KeyEvent(KeyEvent.ACTION_DOWN, KeyEvent.KEYCODE_ENTER)
                            val eventUp = KeyEvent(KeyEvent.ACTION_UP, KeyEvent.KEYCODE_ENTER)
                            terminalView.get()?.dispatchKeyEvent(eventDown)
                            terminalView.get()?.dispatchKeyEvent(eventUp)
                        } else {
                            terminalView.get()?.currentSession?.write(text)
                            text = ""
                        }
                    }

                    Box(
                        modifier = Modifier.fillMaxWidth().height(keyRowHeight).padding(horizontal = 12.dp),
                        contentAlignment = Alignment.Center,
                    ) {
                        TextField(
                            value = text,
                            onValueChange = { text = it },
                            maxLines = 1,
                            singleLine = true,
                            label = { Text(text = stringResource(strings.input)) },
                            shape = XyzShapes.Field,
                            colors =
                                TextFieldDefaults.colors(
                                    focusedContainerColor = MaterialTheme.colorScheme.surfaceContainerHigh,
                                    unfocusedContainerColor = MaterialTheme.colorScheme.surfaceContainerHigh,
                                    focusedIndicatorColor = Color.Transparent,
                                    unfocusedIndicatorColor = Color.Transparent,
                                ),
                            trailingIcon = {
                                FilledIconButton(
                                    onClick = { send() },
                                    modifier = Modifier.padding(end = 6.dp),
                                ) {
                                    Icon(
                                        imageVector = Icons.AutoMirrored.Filled.Send,
                                        contentDescription = stringResource(strings.send),
                                        modifier = Modifier.size(20.dp),
                                    )
                                }
                            },
                            keyboardOptions = KeyboardOptions(imeAction = ImeAction.Done),
                            keyboardActions = KeyboardActions(onDone = { send() }),
                            modifier = Modifier.fillMaxWidth().heightIn(min = 56.dp).focusRequester(focusRequester),
                        )
                    }

                    LaunchedEffect(Unit) { focusRequester.requestFocus() }
                }
            }
        }

        // Two labeled pill tabs that mirror the pager: much clearer than dots, and tappable on their own.
        Row(
            modifier = Modifier.fillMaxWidth().padding(horizontal = 16.dp, vertical = 4.dp),
            horizontalArrangement = Arrangement.Center,
            verticalAlignment = Alignment.CenterVertically,
        ) {
            val labels = listOf(stringResource(strings.extra_keys), stringResource(strings.input))
            Row(horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                repeat(2) { index ->
                    val selected = pagerState.currentPage == index
                    Surface(
                        shape = XyzShapes.Pill,
                        color =
                            if (selected) {
                                MaterialTheme.colorScheme.primaryContainer
                            } else {
                                Color.Transparent
                            },
                        contentColor =
                            if (selected) {
                                MaterialTheme.colorScheme.onPrimaryContainer
                            } else {
                                MaterialTheme.colorScheme.onSurfaceVariant
                            },
                        modifier =
                            Modifier.selectable(
                                selected = selected,
                                role = Role.Tab,
                                onClick = { scope.launch { pagerState.animateScrollToPage(index) } },
                            ),
                    ) {
                        Text(
                            text = labels[index],
                            style = MaterialTheme.typography.labelMedium,
                            modifier = Modifier.padding(horizontal = 14.dp, vertical = 6.dp),
                        )
                    }
                }
            }
        }
    }

    // Refocus the terminal when swiping back from the input page so typing
    // resumes without an extra tap.
    LaunchedEffect(pagerState.currentPage) {
        if (pagerState.currentPage == 0) {
            terminalView.get()?.requestFocus()
        }
    }
}
