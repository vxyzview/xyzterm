package com.xyzterm.activities.settings

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.derivedStateOf
import androidx.compose.runtime.getValue
import androidx.compose.runtime.remember
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.Shape
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import com.xyzterm.components.OnboardingColors
import com.xyzterm.components.OnboardingDeclineButton
import com.xyzterm.components.OnboardingPrimaryButton
import com.xyzterm.components.OnboardingProgressDots
import com.xyzterm.components.OnboardingScaffold
import com.xyzterm.components.OnboardingType
import com.xyzterm.resources.strings
import com.xyzterm.settings.Settings

@Composable
fun DisclaimerScreen(
    onAccept: () -> Unit,
    onDecline: () -> Unit,
) {
    val scrollState = rememberScrollState()
    // Accept becomes available only when the terms are scrolled to the end.
    val canAccept by remember { derivedStateOf { !scrollState.canScrollForward } }
    val atTop = scrollState.value == 0
    val atEnd = !scrollState.canScrollForward

    val firstRiskShape =
        RoundedCornerShape(
            topStart = if (atTop) 28.dp else 6.dp,
            topEnd = if (atTop) 28.dp else 6.dp,
            bottomEnd = 6.dp,
            bottomStart = 6.dp,
        )
    val middleShape = RoundedCornerShape(6.dp)
    val lastRiskShape =
        RoundedCornerShape(
            topStart = 6.dp,
            topEnd = 6.dp,
            bottomEnd = if (atEnd) 28.dp else 6.dp,
            bottomStart = if (atEnd) 28.dp else 6.dp,
        )

    OnboardingScaffold {
        OnboardingProgressDots(step = 1)

        Column(
            modifier = Modifier.fillMaxWidth().weight(1f).verticalScroll(scrollState),
            verticalArrangement = Arrangement.spacedBy(16.dp),
        ) {
            Text(
                text = stringResource(strings.terms_title),
                style = OnboardingType.pageTitle,
                color = OnboardingColors.Content,
            )
            Text(
                text = stringResource(strings.disclaimer_read_carefully),
                style = OnboardingType.intro,
                color = OnboardingColors.Muted,
            )
            Column(
                modifier = Modifier.fillMaxWidth(),
                verticalArrangement = Arrangement.spacedBy(4.dp),
            ) {
                TermsCard(
                    title = stringResource(strings.data_loss_risk),
                    body = stringResource(strings.data_loss_risk_content),
                    shape = firstRiskShape,
                )
                TermsCard(
                    title = stringResource(strings.terminal_risks),
                    body = stringResource(strings.terminal_risks_content),
                    shape = middleShape,
                )
                TermsCard(
                    title = stringResource(strings.no_warranty),
                    body = stringResource(strings.no_warranty_content),
                    shape = middleShape,
                )
                TermsCard(
                    title = stringResource(strings.not_liable),
                    body = stringResource(strings.not_liable_content),
                    shape = lastRiskShape,
                )
                TermsCard(
                    title = stringResource(strings.consent_title),
                    body = stringResource(strings.consent_statement),
                    shape = RoundedCornerShape(28.dp),
                    color = OnboardingColors.Teal,
                )
            }
        }

        Text(
            text = stringResource(if (canAccept) strings.terms_ready else strings.terms_scroll_hint),
            style = OnboardingType.hint,
            color = if (canAccept) OnboardingColors.LightBlue else OnboardingColors.Muted,
            textAlign = TextAlign.Center,
            modifier = Modifier.fillMaxWidth(),
        )

        Row(
            modifier = Modifier.fillMaxWidth(),
            horizontalArrangement = Arrangement.spacedBy(8.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            OnboardingDeclineButton(
                text = stringResource(strings.decline),
                onClick = onDecline,
            )
            OnboardingPrimaryButton(
                text = stringResource(strings.i_accept),
                enabled = canAccept,
                shape = RoundedCornerShape(if (canAccept) 32.dp else 18.dp),
                modifier = Modifier.weight(1f),
                onClick = {
                    Settings.shown_disclaimer = true
                    onAccept()
                },
            )
        }
    }
}

@Composable
private fun TermsCard(
    title: String,
    body: String,
    shape: Shape,
    color: Color = OnboardingColors.Card,
) {
    Column(
        modifier =
            Modifier.fillMaxWidth()
                .clip(shape)
                .background(color)
                .padding(horizontal = 20.dp, vertical = 16.dp),
        verticalArrangement = Arrangement.spacedBy(4.dp),
    ) {
        Text(
            text = title,
            style = OnboardingType.cardTitle,
            color = OnboardingColors.Content,
        )
        Text(
            text = body,
            style = OnboardingType.cardBody,
            color = OnboardingColors.Muted,
        )
    }
}
