package com.xyzterm.components.compose.m3

import androidx.compose.material3.Typography
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.sp

/**
 * Semantic text styles from the redesign's type board. They reuse the app font family carried by [Typography] and only
 * adjust size/weight/line-height to the values used across the boards.
 */
val Typography.pageTitle: TextStyle
    get() =
        headlineLarge.copy(
            fontSize = 34.sp,
            lineHeight = 40.sp,
            fontWeight = FontWeight.ExtraBold,
            letterSpacing = (-0.4).sp,
        )

val Typography.pageSubtitle: TextStyle
    get() = bodyLarge.copy(fontSize = 15.sp, lineHeight = 21.sp)

val Typography.sectionHeading: TextStyle
    get() =
        labelLarge.copy(fontSize = 14.sp, lineHeight = 18.sp, fontWeight = FontWeight.ExtraBold, letterSpacing = 0.sp)

val Typography.rowTitle: TextStyle
    get() =
        titleSmall.copy(fontSize = 17.sp, lineHeight = 22.sp, fontWeight = FontWeight.SemiBold, letterSpacing = 0.sp)

val Typography.rowDescription: TextStyle
    get() = bodyMedium.copy(fontSize = 13.5.sp, lineHeight = 18.sp)

val Typography.dialogTitle: TextStyle
    get() = headlineSmall.copy(fontSize = 24.sp, lineHeight = 30.sp, fontWeight = FontWeight.ExtraBold)

val Typography.buttonLabel: TextStyle
    get() = labelLarge.copy(fontSize = 14.sp, lineHeight = 20.sp, fontWeight = FontWeight.Bold, letterSpacing = 0.sp)
