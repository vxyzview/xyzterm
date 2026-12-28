package com.xyzterm.theme

import androidx.compose.material3.MaterialTheme
import androidx.compose.runtime.Composable
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.luminance
import androidx.core.graphics.toColorInt
import java.util.Properties

/** The terminal ANSI palette for the currently rendered theme (light/dark/AMOLED aware). */
@Composable
fun currentTerminalColors(): Properties {
    val holder = LocalThemeHolder.current
    val dark = MaterialTheme.colorScheme.background.luminance() < 0.5f
    return if (dark) holder.darkTerminalColors else holder.lightTerminalColors
}

/** Reads one `#RRGGBB` entry from a terminal palette, falling back safely on malformed values. */
fun Properties.terminalColor(key: String, fallback: Color): Color =
    getProperty(key)?.let { value -> runCatching { Color(value.toColorInt()) }.getOrNull() } ?: fallback

/** The black/white terminal canvas used by the board previews, independent of the color theme hue. */
@Composable
fun terminalPreviewBackground(): Color =
    if (MaterialTheme.colorScheme.background.luminance() < 0.5f) Color.Black else Color.White
