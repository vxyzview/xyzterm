package com.xyzterm.theme

import android.app.Activity
import android.os.Build
import android.util.LruCache
import androidx.annotation.ChecksSdkIntAtLeast
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.ColorScheme
import androidx.compose.material3.LocalTextStyle
import androidx.compose.material3.MaterialExpressiveTheme
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.MotionScheme
import androidx.compose.material3.Surface
import androidx.compose.material3.dynamicDarkColorScheme
import androidx.compose.material3.dynamicLightColorScheme
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.derivedStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.staticCompositionLocalOf
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.luminance
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalView
import androidx.compose.ui.unit.dp
import androidx.core.view.WindowCompat
import com.google.android.material.color.MaterialColors
import com.xyzterm.components.compose.m3.XyzSnackbarHost
import com.xyzterm.settings.Settings
import com.xyzterm.utils.isDarkTheme

// Resolved by id so startup only builds the selected theme; the full list is
// built lazily when the theme picker reads it.
val currentTheme = derivedStateOf {
    when (Settings.theme) {
        "lime" -> lime
        "tokyonight" -> tokyonight
        "gruvbox" -> gruvbox
        "ayu" -> ayu
        "amber" -> amber
        else -> omColor
    }
}

/** Sentinel theme id for the device's wallpaper-derived dynamic (Material You) colors. Always on. */
const val DYNAMIC_THEME_ID = "dynamic"

val LocalThemeHolder = staticCompositionLocalOf<ThemeHolder> { error("No ThemeHolder state provided") }

@Composable
fun XyzTheme(
    darkTheme: Boolean = isDarkTheme(LocalContext.current),
    highContrastDarkTheme: Boolean = Settings.amoled,
    dynamicColor: Boolean = Settings.theme == DYNAMIC_THEME_ID,
    content: @Composable () -> Unit,
) {
    val context = LocalContext.current
    val darkThemeState = remember(darkTheme) { darkTheme }
    val amoledState = remember(highContrastDarkTheme) { highContrastDarkTheme }
    val dynamicState = remember(dynamicColor) { dynamicColor }
    // ponytail: key memoization on the resolved theme id too. Without it, switching
    // between two non-dynamic themes leaves dynamicState false and the other keys
    // unchanged, so the remember block never re-runs and the scheme/holder stay stale.
    val themeId = currentTheme.value.id

    val view = LocalView.current
    DisposableEffect(view, darkTheme) {
        val window = (view.context as? Activity)?.window
        val controller = window?.let { WindowCompat.getInsetsController(it, view) }
        val previousStatus = controller?.isAppearanceLightStatusBars
        val previousNavigation = controller?.isAppearanceLightNavigationBars
        controller?.isAppearanceLightStatusBars = !darkTheme
        controller?.isAppearanceLightNavigationBars = !darkTheme
        onDispose {
            if (controller != null) {
                if (previousStatus != null) controller.isAppearanceLightStatusBars = previousStatus
                if (previousNavigation != null) controller.isAppearanceLightNavigationBars = previousNavigation
            }
        }
    }

    val (colorScheme, themeHolder) =
        remember(darkThemeState, amoledState, dynamicState, themeId) {
            var holder: ThemeHolder
            val scheme =
                if (dynamicState && supportsDynamicTheming()) {
                    holder = lime
                    when {
                        darkThemeState && amoledState -> dynamicDarkColorScheme(context).amoledScheme()
                        darkThemeState -> dynamicDarkColorScheme(context)
                        else -> dynamicLightColorScheme(context)
                    }
                } else {
                    holder = currentTheme.value
                    if (darkThemeState) {
                        if (amoledState) holder.darkScheme.amoledScheme() else holder.darkScheme
                    } else {
                        holder.lightScheme
                    }
                }
            scheme to holder
        }

    // Stable instance: a fresh Shapes on every recomposition invalidates every
    // shape-reading composable in the tree. Material 3 Expressive shape scale:
    // soft, large radii for cards, sheets and dialogs, matching XyzShapes.
    val baseShapes = MaterialTheme.shapes
    val shapes =
        remember(baseShapes) {
            baseShapes.copy(
                extraSmall = RoundedCornerShape(8.dp),
                small = RoundedCornerShape(12.dp),
                medium = RoundedCornerShape(16.dp),
                large = RoundedCornerShape(24.dp),
                extraLarge = RoundedCornerShape(32.dp),
            )
        }

    CompositionLocalProvider(LocalThemeHolder provides themeHolder) {
        // Material 3 Expressive: expressive motion (springy spatial specs) and
        // shape scale drive every Material component in the app.
        MaterialExpressiveTheme(
            colorScheme = colorScheme,
            motionScheme = remember { MotionScheme.expressive() },
            typography = rememberAppTypography(LocalContext.current),
            shapes = shapes,
        ) {
            CompositionLocalProvider(LocalTextStyle provides MaterialTheme.typography.bodyLarge) {
                Surface(color = MaterialTheme.colorScheme.background) {
                    Box {
                        content()
                        XyzSnackbarHost(modifier = Modifier.align(Alignment.BottomCenter))
                    }
                }
            }
        }
    }
}

@ChecksSdkIntAtLeast(api = Build.VERSION_CODES.S)
fun supportsDynamicTheming() = Build.VERSION.SDK_INT >= Build.VERSION_CODES.S

/**
 * AMOLED scheme: collapse the background/surface family to true black and derive the container ramp by darkening each
 * of the BASE scheme's own containers toward black. Each level scales from its ORIGINAL counterpart (copy() args
 * evaluate against the receiver, not sibling params), which preserves the tone spacing and hue so cards stay
 * distinguishable from the background while keeping the pure-black look.
 */
private fun ColorScheme.amoledScheme(): ColorScheme =
    copy(
        background = Color.Black,
        surface = Color.Black,
        surfaceDim = Color.Black,
        surfaceBright = surfaceContainerHighest.towardBlack(0.45f),
        surfaceContainerLowest = Color.Black,
        surfaceContainerLow = surfaceContainerLow.towardBlack(0.70f),
        surfaceContainer = surfaceContainer.towardBlack(0.65f),
        surfaceContainerHigh = surfaceContainerHigh.towardBlack(0.60f),
        surfaceContainerHighest = surfaceContainerHighest.towardBlack(0.55f),
    )

/** Blend [this] color toward black by [amount] (0f = unchanged, 1f = black). */
private fun Color.towardBlack(amount: Float): Color {
    if (amount <= 0f) return this
    if (amount >= 1f) return Color.Black
    return Color(
        red = red * (1f - amount),
        green = green * (1f - amount),
        blue = blue * (1f - amount),
        alpha = alpha,
    )
}

// ponytail: harmonize() is a pure color conversion but reads context + runs per
// read; cache by (color, isDark, primary) to avoid N× recompute in lists AND to
// stay correct across theme switches (harmonizeWithPrimary uses the theme primary).
// Bounded LRU: theme lists can feed many distinct colors; an unbounded map grows forever.
private val harmonizeCache = LruCache<Pair<Boolean, Pair<Long, Long>>, Int>(128)

@Composable
private fun harmonized(color: Long, isDark: Boolean): Int {
    val primary = MaterialTheme.colorScheme.primary.value
    // ponytail: exact Pair key (isDark, color, primary) — the old Long bit-packing
    // collided distinct (color, primary) tuples and was fragile to ULong inference.
    // Color.value is ULong in Compose 1.7+; coerce to Long for the key. Pair hashing
    // is exact and collision-free.
    val key = isDark to (color to primary.toLong())
    return harmonizeCache.get(key)
        ?: run {
            val ctx = LocalContext.current
            MaterialColors.harmonizeWithPrimary(ctx, color.toInt()).also { harmonizeCache.put(key, it) }
        }
}

private val ColorScheme.isDarkScheme: Boolean
    get() = background.luminance() < 0.5f

// Custom warning colors from the redesign's color-role board.
val ColorScheme.warningSurface: Color
    get() = if (isDarkScheme) Color(0xFF633F00) else Color(0xFFFFDDB4)

val ColorScheme.onWarningSurface: Color
    get() = if (isDarkScheme) Color(0xFFFFDDB4) else Color(0xFF633F00)

// Status colors
val ColorScheme.greenStatus: Color
    get() = if (isDarkScheme) Color(0xFFA6DA95) else Color(0xFF44842E)

val ColorScheme.yellowStatus: Color
    get() = if (isDarkScheme) Color(0xFFFFE082) else Color(0xFFE6AC00)
