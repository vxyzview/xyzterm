@file:OptIn(androidx.compose.material3.ExperimentalMaterial3ExpressiveApi::class)

package com.xyzterm.theme

import android.content.Context
import androidx.compose.material3.Typography
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.Font
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontStyle
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.sp
import com.xyzterm.R
import com.xyzterm.settings.Settings
import com.xyzterm.utils.DEFAULT_APP_FONT_PATH
import com.xyzterm.utils.FontCache

/*
 * Fallback font family if dynamic loading fails
 */
val LegacyOutfitFontFamily = FontFamily(Font(R.font.outfit_regular, FontWeight.Normal, FontStyle.Normal))

private var appFontRefreshKey by mutableIntStateOf(0)

@Composable
fun rememberAppTypography(context: Context): Typography {
    val fontPath = key(appFontRefreshKey) { Settings.app_font_path }
    val font =
        if (fontPath.isNotEmpty()) {
            FontCache.getFont(context, fontPath, Settings.is_app_font_asset)
                ?: FontCache.getFont(context, DEFAULT_APP_FONT_PATH, true)
        } else {
            FontCache.getFont(context, DEFAULT_APP_FONT_PATH, true)
        }
    val family = remember(font) { font?.let { FontFamily(it) } ?: LegacyOutfitFontFamily }
    return remember(family) { generateTypography(family) }
}

/*
 * Overrides the default typography with the app's bold, rounded Material 3 Expressive scale.
 */
val Typography = generateTypography(LegacyOutfitFontFamily)

fun generateTypography(fontFamily: FontFamily): Typography =
    Typography(
            displayLarge =
                TextStyle(
                    fontFamily = fontFamily,
                    fontWeight = FontWeight.ExtraBold,
                    fontSize = 57.sp,
                    lineHeight = 64.sp,
                    letterSpacing = (-0.03).sp,
                ),
            displayMedium =
                TextStyle(
                    fontFamily = fontFamily,
                    fontWeight = FontWeight.ExtraBold,
                    fontSize = 45.sp,
                    lineHeight = 52.sp,
                    letterSpacing = (-0.03).sp,
                ),
            displaySmall =
                TextStyle(
                    fontFamily = fontFamily,
                    fontWeight = FontWeight.ExtraBold,
                    fontSize = 36.sp,
                    lineHeight = 44.sp,
                    letterSpacing = (-0.02).sp,
                ),
            headlineLarge =
                TextStyle(
                    fontFamily = fontFamily,
                    fontWeight = FontWeight.ExtraBold,
                    fontSize = 36.sp,
                    lineHeight = 42.sp,
                    letterSpacing = (-0.02).sp,
                ),
            headlineMedium =
                TextStyle(
                    fontFamily = fontFamily,
                    fontWeight = FontWeight.ExtraBold,
                    fontSize = 32.sp,
                    lineHeight = 38.sp,
                    letterSpacing = (-0.015).sp,
                ),
            headlineSmall =
                TextStyle(
                    fontFamily = fontFamily,
                    fontWeight = FontWeight.ExtraBold,
                    fontSize = 28.sp,
                    lineHeight = 34.sp,
                    letterSpacing = (-0.01).sp,
                ),
            titleLarge =
                TextStyle(
                    fontFamily = fontFamily,
                    fontWeight = FontWeight.ExtraBold,
                    fontSize = 25.sp,
                    lineHeight = 32.sp,
                    letterSpacing = (-0.01).sp,
                ),
            titleMedium =
                TextStyle(
                    fontFamily = fontFamily,
                    fontWeight = FontWeight.Bold,
                    fontSize = 18.sp,
                    lineHeight = 24.sp,
                ),
            titleSmall =
                TextStyle(
                    fontFamily = fontFamily,
                    fontWeight = FontWeight.SemiBold,
                    fontSize = 16.sp,
                    lineHeight = 22.sp,
                ),
            bodyLarge =
                TextStyle(
                    fontFamily = fontFamily,
                    fontWeight = FontWeight.Normal,
                    fontSize = 16.sp,
                    lineHeight = 24.sp,
                ),
            bodyMedium =
                TextStyle(
                    fontFamily = fontFamily,
                    fontWeight = FontWeight.Normal,
                    fontSize = 14.sp,
                    lineHeight = 20.sp,
                ),
            bodySmall =
                TextStyle(
                    fontFamily = fontFamily,
                    fontWeight = FontWeight.Normal,
                    fontSize = 12.sp,
                    lineHeight = 16.sp,
                ),
            labelLarge =
                TextStyle(
                    fontFamily = fontFamily,
                    fontWeight = FontWeight.SemiBold,
                    fontSize = 15.sp,
                    lineHeight = 20.sp,
                    letterSpacing = 0.01.sp,
                ),
            labelMedium =
                TextStyle(
                    fontFamily = fontFamily,
                    fontWeight = FontWeight.Medium,
                    fontSize = 12.sp,
                    lineHeight = 16.sp,
                    letterSpacing = 0.01.sp,
                ),
            labelSmall =
                TextStyle(
                    fontFamily = fontFamily,
                    fontWeight = FontWeight.Medium,
                    fontSize = 11.sp,
                    lineHeight = 16.sp,
                    letterSpacing = 0.01.sp,
                ),
        )
        .expressive()

/**
 * Material 3 Expressive emphasizes the same type scale with heavier, tighter styles. The app already uses heavy
 * weights for its baseline scale; the emphasized variants lean on Black for the largest emphasis.
 */
private fun Typography.expressive(): Typography =
    copy(
        displayLargeEmphasized = displayLarge.copy(fontWeight = FontWeight.Black),
        displayMediumEmphasized = displayMedium.copy(fontWeight = FontWeight.Black),
        displaySmallEmphasized = displaySmall.copy(fontWeight = FontWeight.Black),
        headlineLargeEmphasized = headlineLarge.copy(fontWeight = FontWeight.Black),
        headlineMediumEmphasized = headlineMedium.copy(fontWeight = FontWeight.Black),
        headlineSmallEmphasized = headlineSmall.copy(fontWeight = FontWeight.Black),
        titleLargeEmphasized = titleLarge.copy(fontWeight = FontWeight.Black),
        titleMediumEmphasized = titleMedium.copy(fontWeight = FontWeight.ExtraBold),
        titleSmallEmphasized = titleSmall.copy(fontWeight = FontWeight.Bold),
        bodyLargeEmphasized = bodyLarge.copy(fontWeight = FontWeight.Medium),
        bodyMediumEmphasized = bodyMedium.copy(fontWeight = FontWeight.Medium),
        bodySmallEmphasized = bodySmall.copy(fontWeight = FontWeight.Medium),
        labelLargeEmphasized = labelLarge.copy(fontWeight = FontWeight.Bold),
        labelMediumEmphasized = labelMedium.copy(fontWeight = FontWeight.SemiBold),
        labelSmallEmphasized = labelSmall.copy(fontWeight = FontWeight.SemiBold),
    )
