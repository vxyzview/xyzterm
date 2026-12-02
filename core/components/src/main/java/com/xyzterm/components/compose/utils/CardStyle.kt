package com.xyzterm.components.compose.utils

import androidx.compose.foundation.BorderStroke
import androidx.compose.material3.MaterialTheme
import androidx.compose.runtime.Composable
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.unit.dp

/**
 * Shared hairline for tonal cards. On the AMOLED scheme the whole surface family collapses to (near) black, so a
 * `surfaceContainerLow` card becomes invisible against the background. In that case every card gets the same subtle
 * outline (matching the setup flow's cards); on every other scheme the tonal fill is enough and no border is drawn.
 *
 * Use it on every card-like surface so lists, drawer rows and settings read the same on every theme.
 */
@Composable
fun cardBorder(): BorderStroke? {
    val scheme = MaterialTheme.colorScheme
    return if (scheme.background == Color.Black) {
        BorderStroke(1.dp, scheme.outlineVariant.copy(alpha = 0.5f))
    } else {
        null
    }
}
