package com.xyzterm.components

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.ScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.Icon
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.Shape
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.padding
import androidx.compose.ui.draw.clip

/** Page title and explanation shared by the setup steps. */
@Composable
fun SetupHeading(
    title: String,
    description: String,
    modifier: Modifier = Modifier,
) {
    Column(modifier = modifier.fillMaxWidth(), verticalArrangement = Arrangement.spacedBy(16.dp)) {
        Text(
            text = title,
            style = OnboardingType.pageTitle,
            color = OnboardingColors.Content,
        )
        Text(
            text = description,
            style = OnboardingType.intro,
            color = OnboardingColors.Muted,
        )
    }
}

/** Tonal card shared by every setup step; the hairline keeps it legible on AMOLED. */
@Composable
fun SetupCard(
    modifier: Modifier = Modifier,
    color: Color = OnboardingColors.Card,
    shape: Shape = RoundedCornerShape(28.dp),
    content: @Composable ColumnScope.() -> Unit,
) {
    Column(
        modifier = modifier.fillMaxWidth().clip(shape).background(color).padding(20.dp),
        content = content,
    )
}

/** The one primary action per setup screen, anchored at the bottom of the content column. */
@Composable
fun SetupPrimaryAction(
    text: String,
    modifier: Modifier = Modifier,
    enabled: Boolean = true,
    onClick: () -> Unit,
) {
    OnboardingPrimaryButton(
        text = text,
        modifier = modifier.fillMaxWidth(),
        enabled = enabled,
        onClick = onClick,
    )
}

/** Quiet secondary action: never competes with [SetupPrimaryAction]. */
@Composable
fun SetupSecondaryAction(
    text: String,
    modifier: Modifier = Modifier,
    onClick: () -> Unit,
) {
    OnboardingDeclineButton(
        text = text,
        modifier = modifier.fillMaxWidth(),
        onClick = onClick,
    )
}

/**
 * One shared layout for non-step states: unsupported CPU, install failure and service errors.
 */
@Composable
fun SetupStateHero(
    icon: ImageVector,
    title: String,
    message: String,
    modifier: Modifier = Modifier,
    tone: Color = OnboardingColors.Inactive,
    onTone: Color = OnboardingColors.Accent,
    actions: @Composable ColumnScope.() -> Unit = {},
) {
    Column(
        modifier = modifier.fillMaxWidth(),
        horizontalAlignment = Alignment.CenterHorizontally,
        verticalArrangement = Arrangement.spacedBy(20.dp),
    ) {
        OnboardingWavyBlob(modifier = Modifier.size(160.dp), color = tone, lobes = 9) {
            Icon(
                imageVector = icon,
                contentDescription = null,
                modifier = Modifier.size(56.dp),
                tint = onTone,
            )
        }
        Column(
            horizontalAlignment = Alignment.CenterHorizontally,
            verticalArrangement = Arrangement.spacedBy(12.dp),
        ) {
            Text(
                text = title,
                style = OnboardingType.installTitle,
                color = OnboardingColors.Content,
                textAlign = TextAlign.Center,
            )
            Text(
                text = message,
                style = OnboardingType.intro,
                color = OnboardingColors.Muted,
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

/** Three-step progress dots used by every setup screen. */
@Composable
fun SetupProgressLine(
    step: Int,
    modifier: Modifier = Modifier,
    steps: Int = 3,
) {
    OnboardingProgressDots(step = step, modifier = modifier, steps = steps)
}

/** Frame shared by the non-onboarding setup states. */
@Composable
fun SetupShell(
    step: Int,
    scrollState: ScrollState = rememberScrollState(),
    content: @Composable ColumnScope.() -> Unit,
) {
    OnboardingScaffold {
        OnboardingProgressDots(step = step)
        Column(
            modifier = Modifier.fillMaxWidth().weight(1f).verticalScroll(scrollState),
            verticalArrangement = Arrangement.spacedBy(20.dp),
            horizontalAlignment = Alignment.CenterHorizontally,
            content = content,
        )
    }
}
