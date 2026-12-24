package com.xyzterm.components

import android.annotation.SuppressLint
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.material3.Card
import androidx.compose.material3.CardDefaults
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.Shape
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.role
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.dp
import com.xyzterm.components.compose.preferences.base.PreferenceGroup
import com.xyzterm.components.compose.utils.XyzShapes
import com.xyzterm.theme.onWarningSurface
import com.xyzterm.theme.warningSurface

@SuppressLint("RestrictedApi")
@Composable
fun InfoBlock(
    modifier: Modifier = Modifier,
    text: String,
    icon: @Composable (() -> Unit)? = null,
    shape: Shape = XyzShapes.Card,
    warning: Boolean = false,
    onClick: (() -> Unit)? = null,
) {
    PreferenceGroup(modifier = modifier) {
        Card(
            modifier =
                Modifier.semantics(mergeDescendants = true) { if (onClick != null) role = Role.Button }
                    .padding(horizontal = 16.dp)
                    .clickable(enabled = onClick != null, onClick = { onClick?.invoke() })
                    .fillMaxWidth(),
            shape = shape,
            border = if (warning) null else com.xyzterm.components.compose.utils.cardBorder(),
            colors =
                if (warning) CardDefaults.cardColors(MaterialTheme.colorScheme.warningSurface)
                else CardDefaults.cardColors(containerColor = MaterialTheme.colorScheme.surfaceContainer),
        ) {
            Row(modifier = Modifier.fillMaxWidth().padding(16.dp), verticalAlignment = Alignment.CenterVertically) {
                if (icon != null) {
                    Box(modifier = Modifier.size(24.dp), contentAlignment = Alignment.Center) { icon() }
                }
                Text(
                    text = text,
                    style = MaterialTheme.typography.bodySmall,
                    color = if (warning) MaterialTheme.colorScheme.onWarningSurface else Color.Unspecified,
                    modifier = Modifier.padding(start = 12.dp),
                )
            }
        }
    }
}
