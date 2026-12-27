package com.xyzterm.components.compose.preferences.switch

import androidx.compose.foundation.ExperimentalFoundationApi
import androidx.compose.foundation.combinedClickable
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.width
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.material3.ripple
import androidx.compose.runtime.Composable
import androidx.compose.runtime.remember
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import com.xyzterm.components.compose.m3.XyzIconTile
import com.xyzterm.components.compose.m3.XyzSwitch
import com.xyzterm.components.compose.preferences.base.PreferenceTemplate
import com.xyzterm.components.compose.utils.pressScale

/**
 * A Preference that provides a two-state toggleable option.
 *
 * @author Aquiles Trindade (trindadedev).
 */
@OptIn(ExperimentalFoundationApi::class)
@Composable
fun PreferenceSwitch(
    checked: Boolean,
    onCheckedChange: (Boolean) -> Unit,
    label: String,
    modifier: Modifier = Modifier,
    description: String? = null,
    singleLineDescription: Boolean = false,
    onLongClick: (() -> Unit)? = null,
    enabled: Boolean = true,
    onClick: (() -> Unit)? = null,
    startWidget: (@Composable () -> Unit)? = null,
    endWidget: (@Composable () -> Unit)? = null,
    icon: ImageVector? = null,
    tileContainerColor: Color? = null,
    tileContentColor: Color? = null,
) {
    val interactionSource = remember { MutableInteractionSource() }

    PreferenceTemplate(
        modifier =
            modifier
                .pressScale(enabled = enabled)
                .combinedClickable(
                    enabled = enabled,
                    indication = ripple(),
                    onLongClick = {
                        if (onLongClick != null) {
                            onLongClick()
                        }
                    },
                    interactionSource = interactionSource,
                    onClick = {
                        if (onClick != null) {
                            onClick()
                        } else {
                            onCheckedChange(!checked)
                        }
                    },
                ),
        contentModifier = Modifier.fillMaxHeight(),
        title = { Text(text = label) },
        description = {
            description?.let {
                Text(
                    text = it,
                    overflow = TextOverflow.Ellipsis,
                    maxLines = if (singleLineDescription) 1 else Int.MAX_VALUE,
                )
            }
        },
        startWidget =
            startWidget
                ?: icon?.let {
                    {
                        XyzIconTile(
                            icon = it,
                            containerColor = tileContainerColor ?: MaterialTheme.colorScheme.secondaryContainer,
                            contentColor = tileContentColor ?: MaterialTheme.colorScheme.onSecondaryContainer,
                        )
                    }
                },
        endWidget = {
            Row(verticalAlignment = Alignment.CenterVertically) {
                endWidget?.invoke()
                if (endWidget != null) {
                    Spacer(modifier = Modifier.width(4.dp))
                }
                XyzSwitch(
                    checked = checked,
                    onCheckedChange = onCheckedChange,
                    enabled = enabled,
                    interactionSource = interactionSource,
                    modifier = Modifier.padding(start = 4.dp),
                )
            }
        },
        enabled = enabled,
    )
}
