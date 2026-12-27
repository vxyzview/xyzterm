@file:OptIn(androidx.compose.material3.ExperimentalMaterial3ExpressiveApi::class)

package com.xyzterm.components.compose.m3

import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.layout.size
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Switch
import androidx.compose.material3.SwitchDefaults
import androidx.compose.runtime.Composable
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.unit.dp
import com.xyzterm.icons.XyzIcons

/**
 * The board's switch: 52x32, primary track with a checked thumb carrying a check glyph, outline track with a small
 * outline thumb when off.
 */
@Composable
fun XyzSwitch(
    checked: Boolean,
    onCheckedChange: ((Boolean) -> Unit)?,
    modifier: Modifier = Modifier,
    enabled: Boolean = true,
    interactionSource: MutableInteractionSource? = null,
) {
    val scheme = MaterialTheme.colorScheme
    Switch(
        checked = checked,
        onCheckedChange = onCheckedChange,
        enabled = enabled,
        modifier = modifier,
        interactionSource = interactionSource,
        thumbContent =
            if (checked) {
                {
                    Icon(
                        imageVector = XyzIcons.Check,
                        contentDescription = null,
                        modifier = Modifier.size(16.dp),
                    )
                }
            } else {
                null
            },
        colors =
            SwitchDefaults.colors(
                checkedThumbColor = scheme.onPrimary,
                checkedTrackColor = scheme.primary,
                checkedBorderColor = Color.Transparent,
                checkedIconColor = scheme.primary,
                uncheckedThumbColor = scheme.outline,
                uncheckedTrackColor = scheme.surfaceContainerHighest,
                uncheckedBorderColor = scheme.outline,
                uncheckedIconColor = scheme.outline,
                disabledCheckedThumbColor = scheme.onPrimary.copy(alpha = 0.5f),
                disabledCheckedTrackColor = scheme.surfaceContainerHighest,
                disabledUncheckedThumbColor = scheme.outline.copy(alpha = 0.5f),
                disabledUncheckedTrackColor = scheme.surfaceContainerHighest,
                disabledUncheckedBorderColor = scheme.outline.copy(alpha = 0.5f),
            ),
    )
}
