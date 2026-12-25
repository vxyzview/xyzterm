package com.xyzterm.utils

import android.content.Context
import android.graphics.Bitmap
import android.graphics.Canvas
import android.graphics.Paint
import android.graphics.RectF
import androidx.compose.material3.ColorScheme
import androidx.compose.material3.dynamicDarkColorScheme
import androidx.compose.material3.dynamicLightColorScheme
import androidx.compose.ui.graphics.toArgb
import androidx.core.content.ContextCompat
import androidx.core.graphics.createBitmap
import com.xyzterm.resources.drawables
import com.xyzterm.settings.Settings
import com.xyzterm.theme.DYNAMIC_THEME_ID
import com.xyzterm.theme.currentTheme
import com.xyzterm.theme.supportsDynamicTheming

/**
 * Shared Material 3 Expressive treatment for every xyzterm notification: the current theme's primary as the accent
 * color, and a large icon drawn as a tonal squircle tile (primaryContainer background, terminal glyph in
 * onPrimaryContainer) so the expanded shade shows a designed app tile instead of the bare small icon.
 */
object XyzNotifications {
    @Volatile private var cachedIcon: Bitmap? = null

    @Volatile private var cachedContainerColor: Int = 0

    @Volatile private var cachedGlyphColor: Int = 0

    private fun scheme(context: Context): ColorScheme {
        // Match XyzTheme's resolved scheme for the colors this class reads (primary,
        // primaryContainer): "dynamic" is the wallpaper-derived scheme (currentTheme falls
        // back to omColor for that id), and AMOLED only rewrites background/surface, which
        // the accent and icon tile never use.
        if (Settings.theme == DYNAMIC_THEME_ID && supportsDynamicTheming()) {
            return if (isDarkTheme(context)) dynamicDarkColorScheme(context) else dynamicLightColorScheme(context)
        }
        val holder = currentTheme.value
        return if (isDarkTheme(context)) holder.darkScheme else holder.lightScheme
    }

    /** Theme primary as an Android color int, for `setColor` accents on notification builders. */
    fun accentColor(context: Context): Int = scheme(context).primary.toArgb()

    /** Squircle-tile large icon in current theme colors; rebuilt only when the theme colors change. */
    fun largeIcon(context: Context): Bitmap {
        val colors = scheme(context)
        val container = colors.primaryContainer.toArgb()
        val glyph = colors.onPrimaryContainer.toArgb()
        cachedIcon?.let {
            if (cachedContainerColor == container && cachedGlyphColor == glyph) return it
        }
        synchronized(this) {
            cachedIcon?.let {
                if (cachedContainerColor == container && cachedGlyphColor == glyph) return it
            }
            val built = buildLargeIcon(context, container, glyph)
            cachedContainerColor = container
            cachedGlyphColor = glyph
            cachedIcon = built
            return built
        }
    }

    private fun buildLargeIcon(context: Context, containerColor: Int, glyphColor: Int): Bitmap {
        val size = 192
        val bitmap = createBitmap(size, size)
        val canvas = Canvas(bitmap)
        val paint = Paint(Paint.ANTI_ALIAS_FLAG).apply { color = containerColor }
        val corner = size * 0.28f
        canvas.drawRoundRect(RectF(0f, 0f, size.toFloat(), size.toFloat()), corner, corner, paint)
        val drawable = ContextCompat.getDrawable(context, drawables.terminal)
        if (drawable != null) {
            val inset = size / 4
            drawable.mutate().setTint(glyphColor)
            drawable.setBounds(inset, inset, size - inset, size - inset)
            drawable.draw(canvas)
        }
        return bitmap
    }
}
