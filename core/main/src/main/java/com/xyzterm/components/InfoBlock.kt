package com.xyzterm.components

import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.RectangleShape
import androidx.compose.ui.graphics.Shape
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.role
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.dp
import com.xyzterm.components.compose.preferences.base.LocalInPreferenceGroup
import com.xyzterm.components.compose.utils.XyzShapes
import com.xyzterm.components.compose.utils.cardBorder
import com.xyzterm.theme.onWarningSurface
import com.xyzterm.theme.warningSurface

/**
 * Tonal note used for hints and warnings. Inside a [com.xyzterm.components.compose.preferences.base.PreferenceGroup] it
 * becomes a full-width highlighted row; elsewhere it is a standalone card with the standard 16dp side inset.
 */
@Composable
fun InfoBlock(
    modifier: Modifier = Modifier,
    text: String,
    icon: @Composable (() -> Unit)? = null,
    shape: Shape = XyzShapes.Card,
    warning: Boolean = false,
    onClick: (() -> Unit)? = null,
) {
    val inGroup = LocalInPreferenceGroup.current
    val containerColor =
        when {
            warning -> MaterialTheme.colorScheme.warningSurface
            inGroup -> MaterialTheme.colorScheme.surfaceContainerHigh
            else -> MaterialTheme.colorScheme.secondaryContainer
        }
    val contentColor =
        when {
            warning -> MaterialTheme.colorScheme.onWarningSurface
            inGroup -> MaterialTheme.colorScheme.onSurface
            else -> MaterialTheme.colorScheme.onSecondaryContainer
        }
    val clickableModifier =
        Modifier.semantics(mergeDescendants = true) { if (onClick != null) role = Role.Button }
            .clickable(enabled = onClick != null, onClick = { onClick?.invoke() })

    Surface(
        modifier =
            modifier
                .then(if (inGroup) Modifier else Modifier.padding(horizontal = 16.dp))
                .fillMaxWidth()
                .then(clickableModifier),
        shape = if (inGroup) RectangleShape else shape,
        color = containerColor,
        contentColor = contentColor,
        border = if (warning || inGroup) null else cardBorder(),
    ) {
        Row(
            modifier = Modifier.fillMaxWidth().padding(horizontal = 20.dp, vertical = 16.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            if (icon != null) {
                Box(modifier = Modifier.size(24.dp), contentAlignment = Alignment.Center) {
                    icon()
                }
            }
            Text(
                text = text,
                style = MaterialTheme.typography.bodyMedium,
                color = contentColor,
                modifier = if (icon != null) Modifier.padding(start = 12.dp) else Modifier,
            )
        }
    }
}
