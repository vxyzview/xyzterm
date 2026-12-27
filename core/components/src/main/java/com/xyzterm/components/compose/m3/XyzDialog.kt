@file:OptIn(androidx.compose.material3.ExperimentalMaterial3ExpressiveApi::class)

package com.xyzterm.components.compose.m3

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.RowScope
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.luminance
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.compose.ui.window.Dialog
import androidx.compose.ui.window.DialogProperties
import com.xyzterm.components.compose.utils.XyzShapes

/** Color roles for a dialog's icon tile and inline accents. */
enum class XyzDialogTone {
    Primary,
    Secondary,
    Tertiary,
    Warning,
    Error,
}

@Composable
private fun XyzDialogTone.containerColor(): Color {
    val scheme = MaterialTheme.colorScheme
    return when (this) {
        XyzDialogTone.Primary -> scheme.primaryContainer
        XyzDialogTone.Secondary -> scheme.secondaryContainer
        XyzDialogTone.Tertiary -> scheme.tertiaryContainer
        XyzDialogTone.Warning -> if (scheme.background.luminance() < 0.5f) Color(0xFF633F00) else Color(0xFFFFDDB4)
        XyzDialogTone.Error -> scheme.errorContainer
    }
}

@Composable
private fun XyzDialogTone.contentColor(): Color {
    val scheme = MaterialTheme.colorScheme
    return when (this) {
        XyzDialogTone.Primary -> scheme.onPrimaryContainer
        XyzDialogTone.Secondary -> scheme.onSecondaryContainer
        XyzDialogTone.Tertiary -> scheme.onTertiaryContainer
        XyzDialogTone.Warning -> if (scheme.background.luminance() < 0.5f) Color(0xFFFFDDB4) else Color(0xFF633F00)
        XyzDialogTone.Error -> scheme.onErrorContainer
    }
}

/**
 * The dialog used across the app: 312 dp, 28 dp corners, surfaceContainerHigh, optional 56 dp cookie icon, centered
 * 24/30 title, 14/20 body and right-aligned pill buttons.
 */
@Composable
fun XyzDialog(
    onDismissRequest: () -> Unit,
    modifier: Modifier = Modifier,
    title: String? = null,
    icon: ImageVector? = null,
    iconContainerColor: Color? = null,
    iconContentColor: Color? = null,
    tone: XyzDialogTone? = null,
    text: String? = null,
    textStyle: TextStyle? = null,
    textColor: Color? = null,
    codeBlock: String? = null,
    codeBlockContainerColor: Color? = null,
    codeBlockContentColor: Color? = null,
    codeBlockTone: XyzDialogTone? = null,
    dismissable: Boolean = true,
    content: (@Composable ColumnScope.() -> Unit)? = null,
    buttons: (@Composable RowScope.() -> Unit)? = null,
) {
    Dialog(
        onDismissRequest = onDismissRequest,
        properties = DialogProperties(dismissOnBackPress = dismissable, dismissOnClickOutside = dismissable),
    ) {
        XyzDialogContent(
            modifier = modifier,
            title = title,
            icon = icon,
            iconContainerColor = iconContainerColor ?: tone?.containerColor(),
            iconContentColor = iconContentColor ?: tone?.contentColor(),
            text = text,
            textStyle = textStyle,
            textColor = textColor,
            codeBlock = codeBlock,
            codeBlockContainerColor = codeBlockContainerColor,
            codeBlockContentColor = codeBlockContentColor,
            codeBlockTone = codeBlockTone,
            content = content,
            buttons = buttons,
        )
    }
}

/** The dialog surface without its window, for hosts that already own a [Dialog]. */
@Composable
fun XyzDialogContent(
    modifier: Modifier = Modifier,
    title: String? = null,
    icon: ImageVector? = null,
    iconContainerColor: Color? = null,
    iconContentColor: Color? = null,
    tone: XyzDialogTone? = null,
    text: String? = null,
    textStyle: TextStyle? = null,
    textColor: Color? = null,
    codeBlock: String? = null,
    codeBlockContainerColor: Color? = null,
    codeBlockContentColor: Color? = null,
    codeBlockTone: XyzDialogTone? = null,
    content: (@Composable ColumnScope.() -> Unit)? = null,
    buttons: (@Composable RowScope.() -> Unit)? = null,
) {
    val resolvedIconContainer = iconContainerColor ?: tone?.containerColor()
    val resolvedIconContent = iconContentColor ?: tone?.contentColor()
    val resolvedCodeContainer = codeBlockContainerColor ?: codeBlockTone?.containerColor()
    val resolvedCodeContent = codeBlockContentColor ?: codeBlockTone?.contentColor()
    Surface(
        modifier = modifier.padding(horizontal = 16.dp).widthIn(max = 312.dp).fillMaxWidth(),
        shape = XyzShapes.Dialog,
        color = MaterialTheme.colorScheme.surfaceContainerHigh,
        contentColor = MaterialTheme.colorScheme.onSurface,
    ) {
        Column(modifier = Modifier.padding(24.dp)) {
            if (icon != null) {
                Box(
                    modifier = Modifier.fillMaxWidth().padding(bottom = 12.dp),
                    contentAlignment = Alignment.Center,
                ) {
                    XyzIconTile(
                        icon = icon,
                        size = 56.dp,
                        iconSize = 28.dp,
                        containerColor = resolvedIconContainer ?: MaterialTheme.colorScheme.secondaryContainer,
                        contentColor = resolvedIconContent ?: MaterialTheme.colorScheme.onSecondaryContainer,
                    )
                }
            }
            if (title != null) {
                Text(
                    text = title,
                    style = MaterialTheme.typography.dialogTitle,
                    textAlign = if (icon != null) TextAlign.Center else TextAlign.Start,
                    modifier = Modifier.fillMaxWidth().padding(bottom = 12.dp),
                )
            }
            val scrollable = rememberScrollState()
            Column(modifier = Modifier.weight(1f, fill = false).verticalScroll(scrollable)) {
                if (text != null) {
                    Text(
                        text = text,
                        style = textStyle ?: MaterialTheme.typography.bodyMedium,
                        color = textColor ?: MaterialTheme.colorScheme.onSurfaceVariant,
                    )
                }
                if (codeBlock != null) {
                    Surface(
                        modifier = Modifier.fillMaxWidth().padding(top = 12.dp),
                        shape = androidx.compose.foundation.shape.RoundedCornerShape(14.dp),
                        color = resolvedCodeContainer ?: MaterialTheme.colorScheme.surfaceContainerLowest,
                        contentColor = resolvedCodeContent ?: MaterialTheme.colorScheme.onSurface,
                    ) {
                        Text(
                            text = codeBlock,
                            style =
                                MaterialTheme.typography.bodyMedium.copy(
                                    fontFamily = androidx.compose.ui.text.font.FontFamily.Monospace,
                                    fontSize = 13.sp,
                                ),
                            modifier = Modifier.padding(horizontal = 14.dp, vertical = 12.dp),
                        )
                    }
                }
                content?.invoke(this)
            }
            if (buttons != null) {
                Row(
                    modifier = Modifier.fillMaxWidth().padding(top = 24.dp),
                    horizontalArrangement = Arrangement.End,
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    buttons()
                }
            }
        }
    }
}

/** Standard two-button confirm dialog. */
@Composable
fun XyzConfirmDialog(
    onDismissRequest: () -> Unit,
    title: String?,
    text: String,
    confirmText: String,
    onConfirm: () -> Unit,
    dismissText: String? = null,
    icon: ImageVector? = null,
    destructive: Boolean = false,
    iconContainerColor: Color? = null,
    iconContentColor: Color? = null,
    dismissable: Boolean = true,
) {
    XyzDialog(
        onDismissRequest = onDismissRequest,
        title = title,
        icon = icon,
        iconContainerColor =
            when {
                destructive -> MaterialTheme.colorScheme.errorContainer
                else -> iconContainerColor
            },
        iconContentColor =
            when {
                destructive -> MaterialTheme.colorScheme.onErrorContainer
                else -> iconContentColor
            },
        text = text,
        dismissable = dismissable,
        buttons = {
            if (dismissText != null) {
                XyzTonalButton(text = dismissText, onClick = onDismissRequest)
                androidx.compose.foundation.layout.Spacer(modifier = Modifier.size(8.dp))
            }
            if (destructive) {
                XyzDeleteButton(text = confirmText, onClick = onConfirm)
            } else {
                XyzButton(text = confirmText, onClick = onConfirm)
            }
        },
    )
}
