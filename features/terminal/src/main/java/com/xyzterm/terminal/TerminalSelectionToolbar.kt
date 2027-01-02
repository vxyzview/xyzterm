package com.xyzterm.terminal

import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.rememberScrollState
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.remember
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.IntPosition
import androidx.compose.ui.unit.IntRect
import androidx.compose.ui.unit.IntSize
import androidx.compose.ui.unit.LayoutDirection
import androidx.compose.ui.unit.dp
import androidx.compose.ui.window.Popup
import androidx.compose.ui.window.PopupPositionProvider
import androidx.compose.ui.window.PopupProperties
import com.xyzterm.components.compose.m3.XyzPressableSurface
import com.xyzterm.components.compose.utils.XyzShapes
import com.xyzterm.icons.XyzIcons
import com.xyzterm.resources.strings
import com.xyzterm.terminal.blood.TerminalSelectionState
import kotlin.math.max

/**
 * Material 3 Expressive floating action bar anchored to the selected terminal text.
 *
 * The toolbar follows the selection bounds and uses the active MaterialTheme color scheme, with pill-shaped tonal
 * actions that morph on press through [XyzPressableSurface].
 */
@Composable
internal fun TerminalSelectionToolbar(
    selection: TerminalSelectionState,
    onCopy: () -> Unit,
    onPaste: () -> Unit,
    onCopyAll: () -> Unit,
    onShare: () -> Unit,
    onDismiss: () -> Unit,
) {
    val positionProvider = remember(selection) { SelectionToolbarPositionProvider(selection) }
    val copyLabel = stringResource(strings.copy)
    val pasteLabel = stringResource(strings.paste)
    val copyAllLabel = stringResource(strings.copy_all)
    val shareLabel = stringResource(strings.share)

    Popup(
        popupPositionProvider = positionProvider,
        onDismissRequest = onDismiss,
        properties =
            PopupProperties(
                focusable = false,
                dismissOnBackPress = true,
                dismissOnClickOutside = true,
            ),
    ) {
        Surface(
            shape = XyzShapes.Card,
            color = MaterialTheme.colorScheme.surfaceContainerHigh,
            contentColor = MaterialTheme.colorScheme.onSurface,
            tonalElevation = 3.dp,
            shadowElevation = 8.dp,
            border = BorderStroke(1.dp, MaterialTheme.colorScheme.outlineVariant.copy(alpha = 0.7f)),
        ) {
            Row(
                modifier = Modifier.padding(horizontal = 6.dp, vertical = 6.dp).horizontalScroll(rememberScrollState()),
                horizontalArrangement = Arrangement.spacedBy(6.dp),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                SelectionActionButton(copyLabel, XyzIcons.Copy, onCopy)
                SelectionActionButton(pasteLabel, XyzIcons.Clipboard, onPaste)
                SelectionActionButton(copyAllLabel, XyzIcons.Copy, onCopyAll)
                SelectionActionButton(shareLabel, XyzIcons.Send, onShare)
            }
        }
    }
}

@Composable
private fun SelectionActionButton(
    label: String,
    icon: ImageVector,
    onClick: () -> Unit,
) {
    XyzPressableSurface(
        onClick = onClick,
        shape = XyzShapes.Pill,
        pressedShape = XyzShapes.Pressed,
        color = MaterialTheme.colorScheme.secondaryContainer,
        contentColor = MaterialTheme.colorScheme.onSecondaryContainer,
    ) {
        Row(
            modifier = Modifier.padding(horizontal = 12.dp, vertical = 9.dp),
            horizontalArrangement = Arrangement.spacedBy(6.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Icon(
                imageVector = icon,
                contentDescription = null,
                modifier = Modifier.size(18.dp),
            )
            Text(
                text = label,
                style = MaterialTheme.typography.labelLarge,
                fontWeight = FontWeight.SemiBold,
                maxLines = 1,
            )
        }
    }
}

private class SelectionToolbarPositionProvider(
    private val selection: TerminalSelectionState,
) : PopupPositionProvider {
    override fun calculatePosition(
        anchorBounds: IntRect,
        windowSize: IntSize,
        layoutDirection: LayoutDirection,
        popupContentSize: IntSize,
    ): IntPosition {
        val gap = 12
        val margin = 12
        val centerX = (selection.left + selection.right) / 2f
        var x = (centerX - popupContentSize.width / 2f).toInt()
        x = x.coerceIn(margin, max(margin, windowSize.width - popupContentSize.width - margin))

        var y = (selection.top - popupContentSize.height - gap).toInt()
        if (y < margin) {
            y = (selection.bottom + gap).toInt()
        }
        y = y.coerceIn(margin, max(margin, windowSize.height - popupContentSize.height - margin))
        return IntPosition(x, y)
    }
}
