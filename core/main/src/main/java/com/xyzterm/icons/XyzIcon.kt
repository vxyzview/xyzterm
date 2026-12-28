package com.xyzterm.icons

import androidx.compose.material3.Icon
import androidx.compose.material3.LocalContentColor
import androidx.compose.runtime.Composable
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.res.painterResource

@Composable
fun XyzIcon(
    icon: Icon,
    modifier: Modifier = Modifier,
    contentDescription: String? = null,
    tint: Color = LocalContentColor.current,
) {
    when (icon) {
        is Icon.ResourceIcon ->
            Icon(
                painter = painterResource(icon.drawableRes),
                contentDescription = contentDescription,
                modifier = modifier,
                tint = tint,
            )

        is Icon.VectorIcon ->
            Icon(
                imageVector = icon.vector,
                contentDescription = contentDescription,
                modifier = modifier,
                tint = tint,
            )
    }
}
