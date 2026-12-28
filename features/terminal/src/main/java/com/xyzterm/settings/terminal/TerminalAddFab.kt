package com.xyzterm.settings.terminal

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import com.xyzterm.components.compose.m3.XyzPressableSurface
import com.xyzterm.icons.XyzIcons

/** Primary floating add action shared by the terminal snippets, binds and SSH profile screens. */
@Composable
fun TerminalAddFab(
    text: String,
    onClick: () -> Unit,
    modifier: Modifier = Modifier,
) {
    XyzPressableSurface(
        onClick = onClick,
        shape = RoundedCornerShape(16.dp),
        pressedShape = RoundedCornerShape(12.dp),
        color = MaterialTheme.colorScheme.primary,
        contentColor = MaterialTheme.colorScheme.onPrimary,
        shadowElevation = 6.dp,
        modifier = modifier.height(56.dp),
    ) {
        Row(
            modifier = Modifier.padding(start = 20.dp, end = 24.dp),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(10.dp),
        ) {
            Icon(imageVector = XyzIcons.Add, contentDescription = null, modifier = Modifier.size(24.dp))
            Text(text = text, fontSize = 16.sp, fontWeight = FontWeight.ExtraBold)
        }
    }
}
