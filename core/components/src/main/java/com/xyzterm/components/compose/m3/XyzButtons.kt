@file:OptIn(androidx.compose.material3.ExperimentalMaterial3ExpressiveApi::class)

package com.xyzterm.components.compose.m3

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.defaultMinSize
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Button
import androidx.compose.material3.ButtonDefaults
import androidx.compose.material3.ButtonShapes
import androidx.compose.material3.FilledTonalButton
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import com.xyzterm.components.compose.utils.XyzShapes

/** Button heights from the component board. */
object XyzButtonSize {
    val ExtraSmall: Dp = 32.dp
    val Default: Dp = 40.dp
    val Large: Dp = 56.dp
}

/** Filled primary action: one per view. */
@Composable
fun XyzButton(
    text: String,
    onClick: () -> Unit,
    modifier: Modifier = Modifier,
    enabled: Boolean = true,
    height: Dp = XyzButtonSize.Default,
    icon: ImageVector? = null,
    contentDescription: String? = null,
) {
    Button(
        onClick = onClick,
        enabled = enabled,
        modifier = modifier.height(height),
        shapes = ButtonShapes(XyzShapes.Pill, XyzShapes.Pressed),
        contentPadding = PaddingValues(horizontal = if (height >= XyzButtonSize.Large) 24.dp else 18.dp),
        colors =
            ButtonDefaults.buttonColors(
                containerColor = MaterialTheme.colorScheme.primary,
                contentColor = MaterialTheme.colorScheme.onPrimary,
            ),
    ) {
        ButtonLabel(text = text, icon = icon, height = height, contentDescription = contentDescription)
    }
}

/** Tonal button: secondary action, e.g. Cancel. */
@Composable
fun XyzTonalButton(
    text: String,
    onClick: () -> Unit,
    modifier: Modifier = Modifier,
    enabled: Boolean = true,
    height: Dp = XyzButtonSize.Default,
    icon: ImageVector? = null,
    contentDescription: String? = null,
) {
    FilledTonalButton(
        onClick = onClick,
        enabled = enabled,
        modifier = modifier.height(height),
        shapes = ButtonShapes(XyzShapes.Pill, XyzShapes.Pressed),
        contentPadding = PaddingValues(horizontal = if (height >= XyzButtonSize.Large) 24.dp else 18.dp),
        colors =
            ButtonDefaults.filledTonalButtonColors(
                containerColor = MaterialTheme.colorScheme.secondaryContainer,
                contentColor = MaterialTheme.colorScheme.onSecondaryContainer,
            ),
    ) {
        ButtonLabel(text = text, icon = icon, height = height, contentDescription = contentDescription)
    }
}

/** Outlined button. */
@Composable
fun XyzOutlinedButton(
    text: String,
    onClick: () -> Unit,
    modifier: Modifier = Modifier,
    enabled: Boolean = true,
    height: Dp = XyzButtonSize.Default,
    icon: ImageVector? = null,
    contentDescription: String? = null,
) {
    OutlinedButton(
        onClick = onClick,
        enabled = enabled,
        modifier = modifier.height(height),
        shapes = ButtonShapes(XyzShapes.Pill, XyzShapes.Pressed),
        contentPadding = PaddingValues(horizontal = if (height >= XyzButtonSize.Large) 24.dp else 18.dp),
        colors =
            ButtonDefaults.outlinedButtonColors(
                containerColor = Color.Transparent,
                contentColor = MaterialTheme.colorScheme.onSurfaceVariant,
            ),
    ) {
        ButtonLabel(text = text, icon = icon, height = height, contentDescription = contentDescription)
    }
}

/** Text button. */
@Composable
fun XyzTextButton(
    text: String,
    onClick: () -> Unit,
    modifier: Modifier = Modifier,
    enabled: Boolean = true,
    height: Dp = XyzButtonSize.Default,
    icon: ImageVector? = null,
    color: Color = MaterialTheme.colorScheme.primary,
    contentDescription: String? = null,
) {
    TextButton(
        onClick = onClick,
        enabled = enabled,
        modifier = modifier.height(height),
        shapes = ButtonShapes(XyzShapes.Pill, XyzShapes.Pressed),
        contentPadding = PaddingValues(horizontal = 18.dp),
        colors =
            ButtonDefaults.textButtonColors(
                containerColor = Color.Transparent,
                contentColor = color,
            ),
    ) {
        ButtonLabel(text = text, icon = icon, height = height, contentDescription = contentDescription)
    }
}

/** Destructive filled action (e.g. Delete session). */
@Composable
fun XyzDeleteButton(
    text: String,
    onClick: () -> Unit,
    modifier: Modifier = Modifier,
    enabled: Boolean = true,
    height: Dp = XyzButtonSize.Default,
    icon: ImageVector? = null,
    contentDescription: String? = null,
) {
    Button(
        onClick = onClick,
        enabled = enabled,
        modifier = modifier.height(height),
        shapes = ButtonShapes(XyzShapes.Pill, XyzShapes.Pressed),
        contentPadding = PaddingValues(horizontal = if (height >= XyzButtonSize.Large) 24.dp else 18.dp),
        colors =
            ButtonDefaults.buttonColors(
                containerColor = MaterialTheme.colorScheme.errorContainer,
                contentColor = MaterialTheme.colorScheme.onErrorContainer,
            ),
    ) {
        ButtonLabel(text = text, icon = icon, height = height, contentDescription = contentDescription)
    }
}

@Composable
private fun ButtonLabel(
    text: String,
    icon: ImageVector?,
    height: Dp,
    contentDescription: String?,
) {
    val labelStyle = MaterialTheme.typography.buttonLabel
    if (icon != null) {
        Icon(
            imageVector = icon,
            contentDescription = contentDescription,
            modifier = Modifier.size(if (height >= XyzButtonSize.Large) 21.dp else 18.dp),
        )
        Spacer(modifier = Modifier.width(8.dp))
    }
    Text(
        text = text,
        style =
            labelStyle.copy(
                fontSize =
                    when {
                        height >= XyzButtonSize.Large -> 17.sp
                        height <= XyzButtonSize.ExtraSmall -> 13.sp
                        else -> 14.sp
                    },
            ),
        fontWeight = FontWeight.Bold,
    )
}

/** Connected segmented buttons: replaces radio dialogs for small fixed choices. */
@Composable
fun <T> XyzSegmentedButtons(
    options: List<T>,
    selected: T?,
    onSelect: (T) -> Unit,
    modifier: Modifier = Modifier,
    height: Dp = 48.dp,
    label: @Composable (T) -> String,
    enabled: (T) -> Boolean = { true },
) {
    Row(modifier = modifier, horizontalArrangement = Arrangement.spacedBy(2.dp)) {
        options.forEachIndexed { index, option ->
            val isSelected = option == selected
            val shape =
                when {
                    // The active segment is always a full pill; inactive segments
                    // keep the connected outer corners of the group.
                    options.size == 1 || isSelected -> RoundedCornerShape(24.dp)
                    index == 0 ->
                        RoundedCornerShape(topStart = 24.dp, bottomStart = 24.dp, topEnd = 8.dp, bottomEnd = 8.dp)
                    index == options.lastIndex ->
                        RoundedCornerShape(topStart = 8.dp, bottomStart = 8.dp, topEnd = 24.dp, bottomEnd = 24.dp)
                    else -> RoundedCornerShape(8.dp)
                }
            val optionEnabled = enabled(option)
            XyzPressableSurface(
                onClick = { if (optionEnabled) onSelect(option) },
                enabled = optionEnabled,
                modifier = Modifier.weight(1f).height(height),
                shape = shape,
                pressedShape = XyzShapes.Pressed,
                color =
                    if (isSelected) {
                        MaterialTheme.colorScheme.primary
                    } else {
                        MaterialTheme.colorScheme.surfaceContainerHighest
                    },
                contentColor =
                    if (isSelected) {
                        MaterialTheme.colorScheme.onPrimary
                    } else {
                        MaterialTheme.colorScheme.onSurface
                    },
            ) {
                Row(
                    modifier = Modifier.defaultMinSize(minHeight = height),
                    horizontalArrangement = Arrangement.Center,
                    verticalAlignment = androidx.compose.ui.Alignment.CenterVertically,
                ) {
                    if (isSelected) {
                        Icon(
                            imageVector = com.xyzterm.icons.XyzIcons.Check,
                            contentDescription = null,
                            modifier = Modifier.size(16.dp),
                        )
                        Spacer(modifier = Modifier.width(6.dp))
                    }
                    Text(
                        text = label(option),
                        style = MaterialTheme.typography.labelLarge,
                        fontWeight = if (isSelected) FontWeight.Bold else FontWeight.SemiBold,
                        maxLines = 1,
                    )
                }
            }
        }
    }
}
