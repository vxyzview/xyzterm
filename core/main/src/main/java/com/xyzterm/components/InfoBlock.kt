package com.xyzterm.components

import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.material3.Card
import androidx.compose.material3.CardDefaults
import androidx.compose.material3.Icon
import androidx.compose.material3.LocalContentColor
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.Shape
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.role
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import com.xyzterm.components.compose.utils.XyzShapes
import com.xyzterm.icons.XyzIcons
import com.xyzterm.theme.onWarningSurface
import com.xyzterm.theme.warningSurface

/** Tonal information banner, 24 dp corners, 16 dp padding, 14/20 text. */
@Composable
fun InfoBlock(
    modifier: Modifier = Modifier,
    text: String,
    icon: ImageVector? = null,
    shape: Shape = XyzShapes.Card,
    warning: Boolean = false,
    horizontalMargin: Dp = 12.dp,
    containerColor: Color? = null,
    contentColor: Color? = null,
    onClick: (() -> Unit)? = null,
) {
    val resolvedIcon = icon ?: if (warning) XyzIcons.Warning else XyzIcons.Info
    Card(
        modifier =
            modifier
                .semantics(mergeDescendants = true) { if (onClick != null) role = Role.Button }
                .padding(horizontal = horizontalMargin)
                .clickable(enabled = onClick != null, onClick = { onClick?.invoke() })
                .fillMaxWidth(),
        shape = shape,
        colors =
            if (warning) {
                CardDefaults.cardColors(
                    containerColor = containerColor ?: MaterialTheme.colorScheme.warningSurface,
                    contentColor = contentColor ?: MaterialTheme.colorScheme.onWarningSurface,
                )
            } else {
                CardDefaults.cardColors(
                    containerColor = containerColor ?: MaterialTheme.colorScheme.secondaryContainer,
                    contentColor = contentColor ?: MaterialTheme.colorScheme.onSecondaryContainer,
                )
            },
    ) {
        Row(
            modifier = Modifier.fillMaxWidth().padding(16.dp),
            verticalAlignment = Alignment.Top,
        ) {
            Box(modifier = Modifier.size(24.dp), contentAlignment = Alignment.Center) {
                Icon(
                    imageVector = resolvedIcon,
                    contentDescription = null,
                    tint = LocalContentColor.current,
                    modifier = Modifier.size(22.dp),
                )
            }
            Text(
                text = text,
                style = MaterialTheme.typography.bodyMedium,
                modifier = Modifier.padding(start = 14.dp),
            )
        }
    }
}
