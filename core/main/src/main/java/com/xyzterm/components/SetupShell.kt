package com.xyzterm.components

import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.ScrollState
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.safeContentPadding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.Button
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.Shape
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import com.xyzterm.resources.drawables
import com.xyzterm.resources.strings

/** Compact brand row used by the setup flow. */
@Composable
fun SetupBrand(
    modifier: Modifier = Modifier,
    compact: Boolean = false,
    trailing: @Composable () -> Unit = {},
) {
    Row(modifier = modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically) {
        Surface(
            modifier = Modifier.size(if (compact) 34.dp else 42.dp),
            shape = MaterialTheme.shapes.extraLarge,
            color = MaterialTheme.colorScheme.primaryContainer,
        ) {
            Icon(
                painter = painterResource(drawables.terminal),
                contentDescription = null,
                modifier = Modifier.padding(if (compact) 8.dp else 10.dp),
                tint = MaterialTheme.colorScheme.onPrimaryContainer,
            )
        }
        Column(modifier = Modifier.padding(start = 12.dp)) {
            Text(
                text = stringResource(strings.app_name),
                style = if (compact) MaterialTheme.typography.titleMedium else MaterialTheme.typography.titleLarge,
                fontWeight = FontWeight.ExtraBold,
            )
            if (!compact) {
                Text(
                    text = stringResource(strings.setup_tagline),
                    style = MaterialTheme.typography.labelMedium,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                )
            }
        }
        Spacer(modifier = Modifier.weight(1f))
        trailing()
    }
}

/** Page title and one-line explanation shared by the setup steps. */
@Composable
fun SetupHeading(
    title: String,
    description: String,
    modifier: Modifier = Modifier,
) {
    Column(modifier = modifier.fillMaxWidth(), verticalArrangement = Arrangement.spacedBy(6.dp)) {
        Text(
            text = title,
            style = MaterialTheme.typography.headlineLarge,
            fontWeight = FontWeight.ExtraBold,
        )
        Text(
            text = description,
            style = MaterialTheme.typography.bodyLarge,
            color = MaterialTheme.colorScheme.onSurfaceVariant,
        )
    }
}

/** Flat tonal card shared by every setup step; the outline keeps it legible on AMOLED and light themes. */
@Composable
fun SetupCard(
    modifier: Modifier = Modifier,
    color: Color = MaterialTheme.colorScheme.surfaceContainerLow,
    shape: Shape = MaterialTheme.shapes.extraLarge,
    content: @Composable ColumnScope.() -> Unit,
) {
    Surface(
        modifier = modifier.fillMaxWidth(),
        shape = shape,
        color = color,
        border = BorderStroke(1.dp, MaterialTheme.colorScheme.outlineVariant.copy(alpha = 0.4f)),
    ) {
        Column(content = content)
    }
}

/** The one primary action per setup screen, anchored at the bottom of the content column. */
@Composable
fun SetupPrimaryAction(
    text: String,
    modifier: Modifier = Modifier,
    enabled: Boolean = true,
    onClick: () -> Unit,
) {
    Button(
        onClick = onClick,
        enabled = enabled,
        modifier = modifier.fillMaxWidth().heightIn(min = 60.dp),
        shape = CircleShape,
    ) {
        Text(
            text = text,
            maxLines = 1,
            style = MaterialTheme.typography.labelLarge,
            fontWeight = FontWeight.Bold,
        )
    }
}

/** Quiet secondary action: never competes with [SetupPrimaryAction]. */
@Composable
fun SetupSecondaryAction(
    text: String,
    modifier: Modifier = Modifier,
    onClick: () -> Unit,
) {
    TextButton(
        onClick = onClick,
        modifier = modifier.fillMaxWidth().heightIn(min = 48.dp),
    ) {
        Text(text = text, maxLines = 1)
    }
}

/**
 * One shared layout for every non-step state: loading, unsupported CPU, install failure, service error and success.
 * Icon in a tonal squircle, a short title and message, then the caller's actions.
 */
@Composable
fun SetupStateHero(
    icon: ImageVector,
    title: String,
    message: String,
    modifier: Modifier = Modifier,
    tone: Color = MaterialTheme.colorScheme.primaryContainer,
    onTone: Color = MaterialTheme.colorScheme.onPrimaryContainer,
    actions: @Composable ColumnScope.() -> Unit = {},
) {
    Column(
        modifier = modifier.fillMaxWidth(),
        horizontalAlignment = Alignment.CenterHorizontally,
        verticalArrangement = Arrangement.spacedBy(20.dp),
    ) {
        Surface(
            modifier = Modifier.size(96.dp),
            shape = MaterialTheme.shapes.extraLarge,
            color = tone,
        ) {
            Box(contentAlignment = Alignment.Center) {
                Icon(
                    imageVector = icon,
                    contentDescription = null,
                    modifier = Modifier.size(44.dp),
                    tint = onTone,
                )
            }
        }
        Column(
            horizontalAlignment = Alignment.CenterHorizontally,
            verticalArrangement = Arrangement.spacedBy(8.dp),
        ) {
            Text(
                text = title,
                style = MaterialTheme.typography.headlineSmall,
                fontWeight = FontWeight.ExtraBold,
                textAlign = TextAlign.Center,
            )
            Text(
                text = message,
                style = MaterialTheme.typography.bodyLarge,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
                textAlign = TextAlign.Center,
            )
        }
        Column(
            modifier = Modifier.fillMaxWidth(),
            verticalArrangement = Arrangement.spacedBy(8.dp),
        ) {
            actions()
        }
    }
}

/**
 * Ambient backdrop: soft layered tonal blobs plus a faint terminal dot grid, clipped by the window. Static (no
 * animation) so it costs one draw per frame at most.
 */
@Composable
private fun SetupAmbientBackdrop() {
    val scheme = MaterialTheme.colorScheme
    val dotColor = scheme.onSurface.copy(alpha = 0.05f)
    Canvas(modifier = Modifier.fillMaxSize()) {
        val min = size.minDimension
        drawCircle(
            color = scheme.primaryContainer.copy(alpha = 0.55f),
            radius = min * 0.7f,
            center = Offset(size.width * 1.12f, -size.height * 0.08f),
        )
        drawCircle(
            color = scheme.tertiaryContainer.copy(alpha = 0.4f),
            radius = min * 0.55f,
            center = Offset(-size.width * 0.18f, size.height * 1.02f),
        )
        drawCircle(
            color = scheme.secondaryContainer.copy(alpha = 0.35f),
            radius = min * 0.32f,
            center = Offset(size.width * 0.92f, size.height * 0.82f),
        )
        val spacing = 28.dp.toPx()
        val dotRadius = 1.6.dp.toPx()
        var x = spacing / 2
        while (x < size.width) {
            var y = spacing / 2
            while (y < size.height) {
                drawCircle(color = dotColor, radius = dotRadius, center = Offset(x, y))
                y += spacing
            }
            x += spacing
        }
    }
}

/**
 * Frame shared by setup steps. Phone: the brand and progress stay fixed while the step content scrolls. Wide window: a
 * progress sidebar beside the step content, so a tablet shows structure instead of a stretched phone layout.
 */
@Composable
fun SetupShell(
    step: Int,
    scrollState: ScrollState = rememberScrollState(),
    brandTrailing: @Composable () -> Unit = {},
    content: @Composable ColumnScope.() -> Unit,
) {
    BoxWithConstraints(modifier = Modifier.fillMaxSize().background(MaterialTheme.colorScheme.background)) {
        SetupAmbientBackdrop()
        val expanded = maxWidth >= Breakpoints.ExpandedWidth
        val compactHeight = maxHeight < 480.dp
        if (expanded) {
            Box(modifier = Modifier.fillMaxSize(), contentAlignment = Alignment.TopCenter) {
                Row(
                    modifier =
                        Modifier.fillMaxSize()
                            .safeContentPadding()
                            .widthIn(max = 1100.dp)
                            .padding(horizontal = 32.dp, vertical = if (compactHeight) 12.dp else 32.dp),
                    horizontalArrangement = Arrangement.spacedBy(40.dp),
                ) {
                    Column(
                        modifier = Modifier.width(260.dp).fillMaxHeight(),
                        verticalArrangement = Arrangement.spacedBy(24.dp),
                    ) {
                        SetupBrand(trailing = brandTrailing)
                        SetupProgressLine(step = step)
                        Spacer(modifier = Modifier.weight(1f))
                        Text(
                            text = stringResource(strings.permission_later),
                            style = MaterialTheme.typography.bodySmall,
                            color = MaterialTheme.colorScheme.onSurfaceVariant,
                        )
                    }
                    Column(
                        modifier =
                            Modifier.widthIn(max = 560.dp).fillMaxWidth().fillMaxHeight().verticalScroll(scrollState),
                        verticalArrangement = Arrangement.spacedBy(20.dp),
                    ) {
                        content()
                    }
                }
            }
        } else {
            Column(
                modifier =
                    Modifier.fillMaxSize()
                        .safeContentPadding()
                        .padding(horizontal = 20.dp, vertical = if (compactHeight) 8.dp else 16.dp),
                horizontalAlignment = Alignment.CenterHorizontally,
            ) {
                SetupBrand(compact = compactHeight, trailing = brandTrailing)
                Spacer(modifier = Modifier.height(if (compactHeight) 10.dp else 16.dp))
                SetupProgressLine(step = step)
                Spacer(modifier = Modifier.height(if (compactHeight) 12.dp else 24.dp))
                Column(
                    modifier = Modifier.widthIn(max = 560.dp).fillMaxWidth().weight(1f).verticalScroll(scrollState),
                    verticalArrangement = Arrangement.spacedBy(20.dp),
                ) {
                    content()
                }
            }
        }
    }
}
