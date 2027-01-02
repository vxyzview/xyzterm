package com.xyzterm.terminal

import android.view.KeyEvent
import androidx.compose.animation.animateColorAsState
import androidx.compose.animation.core.animateDpAsState
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.pager.HorizontalPager
import androidx.compose.foundation.pager.rememberPagerState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.material3.TextField
import androidx.compose.material3.TextFieldDefaults
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.graphics.toArgb
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.unit.dp
import androidx.compose.ui.viewinterop.AndroidView
import com.xyzterm.components.compose.m3.XyzPressableSurface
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

/**
 * The two-page input area under the terminal: page 0 is the extra-keys row, page 1 a quick text-input field. Swipe
 * between them.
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
    val keyRowHeight = (extraKeysRowCount * 53).coerceAtLeast(53).dp
    val extraKeysLabel = stringResource(strings.extra_keys)
    val normalBackground = MaterialTheme.colorScheme.surfaceContainerHigh.toArgb()
    val normalText = MaterialTheme.colorScheme.onSurface.toArgb()
    val arrowBackground = MaterialTheme.colorScheme.surfaceContainerHighest.toArgb()
    val arrowText = MaterialTheme.colorScheme.primary.toArgb()
    val specialBackground = MaterialTheme.colorScheme.secondaryContainer.toArgb()
    val specialText = MaterialTheme.colorScheme.onSecondaryContainer.toArgb()
    val activeBackground = MaterialTheme.colorScheme.primary.toArgb()
    val activeText = MaterialTheme.colorScheme.onPrimary.toArgb()

    Column(Modifier.fillMaxWidth()) {
        HorizontalPager(
            state = pagerState,
            modifier = Modifier.fillMaxWidth().height(keyRowHeight),
        ) { page ->
            when (page) {
                0 -> {
                    // Tracks the last key matrix and palette applied to the view so the update
                    // block only reloads when the setting or theme actually changed.
                    var appliedExtraKeys by remember { mutableStateOf(Settings.terminal_extra_keys) }
                    val colorSignature =
                        listOf(
                            normalBackground,
                            normalText,
                            arrowBackground,
                            arrowText,
                            specialBackground,
                            specialText,
                            activeBackground,
                            activeText,
                        )
                    var appliedColors by remember { mutableStateOf(colorSignature) }
                    AndroidView(
                        factory = { context ->
                            VirtualKeysView(context, null).apply {
                                virtualKeysView = WeakReference(this)
                                // Resolve the attached session on each tap: the extra-keys view is
                                // created before the async session exists on cold start, and it
                                // survives session switches.
                                virtualKeysViewClient = VirtualKeysListener { terminalView.get()?.mTermSession }

                                setButtonColors(specialText, activeText, specialBackground, activeBackground)
                                setNormalKeyColors(normalBackground, normalText)
                                setArrowKeyColors(arrowBackground, arrowText)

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
                            val paletteChanged = colorSignature != appliedColors
                            if (paletteChanged) {
                                appliedColors = colorSignature
                                view.setButtonColors(
                                    specialText,
                                    activeText,
                                    specialBackground,
                                    activeBackground,
                                )
                                view.setNormalKeyColors(normalBackground, normalText)
                                view.setArrowKeyColors(arrowBackground, arrowText)
                            }
                            if (current != appliedExtraKeys || paletteChanged) {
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

                    Box(
                        modifier = Modifier.fillMaxWidth().height(keyRowHeight),
                        contentAlignment = Alignment.Center,
                    ) {
                        Row(
                            modifier = Modifier.fillMaxWidth().padding(horizontal = 8.dp),
                            verticalAlignment = Alignment.CenterVertically,
                            horizontalArrangement = Arrangement.spacedBy(8.dp),
                        ) {
                            TextField(
                                value = text,
                                onValueChange = { text = it },
                                maxLines = 1,
                                singleLine = true,
                                placeholder = {
                                    Text(
                                        text = stringResource(strings.input),
                                        style = MaterialTheme.typography.bodyMedium,
                                    )
                                },
                                shape = XyzShapes.Field,
                                colors =
                                    TextFieldDefaults.colors(
                                        focusedContainerColor = MaterialTheme.colorScheme.surfaceContainerHigh,
                                        unfocusedContainerColor = MaterialTheme.colorScheme.surfaceContainerHigh,
                                        focusedIndicatorColor = androidx.compose.ui.graphics.Color.Transparent,
                                        unfocusedIndicatorColor = androidx.compose.ui.graphics.Color.Transparent,
                                    ),
                                keyboardOptions = KeyboardOptions(imeAction = ImeAction.Done),
                                keyboardActions =
                                    KeyboardActions(
                                        onDone = {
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
                                        },
                                    ),
                                modifier = Modifier.weight(1f).focusRequester(focusRequester),
                            )
                            XyzPressableSurface(
                                onClick = {
                                    if (text.isEmpty()) {
                                        val eventDown = KeyEvent(KeyEvent.ACTION_DOWN, KeyEvent.KEYCODE_ENTER)
                                        val eventUp = KeyEvent(KeyEvent.ACTION_UP, KeyEvent.KEYCODE_ENTER)
                                        terminalView.get()?.dispatchKeyEvent(eventDown)
                                        terminalView.get()?.dispatchKeyEvent(eventUp)
                                    } else {
                                        terminalView.get()?.currentSession?.write(text)
                                        text = ""
                                    }
                                },
                                modifier = Modifier.size(56.dp),
                                shape = androidx.compose.foundation.shape.RoundedCornerShape(18.dp),
                                pressedShape = androidx.compose.foundation.shape.RoundedCornerShape(12.dp),
                                color = MaterialTheme.colorScheme.primary,
                                contentColor = MaterialTheme.colorScheme.onPrimary,
                            ) {
                                Box(contentAlignment = Alignment.Center) {
                                    androidx.compose.material3.Icon(
                                        imageVector = com.xyzterm.icons.XyzIcons.Send,
                                        contentDescription = stringResource(strings.paste),
                                        modifier = Modifier.size(24.dp),
                                    )
                                }
                            }
                        }
                    }

                    LaunchedEffect(Unit) { focusRequester.requestFocus() }
                }
            }
        }

        // 2-page indicator (mirrors the pager above): the active page stretches into a pill, so the swipeable
        // quick-text page is easy to notice and the current page is obvious at a glance.
        Row(
            modifier = Modifier.fillMaxWidth().padding(top = 2.dp),
            horizontalArrangement = Arrangement.Center,
        ) {
            repeat(2) { i ->
                val pageLabel = stringResource(strings.pager_page).format(i + 1, 2)
                val selected = i == pagerState.currentPage
                val dotWidth by animateDpAsState(targetValue = if (selected) 18.dp else 6.dp, label = "pagerDotWidth")
                val dotColor by
                    animateColorAsState(
                        targetValue =
                            if (selected) {
                                MaterialTheme.colorScheme.primary
                            } else {
                                MaterialTheme.colorScheme.primaryContainer
                            },
                        label = "pagerDotColor",
                    )
                Box(
                    Modifier.padding(horizontal = 3.dp)
                        .size(width = dotWidth, height = 6.dp)
                        .background(dotColor, CircleShape)
                        .semantics { contentDescription = pageLabel },
                )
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
