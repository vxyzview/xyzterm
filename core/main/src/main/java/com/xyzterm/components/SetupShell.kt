package com.xyzterm.components

import androidx.compose.foundation.ScrollState
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.Icon
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.Shape
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp

/** Page title and explanation used by the setup previews and screenshot tests. */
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

/** Tonal card used by the setup previews and screenshot tests. */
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

/** One shared layout for non-step states: unsupported CPU, install failure and service errors. */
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
        verticalArrangement = Arrangement.spacedBy(32.dp),
    ) {
        Column(
            modifier = Modifier.fillMaxWidth(),
            horizontalAlignment = Alignment.CenterHorizontally,
            verticalArrangement = Arrangement.spacedBy(32.dp),
        ) {
            OnboardingWavyBlob(modifier = Modifier.size(176.dp), color = tone, lobes = 8) {
                Icon(
                    imageVector = icon,
                    contentDescription = null,
                    modifier = Modifier.size(76.dp),
                    tint = onTone,
                )
            }
            Column(
                modifier = Modifier.fillMaxWidth().padding(horizontal = 24.dp),
                horizontalAlignment = Alignment.CenterHorizontally,
            ) {
                Text(
                    text = title,
                    style = OnboardingType.installTitle,
                    color = OnboardingColors.Content,
                    textAlign = TextAlign.Center,
                )
                androidx.compose.foundation.layout.Spacer(modifier = Modifier.size(10.dp))
                Text(
                    text = message,
                    style = OnboardingType.intro,
                    color = OnboardingColors.Muted,
                    textAlign = TextAlign.Center,
                )
            }
        }
        Column(
            modifier = Modifier.fillMaxWidth().padding(start = 16.dp, end = 16.dp),
            verticalArrangement = Arrangement.spacedBy(8.dp),
        ) {
            actions()
        }
    }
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
            modifier =
                Modifier.fillMaxWidth()
                    .weight(1f)
                    .padding(bottom = 24.dp)
                    .verticalScroll(scrollState)
                    .padding(top = 16.dp),
            verticalArrangement = Arrangement.spacedBy(24.dp, Alignment.CenterVertically),
            horizontalAlignment = Alignment.CenterHorizontally,
            content = content,
        )
    }
}
