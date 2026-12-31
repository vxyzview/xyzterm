package com.xyzterm.components

import androidx.compose.foundation.gestures.detectHorizontalDragGestures
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.systemBarsPadding
import androidx.compose.foundation.layout.width
import androidx.compose.material3.DrawerDefaults
import androidx.compose.material3.DrawerState
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.ModalDrawerSheet
import androidx.compose.material3.ModalNavigationDrawer
import androidx.compose.material3.PermanentDrawerSheet
import androidx.compose.material3.PermanentNavigationDrawer
import androidx.compose.runtime.Composable
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.LocalWindowInfo
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import com.xyzterm.components.compose.utils.XyzShapes
import com.xyzterm.settings.Settings
import kotlinx.coroutines.launch

/** Edge zone that opens the drawer; inside it the terminal cannot start a gesture. */
private val EdgeSwipeWidth = 24.dp

@Composable
fun getDrawerWidth(): Dp {
    val density = LocalDensity.current
    val widthPx = LocalWindowInfo.current.containerSize.width
    val width = with(density) { (widthPx * 0.83f).toDp() }
    // A modal drawer is a side panel, not a page: stop growing on tablets.
    return width.coerceAtMost(420.dp)
}

@Composable
fun ResponsiveDrawer(
    drawerState: DrawerState,
    fullscreen: Boolean,
    edgeToEdge: Boolean = false,
    mainContent: @Composable () -> Unit,
    sheetContent: @Composable ColumnScope.() -> Unit,
) {
    // containerSize is PIXELS: convert via density or the threshold fires on
    // ordinary phones (1080px ≈ 400dp) instead of real tablets.
    val density = LocalDensity.current
    val screenWidthDp = with(density) { LocalWindowInfo.current.containerSize.width.toDp() }
    val isPermanentDrawer =
        remember(screenWidthDp, Settings.desktop_mode) {
            Settings.desktop_mode && screenWidthDp >= Breakpoints.PermanentDrawerWidth
        }
    val rootModifier =
        if (edgeToEdge) {
            Modifier.imePadding()
        } else {
            Modifier.imePadding().systemBarsPadding()
        }
    val drawerWindowInsets = if (fullscreen || edgeToEdge) WindowInsets() else DrawerDefaults.windowInsets

    if (isPermanentDrawer) {
        PermanentNavigationDrawer(
            content = mainContent,
            modifier = rootModifier,
            drawerContent = {
                PermanentDrawerSheet(
                    windowInsets = drawerWindowInsets,
                    modifier = Modifier.width(324.dp),
                    drawerShape = XyzShapes.Sidebar,
                    drawerContainerColor = MaterialTheme.colorScheme.surfaceContainerLow,
                    content = sheetContent,
                )
            },
        )
    } else {
        val scope = rememberCoroutineScope()
        ModalNavigationDrawer(
            modifier = rootModifier,
            drawerState = drawerState,
            scrimColor = Color.Black.copy(alpha = 0.64f),
            // Full-surface gestures turned every horizontal pinch movement into a
            // drawer drag. Only the edge strip below opens it; while it is open the
            // sheet still accepts a swipe to close.
            gesturesEnabled = drawerState.isOpen,
            content = {
                Box {
                    mainContent()
                    if (!drawerState.isOpen) {
                        Box(
                            modifier =
                                Modifier.align(Alignment.CenterStart)
                                    .fillMaxHeight()
                                    .width(EdgeSwipeWidth)
                                    .pointerInput(drawerState) {
                                        val threshold = EdgeSwipeWidth.toPx()
                                        var dragged = 0f
                                        detectHorizontalDragGestures(
                                            onDragStart = { dragged = 0f },
                                            onHorizontalDrag = { change, dragAmount ->
                                                change.consume()
                                                dragged += dragAmount
                                                if (dragged > threshold) {
                                                    dragged = -Float.MAX_VALUE
                                                    scope.launch { drawerState.open() }
                                                }
                                            },
                                        )
                                    },
                        )
                    }
                }
            },
            drawerContent = {
                ModalDrawerSheet(
                    windowInsets = drawerWindowInsets,
                    modifier = Modifier.width(getDrawerWidth()),
                    drawerShape = XyzShapes.Sidebar,
                    drawerContainerColor = MaterialTheme.colorScheme.surfaceContainerLow,
                    content = sheetContent,
                )
            },
        )
    }
}
