@file:OptIn(androidx.compose.material3.ExperimentalMaterial3ExpressiveApi::class)

package com.xyzterm.terminal

import android.content.Intent
import android.graphics.Typeface
import androidx.activity.compose.BackHandler
import androidx.compose.animation.animateColorAsState
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.gestures.detectVerticalDragGestures
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.isImeVisible
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.itemsIndexed
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.DrawerState
import androidx.compose.material3.DrawerValue
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.Icon
import androidx.compose.material3.LoadingIndicator
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Scaffold
import androidx.compose.material3.ScaffoldDefaults
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.rememberDrawerState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.toArgb
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalLayoutDirection
import androidx.compose.ui.platform.LocalSoftwareKeyboardController
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.LayoutDirection
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.compose.ui.viewinterop.AndroidView
import androidx.core.graphics.toColorInt
import com.xyzterm.activities.settings.SettingsActivity
import com.xyzterm.activities.terminal.Terminal
import com.xyzterm.commands.ActionContext
import com.xyzterm.commands.CommandProvider
import com.xyzterm.commands.KeybindingsManager
import com.xyzterm.commands.global.TerminalActionCommands
import com.xyzterm.components.BrandHeader
import com.xyzterm.components.ResponsiveDrawer
import com.xyzterm.components.SingleInputDialog
import com.xyzterm.components.compose.m3.XyzButton
import com.xyzterm.components.compose.m3.XyzConfirmDialog
import com.xyzterm.components.compose.m3.XyzDialog
import com.xyzterm.components.compose.m3.XyzIconButton
import com.xyzterm.components.compose.m3.XyzIconTile
import com.xyzterm.components.compose.m3.XyzPressableSurface
import com.xyzterm.components.compose.m3.XyzTonalButton
import com.xyzterm.components.compose.preferences.base.PreferenceTemplate
import com.xyzterm.components.compose.utils.XyzShapes
import com.xyzterm.components.compose.utils.pressScale
import com.xyzterm.exec.pendingCommand
import com.xyzterm.file.child
import com.xyzterm.file.sandboxDir
import com.xyzterm.icons.XyzIcons
import com.xyzterm.resources.getFilledString
import com.xyzterm.resources.getString
import com.xyzterm.resources.strings
import com.xyzterm.settings.Preference
import com.xyzterm.settings.Settings
import com.xyzterm.terminal.blood.TerminalColors
import com.xyzterm.terminal.blood.TerminalSelectionState
import com.xyzterm.terminal.blood.TerminalView
import com.xyzterm.terminal.virtualkeys.VirtualKeysListener
import com.xyzterm.terminal.virtualkeys.VirtualKeysView
import com.xyzterm.theme.LocalThemeHolder
import com.xyzterm.theme.ThemeHolder
import com.xyzterm.theme.yellowStatus
import com.xyzterm.utils.DEFAULT_TERMINAL_FONT_PATH
import com.xyzterm.utils.FontCache
import com.xyzterm.utils.dpToPx
import com.xyzterm.utils.isDarkTheme
import com.xyzterm.utils.toast
import java.lang.ref.WeakReference
import java.util.Properties
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch

var terminalView = WeakReference<TerminalView?>(null)
var virtualKeysView = WeakReference<VirtualKeysView?>(null)

/** Set by TerminalBackEnd.onBell; the header indicator flashes until reset. */
var bellPulse by mutableStateOf(false)

@OptIn(ExperimentalMaterial3Api::class, ExperimentalLayoutApi::class)
@Composable
fun TerminalScreen(
    terminalActivity: Terminal,
    fullscreen: Boolean = false,
    onFullscreenChange: (Boolean) -> Unit = {},
) {
    val onSurfaceColor = MaterialTheme.colorScheme.onSurface.toArgb()
    val surfaceColor = MaterialTheme.colorScheme.surface.toArgb()
    // Use the app's theme-mode resolution (honors Settings.theme_mode), not the raw
    // system flag, so the ANSI palette matches the rendered scheme when the user
    // forces light/dark independent of the system.
    val isDarkMode = isDarkTheme(LocalContext.current)
    val scope = rememberCoroutineScope()
    val keyboardController = LocalSoftwareKeyboardController.current
    val currentTheme = LocalThemeHolder.current

    var showPalette by rememberSaveable { mutableStateOf(false) }
    var showSearch by rememberSaveable { mutableStateOf(false) }

    DisposableEffect(Unit) { onDispose { keyboardController?.hide() } }
    DisposableEffect(Unit) {
        TerminalUiActions.openScrollbackSearch = { showSearch = true }
        onDispose { TerminalUiActions.openScrollbackSearch = null }
    }

    Box(modifier = Modifier.imePadding()) {
        val drawerState = rememberDrawerState(initialValue = DrawerValue.Closed)

        BackHandler(enabled = drawerState.isOpen) { scope.launch { drawerState.close() } }
        BackHandler(enabled = fullscreen && !drawerState.isOpen) { onFullscreenChange(false) }

        ResponsiveDrawer(
            drawerState = drawerState,
            fullscreen = Settings.fullscreen || fullscreen,
            edgeToEdge = fullscreen,
            mainContent = {
                Scaffold(
                    topBar = {
                        if (!fullscreen) {
                            TerminalTopBar(
                                terminalActivity,
                                scope,
                                drawerState,
                                onOpenPalette = { showPalette = true },
                                onOpenFullscreen = { onFullscreenChange(true) },
                            )
                        }
                    },
                    contentWindowInsets =
                        if (fullscreen) {
                            WindowInsets(0, 0, 0, 0)
                        } else {
                            ScaffoldDefaults.contentWindowInsets
                        },
                ) { paddingValues ->
                    Column(modifier = if (fullscreen) Modifier.fillMaxSize() else Modifier.padding(paddingValues)) {
                        if (!fullscreen) {
                            if (showSearch) {
                                ScrollbackSearchBar(onDismiss = { showSearch = false })
                            } else {
                                SessionTabStrip(terminalActivity, scope)
                            }
                        }

                        // The terminal grid and its input row stay LTR even when the
                        // app chrome follows an RTL locale.
                        CompositionLocalProvider(LocalLayoutDirection provides LayoutDirection.Ltr) {
                            TerminalView(
                                isDarkMode,
                                currentTheme,
                                surfaceColor,
                                onSurfaceColor,
                                terminalActivity,
                                fullscreen,
                            )

                            // Snippets + extra keys share one tonal panel so input reads as a separate zone from
                            // output.
                            if (!fullscreen) {
                                InputPanel {
                                    // One-tap command snippets (configured under terminal settings).
                                    SnippetsRow()

                                    ExtraKeysPager(onSurfaceColor = onSurfaceColor)
                                }
                            }
                        }
                    }
                }
            },
        ) {
            TerminalDrawer(terminalActivity)
        }

        if (fullscreen && !drawerState.isOpen && !showPalette) {
            FullscreenRevealHandle(
                onReveal = { onFullscreenChange(false) },
                modifier = Modifier.align(Alignment.TopCenter).padding(top = 4.dp),
            )
        }

        if (showPalette) {
            CommandPaletteSheet(
                onDismiss = { showPalette = false },
                actions =
                    (TerminalActionCommands.commands + CommandProvider.SettingsCommand).map { command ->
                        PaletteAction(
                            icon = command.getIcon(),
                            label = command.getLabel(),
                            shortcut = KeybindingsManager.getKeyCombinationForCommand(command)?.getDisplayName(),
                            showsChevron = command.id in setOf("terminal.open_backups", "global.settings"),
                        ) {
                            showPalette = false
                            if (command.isEnabled()) {
                                command.performCommand(ActionContext(terminalActivity))
                            }
                        }
                    },
            )
        }
    }
}

/**
 * The only engine overlay in canvas fullscreen: a small pull-down handle. Tapping it or dragging it down (or pressing
 * Back) reveals the hidden terminal chrome again.
 */
@Composable
private fun FullscreenRevealHandle(
    onReveal: () -> Unit,
    modifier: Modifier = Modifier,
) {
    val label = stringResource(strings.show_interface)
    Box(
        modifier =
            modifier.width(112.dp).height(40.dp).pointerInput(onReveal) {
                val threshold = 24.dp.toPx()
                var dragged = 0f
                detectVerticalDragGestures(
                    onDragStart = { dragged = 0f },
                    onVerticalDrag = { change, dragAmount ->
                        if (dragAmount > 0f) {
                            change.consume()
                            dragged += dragAmount
                            if (dragged >= threshold) {
                                dragged = 0f
                                onReveal()
                            }
                        }
                    },
                    onDragEnd = { dragged = 0f },
                    onDragCancel = { dragged = 0f },
                )
            },
        contentAlignment = Alignment.TopCenter,
    ) {
        XyzPressableSurface(
            onClick = onReveal,
            modifier = Modifier.width(60.dp).height(32.dp),
            shape = RoundedCornerShape(16.dp),
            pressedShape = RoundedCornerShape(10.dp),
            color = MaterialTheme.colorScheme.surfaceContainerHighest.copy(alpha = 0.84f),
            contentColor = MaterialTheme.colorScheme.onSurfaceVariant,
        ) {
            Box(contentAlignment = Alignment.Center) {
                Icon(
                    imageVector = XyzIcons.ChevronDown,
                    contentDescription = label,
                    modifier = Modifier.size(18.dp),
                )
            }
        }
    }
}

/**
 * Tonal panel that groups everything the user types with (snippet chips, extra keys, quick input). Rounded only at the
 * top so it docks to the bottom edge. It wraps its content, so it takes no space when both rows are hidden.
 */
@Composable
private fun InputPanel(content: @Composable ColumnScope.() -> Unit) {
    Surface(
        modifier = Modifier.fillMaxWidth(),
        // Expressive top corners: the panel reads as a tray docked to the bottom edge.
        shape = XyzShapes.Sheet,
        color = MaterialTheme.colorScheme.surfaceContainer,
    ) {
        Column(
            modifier = Modifier.padding(start = 8.dp, end = 8.dp, top = 12.dp, bottom = 10.dp),
            verticalArrangement = Arrangement.spacedBy(8.dp),
            content = content,
        )
    }
}

@OptIn(ExperimentalMaterial3Api::class, ExperimentalLayoutApi::class)
@Composable
private fun TerminalTopBar(
    terminalActivity: Terminal,
    scope: CoroutineScope,
    drawerState: DrawerState,
    onOpenPalette: () -> Unit,
    onOpenFullscreen: () -> Unit,
) {
    // Reads that change often (IME visibility every frame of the keyboard
    // animation; bellPulse on every background-job ring) live HERE, not in
    // TerminalScreenInternal, so a toggle only recomposes the header — not the
    // whole screen (which would re-run the terminal AndroidView update + drawer).
    if (Settings.smart_toolbar && WindowInsets.isImeVisible) return
    Row(
        modifier =
            Modifier.fillMaxWidth().statusBarsPadding().padding(start = 12.dp, end = 12.dp, top = 16.dp, bottom = 8.dp),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        XyzPressableSurface(
            onClick = { scope.launch { drawerState.open() } },
            modifier = Modifier.size(52.dp),
            shape = RoundedCornerShape(18.dp),
            color = MaterialTheme.colorScheme.surfaceContainerHigh,
            contentColor = MaterialTheme.colorScheme.onSurface,
        ) {
            Box(contentAlignment = Alignment.Center) {
                Icon(
                    imageVector = XyzIcons.Menu,
                    contentDescription = stringResource(strings.drawer),
                    modifier = Modifier.size(24.dp),
                )
            }
        }

        Surface(
            modifier = Modifier.weight(1f).height(52.dp),
            shape = RoundedCornerShape(26.dp),
            color = MaterialTheme.colorScheme.surfaceContainerHigh,
            contentColor = MaterialTheme.colorScheme.onSurface,
        ) {
            Row(
                modifier = Modifier.fillMaxWidth().padding(horizontal = 12.dp),
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(8.dp),
            ) {
                LaunchedEffect(bellPulse) {
                    if (bellPulse) {
                        delay(2000)
                        bellPulse = false
                    }
                }
                val cookieColor by
                    animateColorAsState(
                        targetValue =
                            if (bellPulse) {
                                MaterialTheme.colorScheme.yellowStatus
                            } else {
                                MaterialTheme.colorScheme.primary
                            },
                        label = "sessionCookie",
                    )
                Surface(
                    modifier = Modifier.size(18.dp),
                    shape = XyzShapes.cookieShape(),
                    color = cookieColor,
                ) {}
                SessionTitle(terminalActivity, Modifier.weight(1f))
                XyzPressableSurface(
                    onClick = onOpenFullscreen,
                    modifier = Modifier.size(30.dp),
                    shape = RoundedCornerShape(15.dp),
                    pressedShape = RoundedCornerShape(9.dp),
                    color = MaterialTheme.colorScheme.surfaceContainerHighest,
                    contentColor = MaterialTheme.colorScheme.onSurfaceVariant,
                ) {
                    Box(contentAlignment = Alignment.Center) {
                        Icon(
                            imageVector = XyzIcons.Fullscreen,
                            contentDescription = stringResource(strings.fullscreen),
                            modifier = Modifier.size(16.dp),
                        )
                    }
                }
            }
        }

        XyzPressableSurface(
            onClick = { newSession(terminalActivity, scope) },
            modifier = Modifier.width(48.dp).height(52.dp),
            shape = RoundedCornerShape(topStart = 26.dp, bottomStart = 26.dp, topEnd = 8.dp, bottomEnd = 8.dp),
            color = MaterialTheme.colorScheme.primary,
            contentColor = MaterialTheme.colorScheme.onPrimary,
        ) {
            Box(contentAlignment = Alignment.Center) {
                Icon(
                    imageVector = XyzIcons.Add,
                    contentDescription = stringResource(strings.add_session),
                    modifier = Modifier.size(24.dp),
                )
            }
        }

        XyzPressableSurface(
            onClick = onOpenPalette,
            modifier = Modifier.width(40.dp).height(52.dp),
            shape = RoundedCornerShape(topStart = 8.dp, bottomStart = 8.dp, topEnd = 26.dp, bottomEnd = 26.dp),
            color = MaterialTheme.colorScheme.surfaceContainerHigh,
            contentColor = MaterialTheme.colorScheme.onSurface,
        ) {
            Box(contentAlignment = Alignment.Center) {
                Icon(
                    imageVector = XyzIcons.MoreVert,
                    contentDescription = stringResource(strings.more_options),
                    modifier = Modifier.size(22.dp),
                )
            }
        }
    }
}

@Composable
private fun SessionTitle(
    terminalActivity: Terminal,
    modifier: Modifier = Modifier,
) {
    val binder = terminalActivity.sessionBinder?.get()
    val name = binder?.getService()?.currentSession?.value ?: stringResource(strings.default_session_name)
    val session = binder?.getSession(name)
    val liveTitle = session?.let { TerminalLiveState.titles[it] }
    val cwd = session?.let { TerminalLiveState.cwds[it] }
    Column(modifier = modifier) {
        Text(
            text = liveTitle?.takeIf { it.isNotBlank() } ?: name,
            fontSize = 17.sp,
            lineHeight = 20.sp,
            fontWeight = FontWeight.ExtraBold,
            maxLines = 1,
            overflow = TextOverflow.Ellipsis,
        )
        if (!cwd.isNullOrBlank()) {
            Text(
                text = cwd,
                fontSize = 12.sp,
                lineHeight = 16.sp,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
            )
        }
    }
}

/** Creates a uniquely named session and switches to it immediately — shared by the drawer and the chip menu. */
private fun newSession(
    terminalActivity: Terminal,
    scope: CoroutineScope,
) {
    val binder = terminalActivity.sessionBinder?.get() ?: return
    if (terminalView.get() == null) return
    if (binder.getService().sessionList.size >= SessionService.MAX_SESSIONS) {
        toast(strings.session_limit_reached)
        return
    }
    scope.launch {
        try {
            val info = binder.createNumberedSession(TerminalBackEnd(), terminalActivity)
            terminalActivity.changeSession(info.id)
        } catch (e: CancellationException) {
            throw e
        } catch (e: Exception) {
            toast(e.message ?: strings.error.getString())
        }
    }
}

@Composable
private fun ColumnScope.TerminalView(
    isDarkMode: Boolean,
    currentTheme: ThemeHolder,
    surfaceColor: Int,
    onSurfaceColor: Int,
    terminalActivity: Terminal,
    fullscreen: Boolean,
) {
    val terminalOutputLabel = stringResource(strings.terminal_output)
    val scope = rememberCoroutineScope()
    val createdView = remember { mutableStateOf<TerminalView?>(null) }
    val service = terminalActivity.sessionBinder?.get()?.getService()
    val currentSessionId = service?.currentSession?.value
    val currentState = if (service != null && currentSessionId != null) service.sessionState(currentSessionId) else null
    val isRestoring = service == null || service.restorePending || currentState == SessionState.STARTING
    val terminalColors = if (isDarkMode) currentTheme.darkTerminalColors else currentTheme.lightTerminalColors
    val terminalBackground = Color(surfaceColor)
    var selection by remember { mutableStateOf<TerminalSelectionState?>(null) }
    Box(
        modifier =
            Modifier.fillMaxWidth()
                .weight(1f)
                .then(
                    if (fullscreen) {
                        Modifier
                    } else {
                        Modifier.padding(start = 8.dp, end = 8.dp, bottom = 8.dp).clip(RoundedCornerShape(24.dp))
                    },
                )
                .background(terminalBackground)
                .semantics { contentDescription = terminalOutputLabel },
        contentAlignment = Alignment.Center,
    ) {
        AndroidView(
            factory = { context ->
                val client = TerminalBackEnd()
                TerminalView(context, null)
                    .apply {
                        layoutDirection = android.view.View.LAYOUT_DIRECTION_LTR
                        val terminalColors =
                            if (isDarkMode) {
                                currentTheme.darkTerminalColors
                            } else {
                                currentTheme.lightTerminalColors
                            }
                        applyTerminalColors(
                            surfaceColor = surfaceColor,
                            onSurfaceColor = onSurfaceColor,
                            terminalColors = terminalColors,
                        )

                        terminalView = WeakReference(this)
                        terminalActivity.handleIntent(terminalActivity.intent)
                        setTextSize(dpToPx(Settings.terminal_font_size.toFloat(), context))
                        // Wire up the client immediately, independent of session availability
                        // below. TerminalView.onCreateInputConnection() reads mClient
                        // unconditionally as soon as this view is attached/focused, which can
                        // race ahead of an in-flight session restore on cold start
                        // (restorePending below) and NPE if setTerminalViewClient() were
                        // deferred until a session exists.
                        setTerminalViewClient(client)
                        onSelectionChanged = { selection = it }
                        terminalActivity.registerForContextMenu(this)

                        // Legacy behavior
                        val fontFile = sandboxDir().child("etc/font.ttf")
                        if (fontFile.exists()) {
                            // A non-font etc/font.ttf (the guest can write it) makes
                            // createFromFile throw: fall back to the default font.
                            setTypeface(
                                FontCache.getTypeface(context, fontFile.absolutePath, false)
                                    ?: runCatching { Typeface.createFromFile(fontFile) }.getOrNull()
                                    ?: FontCache.getTypeface(context, DEFAULT_TERMINAL_FONT_PATH, true),
                            )
                        } else {
                            val fontPath = Settings.terminal_font_path
                            val font =
                                if (fontPath.isNotEmpty()) {
                                    FontCache.getTypeface(context, fontPath, Settings.is_terminal_font_asset)
                                        ?: FontCache.getTypeface(context, DEFAULT_TERMINAL_FONT_PATH, true)
                                } else {
                                    FontCache.getTypeface(context, DEFAULT_TERMINAL_FONT_PATH, true)
                                }

                            setTypeface(font)
                        }

                        addOnLayoutChangeListener { v, left, top, right, bottom, oldLeft, oldTop, oldRight, oldBottom ->
                            val widthChanged = (right - left) != (oldRight - oldLeft)
                            val heightChanged = (bottom - top) != (oldBottom - oldTop)

                            if (widthChanged || heightChanged) {
                                val terminalColors =
                                    if (isDarkMode) {
                                        currentTheme.darkTerminalColors
                                    } else {
                                        currentTheme.lightTerminalColors
                                    }
                                terminalView
                                    .get()
                                    ?.applyTerminalColors(
                                        surfaceColor = surfaceColor,
                                        onSurfaceColor = onSurfaceColor,
                                        terminalColors = terminalColors,
                                    )
                            }
                        }

                        post {
                            if (Settings.terminal_keep_screen_on) keepScreenOn = true
                            isFocusableInTouchMode = true
                            requestFocus()
                        }
                    }
                    .also { view -> createdView.value = view }
            },
            modifier =
                if (fullscreen) {
                    Modifier.fillMaxSize()
                } else {
                    Modifier.fillMaxSize().padding(horizontal = 14.dp, vertical = 16.dp)
                },
            update = { terminalView ->
                val terminalColors =
                    if (isDarkMode) {
                        currentTheme.darkTerminalColors
                    } else {
                        currentTheme.lightTerminalColors
                    }

                terminalView.applyTerminalColors(
                    surfaceColor = surfaceColor,
                    onSurfaceColor = onSurfaceColor,
                    terminalColors = terminalColors,
                )
            },
        )
        val currentTerminalView = createdView.value
        val currentSelection = selection
        if (currentTerminalView != null && currentSelection != null) {
            TerminalSelectionToolbar(
                selection = currentSelection,
                onCopy = { currentTerminalView.copySelection() },
                onPaste = { currentTerminalView.pasteClipboard() },
                onCopyAll = { currentTerminalView.copyAll() },
                onShare = {
                    currentTerminalView.clearSelection()
                    terminalActivity.shareTerminalText(currentTerminalView)
                },
                onDismiss = { currentTerminalView.clearSelection() },
            )
        }
        // Session creation performs disk I/O (tmp dir cleanup, sandbox build, setup
        // scripts) — run it off the main thread and attach the finished session when it
        // lands. This is keyed on both the view and the service binder so a cold start
        // (for example from the QS tile) still attaches once the binder arrives, even
        // though AndroidView does not re-run its factory on recomposition.
        val binder = terminalActivity.sessionBinder
        LaunchedEffect(createdView.value, binder) {
            val view = createdView.value ?: return@LaunchedEffect
            if (binder == null) return@LaunchedEffect
            if (view.mTermSession?.isRunning == true) return@LaunchedEffect
            try {
                view.attachOrCreateSession(scope, TerminalBackEnd(), terminalActivity)
            } catch (e: kotlinx.coroutines.CancellationException) {
                throw e
            } catch (e: Exception) {
                android.util.Log.e("TerminalScreen", "Failed to create the terminal session", e)
            }
        }
        if (isRestoring) {
            Box(
                modifier = Modifier.matchParentSize().background(terminalBackground),
                contentAlignment = Alignment.Center,
            ) {
                Column(horizontalAlignment = Alignment.CenterHorizontally) {
                    LoadingIndicator()
                    Spacer(modifier = Modifier.height(8.dp))
                    Text(
                        text = stringResource(strings.session_restoring),
                        style = MaterialTheme.typography.labelLarge,
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                    )
                }
            }
        }
    }
}

/** Resolves, creates and attaches the session for [view]'s lifecycle; called off the factory path. */
private suspend fun TerminalView.attachOrCreateSession(
    scope: CoroutineScope,
    client: TerminalBackEnd,
    terminalActivity: Terminal,
) {
    if (mTermSession?.isRunning == true) return
    val pending = pendingCommand
    val session =
        if (pending != null) {
            val binder = terminalActivity.sessionBinder?.get() ?: return // service unbound mid-recreate
            val service = binder.getService()
            // Cold-start shells must not consume the launcher command before its
            // own session exists.
            service.awaitRestored()
            val commandId = pending.id
            service.currentSession.value = commandId
            binder.getSession(commandId)?.takeIf { it.isRunning }
                ?: binder.createSession(commandId, client, terminalActivity).session
        } else {
            val binder = terminalActivity.sessionBinder?.get() ?: return
            val service = binder.getService()
            val current = service.currentSession.value
            binder.getSession(current)
                ?: if (service.restorePending) {
                    // Saved sessions are being spawned off the main
                    // thread (cold start) — attach the restored
                    // session to this view when it lands.
                    service.onRestored {
                        if (terminalView.get()?.mTermSession != null) return@onRestored
                        val restoredBinder = terminalActivity.sessionBinder?.get() ?: return@onRestored
                        scope.launch {
                            terminalActivity.changeSession(restoredBinder.getService().currentSession.value)
                        }
                    }
                    null
                } else {
                    binder.createSession(current, client, terminalActivity).session
                }
        }

    // Resolved: attached to an existing session or created one. Clear it so a later
    // view creation (rotation, tab switch) cannot run the command again.
    if (pendingCommand === pending) pendingCommand = null

    if (session != null) {
        session.updateTerminalSessionClient(client)
        attachSession(session)
        Terminal.visibleSession = session
        setTerminalViewClient(client)
        // On-screen extra-keys (TAB/arrows) follow the attached session — same
        // as changeSession. Posted to dodge the extra-keys-factory race.
        wireExtraKeysClient()
        reapplyTerminalColors(this)
        // Activity start isn't "usable": the prompt lands here, after session I/O.
        post { terminalActivity.reportFullyDrawn() }
    }
}

/** One session row in the terminal drawer; also rendered directly by screenshot tests. */
@Composable
fun SessionDrawerRow(
    name: String,
    state: SessionState,
    selected: Boolean,
    cwd: String?,
    error: String?,
    onSelect: () -> Unit,
    onRename: () -> Unit,
    modifier: Modifier = Modifier,
    shape: androidx.compose.ui.graphics.Shape = XyzShapes.ListItem,
    containerColor: Color? = null,
) {
    val isLive = state == SessionState.LIVE
    val isStarting = state == SessionState.STARTING
    val isFailed = state == SessionState.FAILED
    val foreground =
        if (selected) {
            MaterialTheme.colorScheme.onPrimaryContainer
        } else {
            MaterialTheme.colorScheme.onSurface
        }
    val subtitleColor =
        when {
            isFailed && !selected -> MaterialTheme.colorScheme.error
            isFailed -> MaterialTheme.colorScheme.onPrimaryContainer
            selected -> MaterialTheme.colorScheme.onPrimaryContainer
            else -> MaterialTheme.colorScheme.onSurfaceVariant
        }

    // Selection cross-fades instead of snapping, and rows animate in/out/reorder.
    val rowColor by
        animateColorAsState(
            targetValue =
                containerColor
                    ?: if (selected) {
                        MaterialTheme.colorScheme.primaryContainer
                    } else {
                        MaterialTheme.colorScheme.surfaceContainer
                    },
            label = "sessionRowColor",
        )

    val stateLabel =
        stringResource(
            when {
                isStarting -> strings.session_starting
                isFailed -> strings.session_failed
                selected -> strings.session_active
                isLive -> strings.session_running_short
                else -> strings.session_dormant
            },
        )
    val detail = if (isFailed) error else cwd
    val subtitle = if (!detail.isNullOrBlank()) "$stateLabel · $detail" else stateLabel
    val dotColor =
        when {
            selected -> MaterialTheme.colorScheme.primary
            isFailed -> MaterialTheme.colorScheme.error
            else -> sessionAccent(name)
        }

    PreferenceTemplate(
        modifier =
            modifier
                .clip(shape)
                .clickable(enabled = !isStarting, role = Role.Button, onClick = onSelect)
                .pressScale(enabled = !isStarting),
        shape = shape,
        containerColor = rowColor,
        title = {
            Text(
                text = name,
                color = foreground,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
            )
        },
        description = {
            Text(
                text = subtitle,
                color = subtitleColor,
                maxLines = if (isFailed) 2 else 1,
                overflow = TextOverflow.Ellipsis,
            )
        },
        startWidget = {
            Surface(
                modifier = Modifier.size(36.dp),
                shape = XyzShapes.cookieShape(),
                color = MaterialTheme.colorScheme.surfaceContainerHighest,
            ) {
                Box(contentAlignment = Alignment.Center) {
                    Box(modifier = Modifier.size(12.dp).background(dotColor, RoundedCornerShape(6.dp)))
                }
            }
        },
        endWidget = {
            XyzIconButton(
                icon = XyzIcons.Edit,
                contentDescription = stringResource(strings.rename),
                onClick = onRename,
                enabled = !isStarting,
                size = 40.dp,
                iconSize = 22.dp,
                containerColor = Color.Transparent,
                contentColor = MaterialTheme.colorScheme.onSurfaceVariant,
            )
        },
    )
}

@Composable
private fun ColumnScope.TerminalDrawer(terminalActivity: Terminal) {
    val scope = rememberCoroutineScope()
    // Saveable: rotation must not close a mid-action confirm/rename dialog.
    var showRenameDialog by rememberSaveable { mutableStateOf(false) }
    var showExitConfirm by rememberSaveable { mutableStateOf(false) }
    var showDeleteConfirm by rememberSaveable { mutableStateOf(false) }
    var showCloseDormantConfirm by rememberSaveable { mutableStateOf(false) }
    var sessionToDelete by rememberSaveable { mutableStateOf<String?>(null) }
    var sessionToRename by rememberSaveable { mutableStateOf("") }
    var renameValue by rememberSaveable { mutableStateOf("") }
    var renameError by rememberSaveable { mutableStateOf<String?>(null) }

    val context = LocalContext.current
    val service = terminalActivity.sessionBinder?.get()?.getService()

    fun deleteSession(id: String) {
        val binder = terminalActivity.sessionBinder?.get() ?: return
        val svc = service ?: return
        val index = svc.sessionList.indexOf(id)
        val sessionBefore = svc.sessionList.getOrNull(index - 1)
        val sessionAfter = svc.sessionList.getOrNull(index + 1)
        val neighborSession = sessionBefore ?: sessionAfter
        neighborSession?.let { neighbor -> scope.launch { terminalActivity.changeSession(neighbor) } }

        binder.terminateSession(id)

        if (svc.sessionList.isEmpty()) {
            terminalActivity.finish()
            svc.actionExit()
        }
    }

    val svc = service
    val sessions = svc?.sessionList.orEmpty()
    val current = svc?.currentSession?.value
    val activeSession = current
    val hasDormantSessions = svc?.hasDormantSessions() == true
    val listState = rememberLazyListState()

    // Keep the active session visible when the drawer opens or the selection
    // changes, without scrolling the brand/header away for the first few rows.
    LaunchedEffect(current, sessions.size) {
        val index = sessions.indexOf(current)
        if (index >= 5) {
            listState.scrollToItem(index + 2)
        }
    }

    Column(modifier = Modifier.fillMaxSize()) {
        LazyColumn(
            state = listState,
            modifier = Modifier.fillMaxWidth().weight(1f),
            contentPadding = PaddingValues(bottom = 8.dp),
        ) {
            item(key = "drawer_brand") {
                BrandHeader(
                    modifier = Modifier.padding(top = 20.dp),
                    onSettingsClick = { context.startActivity(Intent(context, SettingsActivity::class.java)) },
                )
            }

            item(key = "drawer_sessions_header") {
                // ── Sessions header ───────────────────────────────────────
                Row(
                    modifier = Modifier.fillMaxWidth().padding(start = 28.dp, end = 28.dp, top = 18.dp, bottom = 8.dp),
                    horizontalArrangement = Arrangement.SpaceBetween,
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    Text(
                        text = stringResource(strings.sessions),
                        fontSize = 14.sp,
                        lineHeight = 18.sp,
                        fontWeight = FontWeight.ExtraBold,
                        color = MaterialTheme.colorScheme.primary,
                    )
                    XyzPressableSurface(
                        onClick = { newSession(terminalActivity, scope) },
                        modifier = Modifier.height(32.dp),
                        shape = RoundedCornerShape(16.dp),
                        pressedShape = RoundedCornerShape(8.dp),
                        color = MaterialTheme.colorScheme.secondaryContainer,
                        contentColor = MaterialTheme.colorScheme.onSecondaryContainer,
                    ) {
                        Row(
                            modifier = Modifier.padding(horizontal = 12.dp),
                            verticalAlignment = Alignment.CenterVertically,
                            horizontalArrangement = Arrangement.spacedBy(8.dp),
                        ) {
                            Icon(
                                imageVector = XyzIcons.Add,
                                contentDescription = null,
                                modifier = Modifier.size(17.dp),
                            )
                            Text(
                                text = stringResource(strings.add_session),
                                fontSize = 13.sp,
                                fontWeight = FontWeight.Bold,
                                maxLines = 1,
                            )
                        }
                    }
                }
            }

            if (svc == null) {
                item(key = "drawer_loading") {
                    Box(modifier = Modifier.fillMaxWidth().height(240.dp), contentAlignment = Alignment.Center) {
                        LoadingIndicator()
                    }
                }
            } else if (sessions.isEmpty()) {
                item(key = "drawer_empty") {
                    Column(
                        modifier = Modifier.fillMaxWidth().padding(horizontal = 32.dp, vertical = 32.dp),
                        horizontalAlignment = Alignment.CenterHorizontally,
                        verticalArrangement = Arrangement.spacedBy(18.dp),
                    ) {
                        XyzIconTile(
                            icon = XyzIcons.Terminal,
                            size = 120.dp,
                            iconSize = 52.dp,
                            shape = XyzShapes.heroShape(),
                            containerColor = MaterialTheme.colorScheme.secondaryContainer,
                            contentColor = MaterialTheme.colorScheme.onSecondaryContainer,
                        )
                        Text(
                            text = stringResource(strings.session_empty),
                            fontSize = 17.sp,
                            lineHeight = 24.sp,
                            fontWeight = FontWeight.SemiBold,
                            textAlign = TextAlign.Center,
                        )
                        XyzButton(
                            text = stringResource(strings.add_session),
                            icon = XyzIcons.Add,
                            height = 56.dp,
                            onClick = { newSession(terminalActivity, scope) },
                        )
                    }
                }
            } else {
                itemsIndexed(sessions, key = { _, sessionId -> "drawer_session:$sessionId" }) { index, sessionId ->
                    val selected = sessionId == current
                    Box(modifier = Modifier.padding(horizontal = 12.dp, vertical = 1.dp)) {
                        SessionDrawerRow(
                            name = sessionId,
                            state = svc.sessionState(sessionId),
                            selected = selected,
                            cwd = svc.sessionCwd(sessionId),
                            error = svc.sessionError(sessionId),
                            shape =
                                if (selected) {
                                    RoundedCornerShape(24.dp)
                                } else {
                                    XyzShapes.segmentedItem(index, sessions.size)
                                },
                            onSelect = { scope.launch { terminalActivity.changeSession(sessionId) } },
                            onRename = {
                                sessionToRename = sessionId
                                renameValue = sessionId
                                renameError = null
                                showRenameDialog = true
                            },
                        )
                    }
                }
            }
        }

        // ── Footer actions ─────────────────────────────────────────────
        Column(
            modifier = Modifier.fillMaxWidth().padding(start = 12.dp, end = 12.dp, top = 8.dp, bottom = 16.dp),
            verticalArrangement = Arrangement.spacedBy(4.dp),
        ) {
            if (hasDormantSessions) {
                XyzPressableSurface(
                    onClick = { showCloseDormantConfirm = true },
                    modifier = Modifier.fillMaxWidth().height(40.dp),
                    shape = RoundedCornerShape(20.dp),
                    pressedShape = RoundedCornerShape(12.dp),
                    color = Color.Transparent,
                    contentColor = MaterialTheme.colorScheme.primary,
                ) {
                    Row(
                        modifier = Modifier.fillMaxWidth(),
                        verticalAlignment = Alignment.CenterVertically,
                        horizontalArrangement = Arrangement.Center,
                    ) {
                        Icon(
                            imageVector = XyzIcons.StopSquare,
                            contentDescription = null,
                            modifier = Modifier.size(18.dp),
                        )
                        Spacer(modifier = Modifier.width(8.dp))
                        Text(
                            text = stringResource(strings.close_saved_sessions),
                            fontSize = 14.sp,
                            fontWeight = FontWeight.Bold,
                        )
                    }
                }
            }

            if (activeSession != null) {
                XyzPressableSurface(
                    onClick = {
                        sessionToDelete = activeSession
                        showDeleteConfirm = true
                    },
                    modifier = Modifier.fillMaxWidth().height(56.dp),
                    shape = RoundedCornerShape(20.dp),
                    pressedShape = RoundedCornerShape(12.dp),
                    color = MaterialTheme.colorScheme.errorContainer,
                    contentColor = MaterialTheme.colorScheme.onErrorContainer,
                ) {
                    Row(
                        modifier = Modifier.fillMaxWidth(),
                        verticalAlignment = Alignment.CenterVertically,
                        horizontalArrangement = Arrangement.Center,
                    ) {
                        Icon(
                            imageVector = XyzIcons.Trash,
                            contentDescription = null,
                            modifier = Modifier.size(21.dp),
                        )
                        Spacer(modifier = Modifier.width(8.dp))
                        Text(
                            text = stringResource(strings.delete_session),
                            fontSize = 17.sp,
                            fontWeight = FontWeight.Bold,
                        )
                    }
                }
            }

            XyzPressableSurface(
                onClick = {
                    // Respect the "Confirm exit" setting: ask before closing the app.
                    if (Settings.confirm_exit) {
                        showExitConfirm = true
                    } else {
                        svc?.actionExit()
                    }
                },
                modifier = Modifier.fillMaxWidth().height(56.dp),
                shape = RoundedCornerShape(20.dp),
                pressedShape = RoundedCornerShape(12.dp),
                color = MaterialTheme.colorScheme.secondaryContainer,
                contentColor = MaterialTheme.colorScheme.onSecondaryContainer,
            ) {
                Row(
                    modifier = Modifier.fillMaxWidth(),
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.Center,
                ) {
                    Icon(
                        imageVector = XyzIcons.Logout,
                        contentDescription = null,
                        modifier = Modifier.size(21.dp),
                    )
                    Spacer(modifier = Modifier.width(8.dp))
                    Text(
                        text = stringResource(strings.logout),
                        fontSize = 17.sp,
                        fontWeight = FontWeight.Bold,
                    )
                }
            }
        }
    }

    if (showRenameDialog) {
        SingleInputDialog(
            title = stringResource(strings.rename_session),
            inputLabel = stringResource(strings.name),
            inputValue = renameValue,
            icon = XyzIcons.Edit,
            errorMessage = renameError,
            onInputValueChange = {
                renameValue = it
                renameError =
                    if (it.isBlank()) {
                        strings.name_empty_err.getString()
                    } else if (!isValidSessionName(it)) {
                        strings.name_invalid_err.getString()
                    } else if (it != sessionToRename && service?.sessionList?.contains(it) == true) {
                        strings.session_name_exists.getString()
                    } else null
            },
            onConfirm = {
                if (renameError == null && renameValue.isNotBlank() && renameValue != sessionToRename) {
                    terminalActivity.sessionBinder?.get()?.renameSession(sessionToRename, renameValue)
                }
            },
            onFinish = { showRenameDialog = false },
        )
    }

    if (showDeleteConfirm && sessionToDelete != null) {
        XyzConfirmDialog(
            title = stringResource(strings.delete_session),
            icon = XyzIcons.Trash,
            destructive = true,
            text = stringResource(strings.delete_session_confirm),
            confirmText = stringResource(strings.delete),
            dismissText = stringResource(strings.cancel),
            onConfirm = {
                showDeleteConfirm = false
                sessionToDelete?.let { deleteSession(it) }
                sessionToDelete = null
            },
            onDismissRequest = {
                showDeleteConfirm = false
                sessionToDelete = null
            },
        )
    }

    if (showExitConfirm) {
        XyzDialog(
            onDismissRequest = { showExitConfirm = false },
            title = stringResource(strings.confirm_exit),
            icon = XyzIcons.Logout,
            buttons = {
                XyzTonalButton(text = stringResource(strings.cancel), onClick = { showExitConfirm = false })
                Spacer(modifier = Modifier.width(8.dp))
                XyzButton(
                    text = stringResource(strings.logout),
                    onClick = {
                        showExitConfirm = false
                        service?.actionExit()
                    },
                )
            },
        )
    }

    if (showCloseDormantConfirm) {
        XyzConfirmDialog(
            title = stringResource(strings.close_saved_sessions),
            icon = XyzIcons.StopSquare,
            text = stringResource(strings.close_saved_sessions_confirm),
            confirmText = stringResource(strings.close_sessions),
            dismissText = stringResource(strings.cancel),
            onConfirm = {
                showCloseDormantConfirm = false
                service?.closeDormantSessions()
            },
            onDismissRequest = { showCloseDormantConfirm = false },
        )
    }
}

suspend fun Terminal.changeSession(sessionId: String) {
    val terminalView = terminalView.get() ?: return
    val binder = sessionBinder?.get() ?: return

    val client = TerminalBackEnd()
    val session =
        try {
            binder.getSession(sessionId) ?: binder.createSession(sessionId, client, this).session
        } catch (e: CancellationException) {
            throw e
        } catch (e: Exception) {
            toast(strings.setup_failed.getFilledString(e.message))
            return
        }

    session.updateTerminalSessionClient(client)
    terminalView.attachSession(session)
    Terminal.visibleSession = session
    terminalView.setTerminalViewClient(client)

    terminalView.apply {
        post {
            if (Settings.terminal_keep_screen_on) keepScreenOn = true
            isFocusableInTouchMode = true
            requestFocus()
        }
    }
    wireExtraKeysClient()
    reapplyTerminalColors(terminalView)

    binder.getService().currentSession.value = sessionId
    Preference.setString(ACTIVE_SESSION_KEY, sessionId)
}

// Re-apply the theme palette after attaching a session. attachSession builds a
// fresh emulator whose colors reset to defaults, and the composable only
// calls applyTerminalColors on recomposition/layout — so a switched or added
// ("other") session would otherwise render with the default palette, making the
// shell prompt (ANSI colors) mismatch the themed app until a relayout.
// The early-return signature would otherwise skip this exact re-apply, so clear
// the tag first to force one repaint on the freshly attached emulator.
private fun reapplyTerminalColors(view: TerminalView) {
    val sig = view.tag as? TerminalColorSignature ?: return
    if (sig.colors == null || sig.colors.isEmpty) return
    view.tag = null
    view.applyTerminalColors(sig.onSurface, sig.surface, sig.colors)
}

// Point the on-screen extra-keys row at the live session so TAB/arrow keys
// emit into the right shell. Posted: at attach time virtualKeysView may still
// be null (its own AndroidView factory runs a frame later), so a direct
// assignment would silently no-op and leave the keys dead until a manual
// switch. A post() retries on the next frame, after both views exist.
private fun wireExtraKeysClient() {
    terminalView.get()?.post {
        virtualKeysView.get()?.virtualKeysViewClient = VirtualKeysListener { terminalView.get()?.mTermSession }
    }
}

// Signature of colors last applied to a given TerminalView, stored on the view
// itself (tag) so applyTerminalColors can skip the expensive reset + full
// repaint when nothing changed. Per-view storage matters: after activity
// recreation the fresh TerminalView has no signature yet, so its first apply
// always runs — a process-global cache here would let the new view inherit a
// stale "already applied" verdict and render with default palette colors.
private data class TerminalColorSignature(
    val colors: Properties?,
    val surface: Int,
    val onSurface: Int,
)

private fun TerminalView.applyTerminalColors(onSurfaceColor: Int, surfaceColor: Int, terminalColors: Properties) {
    // The canvas background and default text always follow the app's resolved
    // ColorScheme (theme, light/dark and AMOLED) instead of a hard-coded palette
    // background, so the terminal matches the surrounding theme in every mode.
    val background = surfaceColor
    val foreground = onSurfaceColor
    val effectiveColors =
        Properties().apply {
            putAll(terminalColors)
            this["background"] = String.format("#%06X", background and 0xFFFFFF)
            this["foreground"] = String.format("#%06X", foreground and 0xFFFFFF)
        }
    val last = tag as? TerminalColorSignature
    if (last?.colors == effectiveColors && last.surface == background && last.onSurface == foreground) {
        return
    }
    // Seed the per-view signature and the process-wide palette before an
    // emulator exists. The first session attaches asynchronously.
    tag = TerminalColorSignature(effectiveColors, background, foreground)
    TerminalColors.COLOR_SCHEME.updateWith(effectiveColors)

    val cursorColor =
        effectiveColors.getProperty("cursor")?.let { runCatching { it.toColorInt() }.getOrNull() } ?: foreground
    setTerminalColors(foreground, background, cursorColor)
}
