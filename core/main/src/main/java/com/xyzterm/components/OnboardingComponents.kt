@file:OptIn(androidx.compose.material3.ExperimentalMaterial3ExpressiveApi::class)

package com.xyzterm.components

import android.app.Activity
import androidx.compose.animation.core.Spring
import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.animation.core.spring
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxScope
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.safeContentPadding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Button
import androidx.compose.material3.ButtonDefaults
import androidx.compose.material3.ButtonShapes
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.getValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.Path
import androidx.compose.ui.graphics.Shape
import androidx.compose.ui.graphics.StrokeCap
import androidx.compose.ui.graphics.StrokeJoin
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.platform.LocalView
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.core.view.WindowCompat
import com.xyzterm.components.compose.utils.XyzShapes
import com.xyzterm.icons.XyzIcons
import com.xyzterm.resources.strings
import com.xyzterm.theme.LegacyOutfitFontFamily
import kotlin.math.PI
import kotlin.math.cos
import kotlin.math.sin

/** Fixed dark palette for the onboarding flow, matching the showcase design. */
object OnboardingColors {
    val Background = Color(0xFF121110)
    val Content = Color(0xFFE6E1DA)
    val Muted = Color(0xFFD3C4B4)
    val Card = Color(0xFF23201D)
    val Inactive = Color(0xFF4E463A)
    val Accent = Color(0xFFD4AB88)
    val OnAccent = Color(0xFF362F25)
    val Decline = Color(0xFF42372B)
    val OnDecline = Color(0xFFEFE0D0)
    val Disabled = Color(0xFF2C2824)
    val OnDisabled = Color(0xFF8F877E)
    val Teal = Color(0xFF1E4D52)
    val LightBlue = Color(0xFF9CCFD8)
    val GrantedLabel = Color(0xFFBCEBF0)
    val CheckStroke = Color(0xFF00363B)
    val PlusStroke = Color(0xFFF5EBE0)
    val WarningBackground = Color(0xFF633F00)
    val OnWarning = Color(0xFFFFDDB4)
    val ErrorContainer = Color(0xFF93000A)
    val OnErrorContainer = Color(0xFFFFDAD6)
}

/** Type scale used by the onboarding screens. */
object OnboardingType {
    private val family = LegacyOutfitFontFamily

    val pageTitle =
        TextStyle(
            fontFamily = family,
            fontWeight = FontWeight.ExtraBold,
            fontSize = 38.sp,
            lineHeight = 43.sp,
            letterSpacing = (-0.6).sp,
        )
    val installTitle =
        TextStyle(
            fontFamily = family,
            fontWeight = FontWeight.ExtraBold,
            fontSize = 30.sp,
            lineHeight = 34.sp,
            letterSpacing = (-0.6).sp,
        )
    val successTitle =
        TextStyle(
            fontFamily = family,
            fontWeight = FontWeight.ExtraBold,
            fontSize = 34.sp,
            lineHeight = 39.sp,
            letterSpacing = (-0.6).sp,
        )
    val intro =
        TextStyle(
            fontFamily = family,
            fontWeight = FontWeight.Normal,
            fontSize = 16.sp,
            lineHeight = 23.sp,
        )
    val cardTitle =
        TextStyle(
            fontFamily = family,
            fontWeight = FontWeight.SemiBold,
            fontSize = 17.sp,
            lineHeight = 22.sp,
        )
    val cardBody =
        TextStyle(
            fontFamily = family,
            fontWeight = FontWeight.Normal,
            fontSize = 13.5.sp,
            lineHeight = 18.sp,
        )
    val button =
        TextStyle(
            fontFamily = family,
            fontWeight = FontWeight.Bold,
            fontSize = 17.sp,
            lineHeight = 22.sp,
        )
    val hint =
        TextStyle(
            fontFamily = family,
            fontWeight = FontWeight.SemiBold,
            fontSize = 13.sp,
            lineHeight = 18.sp,
        )
    val status =
        TextStyle(
            fontFamily = family,
            fontWeight = FontWeight.ExtraBold,
            fontSize = 13.sp,
            lineHeight = 18.sp,
        )
    val progressLabel =
        TextStyle(
            fontFamily = family,
            fontWeight = FontWeight.Normal,
            fontSize = 14.sp,
            lineHeight = 20.sp,
        )
    val chip =
        TextStyle(
            fontFamily = family,
            fontWeight = FontWeight.SemiBold,
            fontSize = 13.sp,
            lineHeight = 18.sp,
        )
}

/**
 * Full-screen onboarding frame: fixed dark background and system insets. Each step applies its own 24 dp title padding
 * and 12 dp segmented-list margins.
 */
@Composable
fun OnboardingScaffold(
    modifier: Modifier = Modifier,
    content: @Composable ColumnScope.() -> Unit,
) {
    val view = LocalView.current
    DisposableEffect(view) {
        val window = (view.context as? Activity)?.window
        val controller = window?.let { WindowCompat.getInsetsController(it, view) }
        val previousStatus = controller?.isAppearanceLightStatusBars
        val previousNavigation = controller?.isAppearanceLightNavigationBars
        controller?.isAppearanceLightStatusBars = false
        controller?.isAppearanceLightNavigationBars = false
        onDispose {
            if (controller != null) {
                if (previousStatus != null) controller.isAppearanceLightStatusBars = previousStatus
                if (previousNavigation != null) controller.isAppearanceLightNavigationBars = previousNavigation
            }
        }
    }

    Surface(
        modifier = modifier.fillMaxSize(),
        color = OnboardingColors.Background,
        contentColor = OnboardingColors.Content,
    ) {
        Column(
            modifier = Modifier.fillMaxSize().safeContentPadding(),
            content = content,
        )
    }
}

/** Three-step pill progress indicator: only the current step is the wide pill. */
@Composable
fun OnboardingProgressDots(
    step: Int,
    modifier: Modifier = Modifier,
    steps: Int = 3,
) {
    val label = stringResource(strings.setup_step, step)
    Row(
        modifier =
            modifier.fillMaxWidth().padding(top = 24.dp, bottom = 20.dp).semantics(mergeDescendants = true) {
                contentDescription = label
            },
        horizontalArrangement = Arrangement.spacedBy(6.dp, Alignment.CenterHorizontally),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        repeat(steps) { index ->
            Box(
                modifier =
                    Modifier.height(8.dp)
                        .size(width = if (index == step - 1) 40.dp else 8.dp, height = 8.dp)
                        .clip(RoundedCornerShape(4.dp))
                        .background(
                            if (index <= step - 1) {
                                OnboardingColors.Accent
                            } else {
                                OnboardingColors.Inactive
                            },
                        ),
            )
        }
    }
}

@Composable
fun OnboardingWavyBlob(
    modifier: Modifier = Modifier,
    color: Color,
    lobes: Int = 9,
    phase: Float = 0f,
    content: @Composable BoxScope.() -> Unit = {},
) {
    Box(modifier = modifier, contentAlignment = Alignment.Center) {
        Canvas(modifier = Modifier.matchParentSize()) {
            val cx = size.width / 2f
            val cy = size.height / 2f
            val base = minOf(size.width, size.height) / 2f * 0.92f
            val amplitude = 0.07f
            val path = Path()
            val steps = 240
            for (index in 0..steps) {
                val angle = (index.toFloat() / steps) * (2f * PI.toFloat())
                val radius =
                    base *
                        (1f +
                            amplitude * sin(lobes * angle + phase) +
                            amplitude * 0.3f * sin((lobes * 2 - 1) * angle + 0.7f))
                val x = cx + cos(angle) * radius
                val y = cy + sin(angle) * radius
                if (index == 0) path.moveTo(x, y) else path.lineTo(x, y)
            }
            path.close()
            drawPath(path, color)
        }
        content()
    }
}

/** The `>_` terminal prompt glyph inside the installing blob. */
@Composable
fun OnboardingPromptGlyph(modifier: Modifier = Modifier, color: Color = OnboardingColors.Accent) {
    Canvas(modifier = modifier) {
        val scale = size.minDimension / 208f
        val path =
            Path().apply {
                moveTo(70f * scale, 78f * scale)
                lineTo(98f * scale, 104f * scale)
                lineTo(70f * scale, 130f * scale)
                moveTo(108f * scale, 134f * scale)
                lineTo(142f * scale, 134f * scale)
            }
        drawPath(
            path = path,
            color = color,
            style =
                Stroke(
                    width = 12f * scale,
                    cap = StrokeCap.Round,
                    join = StrokeJoin.Round,
                ),
        )
    }
}

/** The check mark used by the permissions and success blobs. */
@Composable
fun OnboardingCheckGlyph(
    modifier: Modifier = Modifier,
    color: Color = OnboardingColors.CheckStroke,
) {
    Canvas(modifier = modifier) {
        val s = size.minDimension
        val path =
            Path().apply {
                moveTo(0.32f * s, 0.51f * s)
                lineTo(0.45f * s, 0.64f * s)
                lineTo(0.69f * s, 0.38f * s)
            }
        drawPath(
            path = path,
            color = color,
            style =
                Stroke(
                    width = 0.078f * s,
                    cap = StrokeCap.Round,
                    join = StrokeJoin.Round,
                ),
        )
    }
}

/** The plus glyph used by ungranted permission blobs. */
@Composable
fun OnboardingPlusGlyph(
    modifier: Modifier = Modifier,
    color: Color = OnboardingColors.PlusStroke,
) {
    Canvas(modifier = modifier) {
        val s = size.minDimension
        drawLine(
            color = color,
            start = Offset(0.5f * s, 0.333f * s),
            end = Offset(0.5f * s, 0.667f * s),
            strokeWidth = 0.0625f * s,
            cap = StrokeCap.Round,
        )
        drawLine(
            color = color,
            start = Offset(0.333f * s, 0.5f * s),
            end = Offset(0.667f * s, 0.5f * s),
            strokeWidth = 0.0625f * s,
            cap = StrokeCap.Round,
        )
    }
}

/** Full-width primary action, 56 dp pill by default (72 dp on permissions / success). */
@Composable
fun OnboardingPrimaryButton(
    text: String,
    modifier: Modifier = Modifier,
    enabled: Boolean = true,
    height: Dp = 56.dp,
    shape: Shape = RoundedCornerShape(28.dp),
    icon: androidx.compose.ui.graphics.vector.ImageVector? = null,
    onClick: () -> Unit,
) {
    Button(
        onClick = onClick,
        enabled = enabled,
        modifier = modifier.fillMaxWidth().height(height),
        shapes = ButtonShapes(shape, XyzShapes.Pressed),
        colors =
            ButtonDefaults.buttonColors(
                containerColor = OnboardingColors.Accent,
                contentColor = OnboardingColors.OnAccent,
                disabledContainerColor = OnboardingColors.Disabled,
                disabledContentColor = OnboardingColors.OnDisabled,
            ),
        contentPadding = PaddingValues(horizontal = 24.dp),
    ) {
        if (icon != null) {
            Icon(
                imageVector = icon,
                contentDescription = null,
                modifier = Modifier.size(21.dp),
            )
            androidx.compose.foundation.layout.Spacer(modifier = Modifier.size(8.dp))
        }
        Text(
            text = text,
            style = OnboardingType.button,
            maxLines = 1,
        )
    }
}

/** The quieter Decline action: pill, 56 dp tall. */
@Composable
fun OnboardingDeclineButton(
    text: String,
    modifier: Modifier = Modifier,
    onClick: () -> Unit,
) {
    Button(
        onClick = onClick,
        modifier = modifier.height(56.dp),
        shapes = ButtonShapes(RoundedCornerShape(28.dp), XyzShapes.Pressed),
        colors =
            ButtonDefaults.buttonColors(
                containerColor = OnboardingColors.Decline,
                contentColor = OnboardingColors.OnDecline,
            ),
        contentPadding = PaddingValues(horizontal = 24.dp),
    ) {
        Text(
            text = text,
            style = OnboardingType.button,
            maxLines = 1,
        )
    }
}

/** 36 dp chip with a leading glyph, used on the ready screen. */
@Composable
fun OnboardingChip(
    text: String,
    modifier: Modifier = Modifier,
    icon: androidx.compose.ui.graphics.vector.ImageVector = XyzIcons.Check,
) {
    Row(
        modifier =
            modifier
                .height(36.dp)
                .clip(RoundedCornerShape(18.dp))
                .background(OnboardingColors.Card)
                .padding(horizontal = 14.dp),
        horizontalArrangement = Arrangement.spacedBy(6.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Icon(
            imageVector = icon,
            contentDescription = null,
            tint = OnboardingColors.LightBlue,
            modifier = Modifier.size(14.dp),
        )
        Text(text = text, style = OnboardingType.chip, color = OnboardingColors.Content)
    }
}

/** One optional permission card: wavy check/plus blob, title, description and tap/granted status. */
@Composable
fun OnboardingPermissionCard(
    title: String,
    description: String,
    granted: Boolean,
    shape: Shape,
    onClick: () -> Unit,
    modifier: Modifier = Modifier,
    icon: androidx.compose.ui.graphics.vector.ImageVector = XyzIcons.Folder,
) {
    Surface(
        onClick = onClick,
        enabled = !granted,
        shape = shape,
        color = if (granted) OnboardingColors.Teal else OnboardingColors.Card,
        contentColor = OnboardingColors.Content,
        modifier = modifier.fillMaxWidth(),
    ) {
        Row(
            modifier = Modifier.fillMaxWidth().padding(horizontal = 20.dp, vertical = 22.dp),
            verticalAlignment = Alignment.Top,
            horizontalArrangement = Arrangement.spacedBy(16.dp),
        ) {
            OnboardingWavyBlob(
                modifier = Modifier.size(56.dp),
                color = if (granted) OnboardingColors.LightBlue else OnboardingColors.Decline,
                lobes = 10,
            ) {
                Box(modifier = Modifier.matchParentSize(), contentAlignment = Alignment.Center) {
                    Icon(
                        imageVector = icon,
                        contentDescription = null,
                        tint = if (granted) OnboardingColors.CheckStroke else OnboardingColors.OnDecline,
                        modifier = Modifier.size(26.dp),
                    )
                }
            }
            Column(
                modifier = Modifier.weight(1f),
                verticalArrangement = Arrangement.spacedBy(6.dp),
            ) {
                Text(
                    text = title,
                    style = MaterialTheme.typography.titleMedium.copy(fontSize = 19.sp, lineHeight = 24.sp),
                    fontWeight = FontWeight.ExtraBold,
                    color = OnboardingColors.Content,
                )
                Text(
                    text = description,
                    style = MaterialTheme.typography.bodyMedium.copy(fontSize = 14.sp, lineHeight = 20.sp),
                    color = OnboardingColors.Content,
                )
                Row(
                    modifier =
                        Modifier.padding(top = 4.dp)
                            .height(32.dp)
                            .clip(RoundedCornerShape(16.dp))
                            .background(
                                if (granted) {
                                    OnboardingColors.LightBlue
                                } else {
                                    OnboardingColors.Inactive
                                },
                            )
                            .padding(horizontal = 14.dp),
                    horizontalArrangement = Arrangement.spacedBy(6.dp),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    Icon(
                        imageVector = if (granted) XyzIcons.Check else XyzIcons.Add,
                        contentDescription = null,
                        tint = if (granted) OnboardingColors.CheckStroke else OnboardingColors.Content,
                        modifier = Modifier.size(14.dp),
                    )
                    Text(
                        text =
                            stringResource(if (granted) strings.permission_granted else strings.permission_not_granted),
                        style = OnboardingType.status,
                        color = if (granted) OnboardingColors.CheckStroke else OnboardingColors.Content,
                    )
                }
            }
        }
    }
}

/** Wavy progress line with the straight remaining track and the small end dot from the showcase. */
@Composable
fun OnboardingProgressBar(progress: Float?, modifier: Modifier = Modifier) {
    val animated by
        animateFloatAsState(
            targetValue = (progress ?: 0.35f).coerceIn(0f, 1f),
            animationSpec = spring(dampingRatio = 0.8f, stiffness = Spring.StiffnessMediumLow),
            label = "onboardingProgress",
        )
    val description = stringResource(strings.installing)
    Canvas(
        modifier = modifier.height(24.dp).semantics { contentDescription = description },
    ) {
        val strokeWidth = 7.dp.toPx()
        val y = size.height / 2f
        val start = 4.dp.toPx()
        val end = size.width - 4.dp.toPx()
        drawLine(
            color = OnboardingColors.Inactive,
            start = Offset(start, y),
            end = Offset(end, y),
            strokeWidth = strokeWidth,
            cap = StrokeCap.Round,
        )

        val progressEnd = start + (end - start) * animated
        val wave = Path()
        wave.moveTo(start, y)
        val segment = 20.dp.toPx()
        val controlOffset = 10.dp.toPx()
        var x = start
        var up = true
        while (x < progressEnd) {
            val next = minOf(x + segment, progressEnd)
            val controlX = (x + next) / 2f
            val controlY = y + if (up) -controlOffset else controlOffset
            wave.quadraticTo(controlX, controlY, next, y)
            x = next
            up = !up
        }
        drawPath(
            path = wave,
            color = OnboardingColors.Accent,
            style = Stroke(width = strokeWidth, cap = StrokeCap.Round, join = StrokeJoin.Round),
        )
        drawCircle(
            color = OnboardingColors.Accent,
            radius = 3.dp.toPx(),
            center = Offset(end, y),
        )
    }
}
