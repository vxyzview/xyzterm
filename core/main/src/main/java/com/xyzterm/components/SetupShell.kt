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
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.safeContentPadding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.font.FontWeight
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
            modifier = Modifier.size(if (compact) 38.dp else 48.dp),
            shape = MaterialTheme.shapes.large,
            color = MaterialTheme.colorScheme.primaryContainer,
        ) {
            Icon(
                painter = painterResource(drawables.terminal),
                contentDescription = null,
                modifier = Modifier.padding(if (compact) 9.dp else 12.dp),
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
    Column(modifier = modifier.fillMaxWidth(), verticalArrangement = Arrangement.spacedBy(8.dp)) {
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
    shape: androidx.compose.ui.graphics.Shape = MaterialTheme.shapes.large,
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

/**
 * Ambient expressive backdrop: a few oversized tonal shapes clipped by the window, the Material 3 Expressive
 * "shape at the edge" motif. Static (no animation) so it costs one draw per frame at most.
 */
@Composable
private fun SetupAmbientBackdrop() {
    val scheme = MaterialTheme.colorScheme
    Canvas(modifier = Modifier.fillMaxSize()) {
        val min = size.minDimension
        drawCircle(
            color = scheme.primaryContainer.copy(alpha = 0.55f),
            radius = min * 0.62f,
            center = Offset(size.width * 1.08f, -size.height * 0.06f),
        )
        drawCircle(
            color = scheme.tertiaryContainer.copy(alpha = 0.45f),
            radius = min * 0.42f,
            center = Offset(-size.width * 0.10f, size.height * 1.02f),
        )
        drawCircle(
            color = scheme.secondaryContainer.copy(alpha = 0.35f),
            radius = min * 0.16f,
            center = Offset(size.width * 0.12f, size.height * 0.18f),
        )
    }
}

/**
 * Frame shared by setup steps. Phone: the brand and step rail stay fixed while the step content scrolls. Wide window: a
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
                        verticalArrangement = Arrangement.spacedBy(20.dp),
                    ) {
                        SetupBrand(trailing = brandTrailing)
                        SetupStepRail(step = step, vertical = true)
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
                        .padding(
                            horizontal = 20.dp,
                            vertical = if (compactHeight) 8.dp else 16.dp,
                        ),
                horizontalAlignment = Alignment.CenterHorizontally,
            ) {
                SetupBrand(compact = compactHeight, trailing = brandTrailing)
                Spacer(modifier = Modifier.height(if (compactHeight) 8.dp else 14.dp))
                SetupStepRail(step = step)
                Spacer(modifier = Modifier.height(if (compactHeight) 10.dp else 20.dp))
                Column(
                    modifier =
                        Modifier.widthIn(max = 560.dp)
                            .fillMaxWidth()
                            .weight(1f)
                            .verticalScroll(scrollState),
                    verticalArrangement = Arrangement.spacedBy(20.dp),
                ) {
                    content()
                }
            }
        }
    }
}
