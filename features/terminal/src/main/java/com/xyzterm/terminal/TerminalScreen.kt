@file:OptIn(androidx.compose.material3.ExperimentalMaterial3ExpressiveApi::class)

package com.xyzterm.terminal

import android.content.Intent
import android.graphics.Typeface
import androidx.activity.compose.BackHandler
import androidx.compose.animation.animateColorAsState
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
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
import androidx.compose.material.icons.filled.Add
import androidx.compose.material.icons.filled.Menu
import androidx.compose.material.icons.filled.MoreVert
import androidx.compose.material.icons.outlined.Edit
import androidx.compose.material.icons.outlined.Settings
import androidx.compose.material3.DrawerState
import androidx.compose.material3.DrawerValue
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.Icon
import androidx.compose.material3.LoadingIndicator
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Scaffold
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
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
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.toArgb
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
import com.termux.terminal.TerminalColors
import com.termux.terminal.TextStyle
import com.termux.view.TerminalView
import com.xyzterm.activities.settings.SettingsActivity
import com.xyzterm.activities.terminal.Terminal
import com.xyzterm.commands.ActionContext
import com.xyzterm.commands.CommandProvider
import com.xyzterm.commands.KeybindingsManager
import com.xyzterm.commands.global.TerminalActionCommands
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
import com.xyzterm.components.compose.preferences.base.ProvideIsExpandedScreen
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
                        if (showSearch) {
                            ScrollbackSearchBar(onDismiss = { showSearch = false })
                        } else {
                            SessionTabStrip(terminalActivity, scope)
                        }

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
                modifier = Modifier.fillMaxWidth().padding(horizontal = 18.dp),
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(12.dp),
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
                SessionTitle(terminalActivity)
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
private fun SessionTitle(terminalActivity: Terminal) {
    val binder = terminalActivity.sessionBinder?.get()
    val name = binder?.getService()?.currentSession?.value ?: stringResource(strings.default_session_name)
    val session = binder?.getSession(name)
    val liveTitle = session?.let { TerminalLiveState.titles[it] }
    val cwd = session?.let { TerminalLiveState.cwds[it] }
    Column {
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
    val terminalColors = if (isDarkMode) currentTheme.darkTerminalColors else currentTheme.lightTerminalColors
    val terminalBackground = Color(surfaceColor)
    Box(
        modifier =
            Modifier.fillMaxWidth()
                .weight(1f)
                .padding(start = 8.dp, end = 8.dp, bottom = 8.dp)
                .clip(RoundedCornerShape(24.dp))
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
            modifier = Modifier.fillMaxSize().padding(horizontal = 14.dp, vertical = 16.dp),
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
            // ── Brand row ──────────────────────────────────────────────
            Row(
                modifier = Modifier.fillMaxWidth().padding(start = 20.dp, end = 20.dp, top = 20.dp, bottom = 4.dp),
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(14.dp),
            ) {
                XyzIconTile(
                    icon = XyzIcons.Terminal,
                    size = 56.dp,
                    iconSize = 28.dp,
                    containerColor = MaterialTheme.colorScheme.primaryContainer,
                    contentColor = MaterialTheme.colorScheme.onPrimaryContainer,
                )
                Column(modifier = Modifier.weight(1f)) {
                    Text(
                        text = stringResource(strings.app_name),
                        fontSize = 24.sp,
                        lineHeight = 28.sp,
                        fontWeight = FontWeight.ExtraBold,
                    )
                    Text(
                        text = stringResource(strings.developed_by),
                        fontSize = 13.sp,
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                    )
                }
                XyzIconButton(
                    icon = XyzIcons.Settings,
                    contentDescription = stringResource(strings.settings),
                    onClick = { context.startActivity(Intent(context, SettingsActivity::class.java)) },
                    size = 48.dp,
                    iconSize = 24.dp,
                    containerColor = MaterialTheme.colorScheme.secondaryContainer,
                    contentColor = MaterialTheme.colorScheme.onSecondaryContainer,
                )
            }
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
            XyzPressableSurface(
                onClick = {
                    if (hasDormantSessions) {
                        showCloseDormantConfirm = true
                    } else {
                        toast(strings.session_empty)
                    }
                },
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

            XyzPressableSurface(
                onClick = {
                    sessionToDelete = activeSession
                    showDeleteConfirm = true
                },
                enabled = activeSession != null,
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