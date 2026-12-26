@file:OptIn(androidx.compose.material3.ExperimentalMaterial3ExpressiveApi::class)

package com.xyzterm.terminal

import android.content.Intent
import android.graphics.Typeface
import androidx.activity.compose.BackHandler
import androidx.compose.animation.animateColorAsState
import androidx.compose.foundation.background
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
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.filled.ExitToApp
import androidx.compose.material.icons.automirrored.filled.KeyboardArrowRight
import androidx.compose.material.icons.filled.Add
import androidx.compose.material.icons.filled.Close
import androidx.compose.material.icons.filled.Menu
import androidx.compose.material.icons.filled.MoreVert
import androidx.compose.material.icons.outlined.Delete
import androidx.compose.material.icons.outlined.Edit
import androidx.compose.material.icons.outlined.Settings
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Button
import androidx.compose.material3.ButtonDefaults
import androidx.compose.material3.DrawerState
import androidx.compose.material3.DrawerValue
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.FilledTonalButton
import androidx.compose.material3.FilledTonalIconButton
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.LoadingIndicator
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Scaffold
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.TopAppBar
import androidx.compose.material3.TopAppBarDefaults
import androidx.compose.material3.rememberDrawerState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.toArgb
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.graphics.vector.rememberVectorPainter
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalLayoutDirection
import androidx.compose.ui.platform.LocalSoftwareKeyboardController
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.role
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.LayoutDirection
import androidx.compose.ui.unit.dp
import androidx.compose.ui.viewinterop.AndroidView
import androidx.core.graphics.toColorInt
import com.termux.terminal.TerminalColors
import com.termux.terminal.TextStyle
import com.termux.view.TerminalView
import com.xyzterm.activities.settings.SettingsActivity
import com.xyzterm.activities.terminal.Terminal
import com.xyzterm.commands.ActionContext
import com.xyzterm.commands.CommandProvider
import com.xyzterm.commands.KeybindingsManager
import com.xyzterm.commands.global.TerminalActionCommands
import com.xyzterm.components.BrandHeader
import com.xyzterm.components.EmptyState
import com.xyzterm.components.ResponsiveDrawer
import com.xyzterm.components.SingleInputDialog
import com.xyzterm.components.compose.preferences.base.ProvideIsExpandedScreen
import com.xyzterm.components.compose.utils.XyzShapes
import com.xyzterm.components.compose.utils.cardBorder
import com.xyzterm.components.compose.utils.pressScale
import com.xyzterm.exec.pendingCommand
import com.xyzterm.file.child
import com.xyzterm.file.sandboxDir
import com.xyzterm.resources.getFilledString
import com.xyzterm.resources.getString
import com.xyzterm.resources.strings
import com.xyzterm.settings.Preference
import com.xyzterm.settings.Settings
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

@Composable
fun TerminalScreen(modifier: Modifier = Modifier, terminalActivity: Terminal) {
    ProvideIsExpandedScreen { TerminalScreenInternal(terminalActivity = terminalActivity) }
}

@OptIn(ExperimentalMaterial3Api::class, ExperimentalLayoutApi::class)
@Composable
fun TerminalScreenInternal(modifier: Modifier = Modifier, terminalActivity: Terminal) {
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

        ResponsiveDrawer(
            drawerState = drawerState,
            fullscreen = Settings.fullscreen,
            mainContent = {
                Scaffold(
                    topBar = {
                        TerminalTopBar(terminalActivity, scope, drawerState, onOpenPalette = { showPalette = true })
                    },
                ) { paddingValues ->
                    Column(modifier = Modifier.padding(paddingValues)) {
                        if (showSearch) ScrollbackSearchBar(onDismiss = { showSearch = false })

                        SessionTabStrip(terminalActivity, scope, onNewSession = { newSession(terminalActivity, scope) })

                        // The terminal grid and its input row stay LTR even when the
                        // app chrome follows an RTL locale.
                        CompositionLocalProvider(LocalLayoutDirection provides LayoutDirection.Ltr) {
                            TerminalView(isDarkMode, currentTheme, surfaceColor, onSurfaceColor, terminalActivity)

                            // Snippets + extra keys share one tonal panel so input reads as a separate zone from
                            // output.
                            InputPanel {
                                // One-tap command snippets (configured under terminal settings).
                                SnippetsRow()

                                ExtraKeysPager(onSurfaceColor = onSurfaceColor)
                            }
                        }
                    }
                }
            },
        ) {
            TerminalDrawer(terminalActivity)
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
        contentColor = MaterialTheme.colorScheme.onSurface,
        border = cardBorder(),
    ) {
        Column(modifier = Modifier.fillMaxWidth().padding(top = 6.dp), content = content)
    }
}

/** One row shape for every drawer action (settings, delete, exit): tonal icon tile, label, optional chevron. */
@Composable
private fun DrawerActionRow(
    icon: ImageVector,
    label: String,
    onClick: () -> Unit,
    modifier: Modifier = Modifier,
    enabled: Boolean = true,
    tileColor: Color = MaterialTheme.colorScheme.secondaryContainer,
    onTileColor: Color = MaterialTheme.colorScheme.onSecondaryContainer,
    labelColor: Color = MaterialTheme.colorScheme.onSurface,
    showChevron: Boolean = false,
) {
    Surface(
        onClick = onClick,
        enabled = enabled,
        modifier =
            modifier
                .fillMaxWidth()
                .alpha(if (enabled) 1f else 0.38f)
                .semantics { role = Role.Button }
                .pressScale(
                    enabled = enabled,
                ),
        shape = XyzShapes.CardSmall,
        color = MaterialTheme.colorScheme.surfaceContainer,
        border = cardBorder(),
    ) {
        Row(
            modifier = Modifier.padding(horizontal = 14.dp, vertical = 12.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Surface(
                modifier = Modifier.size(44.dp),
                shape = XyzShapes.cookieShape(),
                color = tileColor,
                contentColor = onTileColor,
            ) {
                Box(contentAlignment = Alignment.Center) {
                    Icon(
                        imageVector = icon,
                        contentDescription = null,
                        tint = onTileColor,
                        modifier = Modifier.size(24.dp),
                    )
                }
            }
            Spacer(modifier = Modifier.width(14.dp))
            Text(
                text = label,
                style = MaterialTheme.typography.titleMedium,
                color = labelColor,
                modifier = Modifier.weight(1f),
            )
            if (showChevron) {
                Icon(
                    imageVector = Icons.AutoMirrored.Filled.KeyboardArrowRight,
                    contentDescription = null,
                    tint = MaterialTheme.colorScheme.onSurfaceVariant,
                    modifier = Modifier.size(24.dp),
                )
            }
        }
    }
}

@OptIn(ExperimentalMaterial3Api::class, ExperimentalLayoutApi::class)
@Composable
private fun TerminalTopBar(
    terminalActivity: Terminal,
    scope: CoroutineScope,
    drawerState: DrawerState,
    onOpenPalette: () -> Unit,
) {
    // Reads that change often (IME visibility every frame of the keyboard
    // animation; bellPulse on every background-job ring) live HERE, not in
    // TerminalScreenInternal, so a toggle only recomposes the header — not the
    // whole screen (which would re-run the terminal AndroidView update + drawer).
    if (Settings.smart_toolbar && WindowInsets.isImeVisible) return
    TopAppBar(
        colors = TopAppBarDefaults.topAppBarColors(containerColor = Color.Transparent),
        // Live session chip: the one thing in the first viewport that says
        // which shell is attached, in a tonal pill that never grows a border.
        title = {
            Surface(
                shape = XyzShapes.Pill,
                color = MaterialTheme.colorScheme.surfaceContainerHigh,
                contentColor = MaterialTheme.colorScheme.onSurface,
            ) {
                Row(
                    modifier = Modifier.padding(start = 14.dp, end = 16.dp, top = 8.dp, bottom = 8.dp),
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(10.dp),
                ) {
                    // Solid while live, flashes amber for 2s when the shell
                    // rings the bell (e.g. a background job finished).
                    LaunchedEffect(bellPulse) {
                        if (bellPulse) {
                            delay(2000)
                            bellPulse = false
                        }
                    }
                    val sessionStateLabel =
                        stringResource(if (bellPulse) strings.session_attention else strings.session_running)
                    // The dot cross-fades instead of snapping when the bell rings.
                    val dotColor by
                        animateColorAsState(
                            targetValue =
                                if (bellPulse) {
                                    MaterialTheme.colorScheme.yellowStatus
                                } else {
                                    MaterialTheme.colorScheme.primary
                                },
                            label = "sessionDot",
                        )
                    Box(
                        modifier =
                            Modifier.size(10.dp).background(dotColor, CircleShape).semantics {
                                contentDescription = sessionStateLabel
                            },
                    )
                    SessionTitle(terminalActivity)
                }
            }
        },
        navigationIcon = {
            FilledTonalIconButton(
                onClick = { scope.launch { drawerState.open() } },
                modifier = Modifier.size(48.dp),
            ) {
                Icon(Icons.Default.Menu, stringResource(strings.drawer), modifier = Modifier.size(24.dp))
            }
        },
        actions = {
            FilledTonalIconButton(onClick = onOpenPalette, modifier = Modifier.size(48.dp)) {
                Icon(Icons.Default.MoreVert, stringResource(strings.more_options), modifier = Modifier.size(24.dp))
            }
        },
    )
}

@Composable
private fun SessionTitle(terminalActivity: Terminal) {
    val binder = terminalActivity.sessionBinder?.get()
    val name = binder?.getService()?.currentSession?.value ?: stringResource(strings.default_session_name)
    val session = binder?.getSession(name)
    val liveTitle = session?.let { TerminalLiveState.titles[it] }
    val cwd = session?.let { TerminalLiveState.cwds[it] }
    Column(modifier = Modifier.widthIn(max = 200.dp)) {
        Text(
            text = liveTitle?.takeIf { it.isNotBlank() } ?: name,
            style = MaterialTheme.typography.titleMedium,
            fontWeight = FontWeight.Bold,
            maxLines = 1,
            overflow = TextOverflow.Ellipsis,
        )
        if (!cwd.isNullOrBlank()) {
            Text(
                text = cwd,
                style = MaterialTheme.typography.labelSmall,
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
) {
    val terminalOutputLabel = stringResource(strings.terminal_output)
    val scope = rememberCoroutineScope()
    val service = terminalActivity.sessionBinder?.get()?.getService()
    val currentSessionId = service?.currentSession?.value
    val currentState = if (service != null && currentSessionId != null) service.sessionState(currentSessionId) else null
    val isRestoring = service == null || service.restorePending || currentState == SessionState.STARTING
    Box(
        modifier = Modifier.fillMaxWidth().weight(1f).semantics { contentDescription = terminalOutputLabel },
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
                    .also { view ->
                        // Session creation performs disk I/O (tmp dir cleanup, sandbox
                        // build, setup scripts) — run it off the main thread and attach
                        // the finished session to this view when it lands. It can fail
                        // (missing asset, unwritable tmp dir): log, never crash.
                        scope.launch {
                            try {
                                view.attachOrCreateSession(scope, client, terminalActivity)
                            } catch (e: kotlinx.coroutines.CancellationException) {
                                throw e
                            } catch (e: Exception) {
                                android.util.Log.e(
                                    "TerminalScreen",
                                    "Failed to create the terminal session",
                                    e,
                                )
                            }
                        }
                    }
            },
            modifier = Modifier.fillMaxSize(),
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
        if (isRestoring) {
            Box(
                modifier = Modifier.matchParentSize().background(MaterialTheme.colorScheme.surface),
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

    // Selection cross-fades instead of snapping, and rows animate in/out/reorder.
    val rowColor by
        animateColorAsState(
            targetValue =
                if (selected) {
                    MaterialTheme.colorScheme.primaryContainer
                } else {
                    MaterialTheme.colorScheme.surfaceContainer
                },
            label = "sessionRowColor",
        )

    val statusColor =
        when {
            isFailed -> MaterialTheme.colorScheme.error
            isStarting -> MaterialTheme.colorScheme.tertiary
            isLive -> MaterialTheme.colorScheme.primary
            else -> MaterialTheme.colorScheme.outline
        }
    val avatarColor = if (selected) MaterialTheme.colorScheme.primary else MaterialTheme.colorScheme.secondaryContainer
    val onAvatarColor =
        if (selected) MaterialTheme.colorScheme.onPrimary else MaterialTheme.colorScheme.onSecondaryContainer

    // State stays legible through the avatar ring and label; no bar beside the name.
    Surface(
        onClick = {
            if (!isStarting) {
                onSelect()
            }
        },
        enabled = !isStarting,
        shape = XyzShapes.CardSmall,
        color = rowColor,
        border = if (selected) null else cardBorder(),
        modifier = modifier.fillMaxWidth().pressScale(enabled = !isStarting),
    ) {
        Row(
            modifier = Modifier.fillMaxWidth().padding(start = 12.dp, end = 4.dp, top = 10.dp, bottom = 10.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Box(modifier = Modifier.size(44.dp)) {
                Surface(
                    modifier = Modifier.matchParentSize(),
                    shape = XyzShapes.cookieShape(),
                    color = avatarColor,
                    contentColor = onAvatarColor,
                ) {
                    Box(contentAlignment = Alignment.Center) {
                        Text(
                            text = name.take(1).uppercase().ifBlank { ">" },
                            style = MaterialTheme.typography.titleMedium,
                            fontWeight = FontWeight.Bold,
                        )
                    }
                }
                Box(
                    modifier =
                        Modifier.align(Alignment.BottomEnd)
                            .size(14.dp)
                            .background(rowColor, CircleShape)
                            .padding(3.dp)
                            .background(statusColor, CircleShape),
                )
            }
            Spacer(modifier = Modifier.width(12.dp))
            Column(modifier = Modifier.weight(1f).padding(vertical = 2.dp)) {
                Text(
                    text = name,
                    style = MaterialTheme.typography.titleMedium,
                    fontWeight = FontWeight.Bold,
                    color = foreground,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                )
                Text(
                    text =
                        stringResource(
                            when {
                                isStarting -> strings.session_starting
                                isFailed -> strings.session_failed
                                selected -> strings.session_active
                                isLive -> strings.session_running_short
                                else -> strings.session_dormant
                            },
                        ),
                    style = MaterialTheme.typography.labelLarge,
                    color =
                        when {
                            isFailed && !selected -> MaterialTheme.colorScheme.error
                            selected -> foreground.copy(alpha = 0.8f)
                            else -> MaterialTheme.colorScheme.onSurfaceVariant
                        },
                )
                val detail = if (isFailed) error else cwd
                if (!detail.isNullOrBlank()) {
                    Text(
                        text = detail,
                        style = MaterialTheme.typography.labelSmall,
                        color =
                            when {
                                isFailed && !selected -> MaterialTheme.colorScheme.error
                                selected -> foreground.copy(alpha = 0.72f)
                                else -> MaterialTheme.colorScheme.onSurfaceVariant
                            },
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis,
                    )
                }
            }
            IconButton(
                onClick = onRename,
                modifier = Modifier.size(48.dp),
            ) {
                Icon(
                    imageVector = Icons.Outlined.Edit,
                    contentDescription = stringResource(strings.rename),
                    tint = if (selected) foreground else MaterialTheme.colorScheme.onSurfaceVariant,
                    modifier = Modifier.size(20.dp),
                )
            }
        }
    }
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

    if (showRenameDialog) {
        val service = terminalActivity.sessionBinder?.get()?.getService()

        SingleInputDialog(
            title = stringResource(strings.rename_session),
            inputLabel = stringResource(strings.name),
            inputValue = renameValue,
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

    val service = terminalActivity.sessionBinder?.get()?.getService()
    val context = LocalContext.current
    val settingsLabel = stringResource(strings.settings)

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

    val sessions = service?.sessionList.orEmpty()

    Column(modifier = Modifier.fillMaxSize()) {
        BrandHeader(modifier = Modifier.padding(top = 8.dp))

        // ── Settings entry ─────────────────────────────────────────────
        DrawerActionRow(
            icon = Icons.Outlined.Settings,
            label = settingsLabel,
            onClick = { context.startActivity(Intent(context, SettingsActivity::class.java)) },
            modifier = Modifier.padding(horizontal = 16.dp).padding(top = 8.dp),
            showChevron = true,
        )

        // ── Sessions ───────────────────────────────────────────────────
        Row(
            modifier = Modifier.fillMaxWidth().padding(horizontal = 20.dp, vertical = 14.dp),
            horizontalArrangement = Arrangement.SpaceBetween,
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                Text(
                    text = stringResource(strings.sessions),
                    style = MaterialTheme.typography.titleMedium,
                    fontWeight = FontWeight.Bold,
                    color = MaterialTheme.colorScheme.primary,
                )
                if (service != null && sessions.isNotEmpty()) {
                    Surface(
                        shape = XyzShapes.Pill,
                        color = MaterialTheme.colorScheme.secondaryContainer,
                        contentColor = MaterialTheme.colorScheme.onSecondaryContainer,
                    ) {
                        Text(
                            text = sessions.size.toString(),
                            style = MaterialTheme.typography.labelMedium,
                            modifier = Modifier.padding(horizontal = 10.dp, vertical = 3.dp),
                        )
                    }
                }
            }

            FilledTonalButton(
                onClick = { newSession(terminalActivity, scope) },
                contentPadding = PaddingValues(horizontal = 14.dp, vertical = 10.dp),
            ) {
                Icon(
                    imageVector = Icons.Default.Add,
                    contentDescription = null,
                    modifier = Modifier.size(18.dp),
                )
                Spacer(modifier = Modifier.width(6.dp))
                Text(text = stringResource(strings.add_session), style = MaterialTheme.typography.labelLarge)
            }
        }

        if (service == null) {
            Box(modifier = Modifier.fillMaxWidth().weight(1f), contentAlignment = Alignment.Center) {
                LoadingIndicator()
            }
        } else {
            if (sessions.isEmpty()) {
                Box(modifier = Modifier.fillMaxWidth().weight(1f), contentAlignment = Alignment.Center) {
                    EmptyState(
                        painter = rememberVectorPainter(Icons.Default.Add),
                        text = stringResource(strings.session_empty),
                        actionLabel = stringResource(strings.add_session),
                        onAction = { newSession(terminalActivity, scope) },
                    )
                }
            } else {
                val listState = rememberLazyListState()

                // Keep the active session visible when the drawer opens or the
                // selection changes — with many sessions it can sit off-screen.
                LaunchedEffect(service.currentSession.value, sessions.size) {
                    val index = sessions.indexOf(service.currentSession.value)
                    if (index >= 0) {
                        listState.scrollToItem(index)
                    }
                }

                LazyColumn(
                    state = listState,
                    contentPadding = PaddingValues(horizontal = 16.dp, vertical = 4.dp),
                    verticalArrangement = Arrangement.spacedBy(8.dp),
                    modifier = Modifier.weight(1f),
                ) {
                    items(sessions, key = { it }) { sessionId ->
                        SessionDrawerRow(
                            name = sessionId,
                            state = service.sessionState(sessionId),
                            selected = sessionId == service.currentSession.value,
                            cwd = service.sessionCwd(sessionId),
                            error = service.sessionError(sessionId),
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
        val activeSession = service?.currentSession?.value
        val hasDormantSessions = service?.hasDormantSessions() == true

        Column(
            modifier = Modifier.fillMaxWidth().padding(start = 16.dp, end = 16.dp, top = 4.dp, bottom = 16.dp),
            verticalArrangement = Arrangement.spacedBy(8.dp),
        ) {
            if (hasDormantSessions) {
                DrawerActionRow(
                    icon = Icons.Default.Close,
                    label = stringResource(strings.close_saved_sessions),
                    onClick = { showCloseDormantConfirm = true },
                )
            }

            DrawerActionRow(
                icon = Icons.Outlined.Delete,
                label = stringResource(strings.delete_session),
                onClick = {
                    if (service == null || activeSession == null) return@DrawerActionRow
                    sessionToDelete = activeSession
                    showDeleteConfirm = true
                },
                enabled = activeSession != null,
                tileColor = MaterialTheme.colorScheme.errorContainer,
                onTileColor = MaterialTheme.colorScheme.onErrorContainer,
                labelColor = MaterialTheme.colorScheme.error,
            )

            DrawerActionRow(
                icon = Icons.AutoMirrored.Filled.ExitToApp,
                label = stringResource(strings.logout),
                onClick = {
                    // Respect the "Confirm exit" setting: ask before closing the app.
                    if (Settings.confirm_exit) {
                        showExitConfirm = true
                    } else {
                        service?.actionExit()
                    }
                },
            )
        }
    }

    if (showDeleteConfirm && sessionToDelete != null) {
        AlertDialog(
            onDismissRequest = {
                showDeleteConfirm = false
                sessionToDelete = null
            },
            shape = XyzShapes.Dialog,
            containerColor = MaterialTheme.colorScheme.surfaceContainerHigh,
            title = { Text(text = stringResource(strings.delete_session)) },
            text = { Text(text = stringResource(strings.delete_session_confirm)) },
            confirmButton = {
                Button(
                    onClick = {
                        showDeleteConfirm = false
                        sessionToDelete?.let { deleteSession(it) }
                        sessionToDelete = null
                    },
                    colors =
                        ButtonDefaults.buttonColors(
                            containerColor = MaterialTheme.colorScheme.error,
                            contentColor = MaterialTheme.colorScheme.onError,
                        ),
                ) {
                    Text(text = stringResource(strings.delete))
                }
            },
            dismissButton = {
                TextButton(
                    onClick = {
                        showDeleteConfirm = false
                        sessionToDelete = null
                    },
                ) {
                    Text(text = stringResource(strings.cancel))
                }
            },
        )
    }

    if (showExitConfirm) {
        AlertDialog(
            onDismissRequest = { showExitConfirm = false },
            shape = XyzShapes.Dialog,
            containerColor = MaterialTheme.colorScheme.surfaceContainerHigh,
            title = { Text(text = stringResource(strings.confirm_exit)) },
            confirmButton = {
                Button(
                    onClick = {
                        showExitConfirm = false
                        service?.actionExit()
                    },
                ) {
                    Text(text = stringResource(strings.logout))
                }
            },
            dismissButton = {
                TextButton(onClick = { showExitConfirm = false }) { Text(text = stringResource(strings.cancel)) }
            },
        )
    }

    if (showCloseDormantConfirm) {
        AlertDialog(
            onDismissRequest = { showCloseDormantConfirm = false },
            shape = XyzShapes.Dialog,
            containerColor = MaterialTheme.colorScheme.surfaceContainerHigh,
            title = { Text(text = stringResource(strings.close_saved_sessions)) },
            text = { Text(text = stringResource(strings.close_saved_sessions_confirm)) },
            confirmButton = {
                Button(
                    onClick = {
                        showCloseDormantConfirm = false
                        service?.closeDormantSessions()
                    },
                ) {
                    Text(text = stringResource(strings.close_sessions))
                }
            },
            dismissButton = {
                TextButton(onClick = { showCloseDormantConfirm = false }) {
                    Text(text = stringResource(strings.cancel))
                }
            },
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
// fresh emulator whose colors reset to Termux defaults, and the composable only
// calls applyTerminalColors on recomposition/layout — so a switched or added
// ("other") session would otherwise render with the default palette, making the
// shell prompt (ANSI colors) mismatch the themed app until a relayout. The
// last-applied signature lives on the view tag, so this is cheap + idempotent.
private fun reapplyTerminalColors(view: TerminalView) {
    val sig = view.tag as? TerminalColorSignature ?: return
    if (sig.colors == null || sig.colors.isEmpty) return
    view.applyTerminalColors(sig.onSurface, sig.surface, sig.colors)
}

// Point the on-screen extra-keys row at the live session so TAB/arrow keys
// emit into the right shell. Posted: at attach time virtualKeysView may still
// be null (its own AndroidView factory runs a frame later), so a direct
// assignment would silently no-op and leave the keys dead until a manual
// switch. A post() retries on the next frame, after both views exist.
private fun wireExtraKeysClient() {
    terminalView.get()?.post {
        val session = terminalView.get()?.mTermSession ?: return@post
        virtualKeysView.get()?.virtualKeysViewClient = VirtualKeysListener(session)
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
    val last = tag as? TerminalColorSignature
    if (last?.colors == terminalColors && last.surface == surfaceColor && last.onSurface == onSurfaceColor) {
        return
    }
    // Seed the per-view signature and the process-wide palette BEFORE an
    // emulator exists. The first session attaches asynchronously, so returning
    // early here would leave it with termux default ANSI colors (green prompt).
    tag = TerminalColorSignature(terminalColors, surfaceColor, onSurfaceColor)
    TerminalColors.COLOR_SCHEME.updateWith(terminalColors)
    if (mEmulator == null) return

    this.onScreenUpdated()
    mEmulator?.mColors?.reset()

    val cursorColor =
        terminalColors.getProperty("cursor")?.let { runCatching { it.toColorInt() }.getOrNull() } ?: onSurfaceColor

    mEmulator?.mColors?.mCurrentColors?.apply {
        set(TextStyle.COLOR_INDEX_FOREGROUND, onSurfaceColor)
        set(TextStyle.COLOR_INDEX_BACKGROUND, surfaceColor)
        set(TextStyle.COLOR_INDEX_CURSOR, cursorColor)
    }

    invalidate()
}
