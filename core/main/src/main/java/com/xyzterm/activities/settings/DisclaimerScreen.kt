package com.xyzterm.activities.settings

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.Icon
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.derivedStateOf
import androidx.compose.runtime.getValue
import androidx.compose.runtime.remember
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Shape
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import com.xyzterm.components.OnboardingColors
import com.xyzterm.components.OnboardingDeclineButton
import com.xyzterm.components.OnboardingPrimaryButton
import com.xyzterm.components.OnboardingProgressDots
import com.xyzterm.components.OnboardingScaffold
import com.xyzterm.components.OnboardingType
import com.xyzterm.components.compose.utils.XyzShapes
import com.xyzterm.icons.XyzIcons
import com.xyzterm.resources.strings
import com.xyzterm.settings.Settings

@Composable
fun DisclaimerScreen(
    onAccept: () -> Unit,
    onDecline: () -> Unit,
) {
    val scrollState = rememberScrollState()
    // Accept becomes available only when the terms are scrolled to the end.
    val atEnd by remember { derivedStateOf { !scrollState.canScrollForward } }
    val canAccept = atEnd

    val firstRiskShape = RoundedCornerShape(topStart = 24.dp, topEnd = 24.dp, bottomEnd = 6.dp, bottomStart = 6.dp)
    val middleShape = RoundedCornerShape(6.dp)
    val lastRiskShape = RoundedCornerShape(topStart = 6.dp, topEnd = 6.dp, bottomEnd = 24.dp, bottomStart = 24.dp)

    OnboardingScaffold {
        OnboardingProgressDots(step = 1)

        Column(modifier = Modifier.padding(horizontal = 24.dp)) {
            Text(
                text = stringResource(strings.terms_title),
                style = OnboardingType.pageTitle,
                color = OnboardingColors.Content,
            )
            Spacer(modifier = Modifier.height(10.dp))
            Text(
                text = stringResource(strings.disclaimer_read_carefully),
                style = OnboardingType.intro,
                color = OnboardingColors.Muted,
            )
        }

        Column(
            modifier = Modifier.fillMaxWidth().weight(1f).padding(top = 20.dp).verticalScroll(scrollState),
        ) {
            Column(
                modifier = Modifier.fillMaxWidth().padding(horizontal = 12.dp),
                verticalArrangement = Arrangement.spacedBy(2.dp),
            ) {
                TermsRow(
                    icon = XyzIcons.Storage,
                    title = stringResource(strings.data_loss_risk),
                    body = stringResource(strings.data_loss_risk_content),
                    shape = firstRiskShape,
                )
                TermsRow(
                    icon = XyzIcons.Terminal,
                    title = stringResource(strings.terminal_risks),
                    body = stringResource(strings.terminal_risks_content),
                    shape = middleShape,
                )
                TermsRow(
                    icon = XyzIcons.Shield,
                    title = stringResource(strings.no_warranty),
                    body = stringResource(strings.no_warranty_content),
                    shape = middleShape,
                )
                TermsRow(
                    icon = XyzIcons.Warning,
                    title = stringResource(strings.not_liable),
                    body = stringResource(strings.not_liable_content),
                    shape = lastRiskShape,
                )
            }

            // Your consent: the one teal highlight on the page.
            Row(
                modifier =
                    Modifier.fillMaxWidth()
                        .padding(start = 12.dp, end = 12.dp, top = 12.dp)
                        .clip(RoundedCornerShape(40.dp))
                        .background(OnboardingColors.Teal)
                        .padding(horizontal = 20.dp, vertical = 18.dp),
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(16.dp),
            ) {
                androidx.compose.material3.Surface(
                    modifier = Modifier.size(44.dp),
                    shape = XyzShapes.cookieShape(),
                    color = OnboardingColors.LightBlue,
                    contentColor = OnboardingColors.CheckStroke,
                ) {
                    Box(contentAlignment = Alignment.Center) {
                        Icon(
                            imageVector = XyzIcons.Check,
                            contentDescription = null,
                            modifier = Modifier.size(20.dp),
                        )
                    }
                }
                Column(modifier = Modifier.weight(1f)) {
                    Text(
                        text = stringResource(strings.consent_title),
                        fontSize = 18.sp,
                        lineHeight = 22.sp,
                        fontWeight = FontWeight.ExtraBold,
                        color = OnboardingColors.LightBlue,
                    )
                    Text(
                        text = stringResource(strings.consent_statement),
                        fontSize = 14.sp,
                        lineHeight = 20.sp,
                        color = OnboardingColors.LightBlue,
                    )
                }
            }
            Spacer(modifier = Modifier.height(16.dp))
        }

        Column(
            modifier = Modifier.fillMaxWidth().padding(start = 16.dp, end = 16.dp, top = 10.dp, bottom = 22.dp),
            verticalArrangement = Arrangement.spacedBy(10.dp),
        ) {
            Row(
                modifier = Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.Center,
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Icon(
                    imageVector = if (canAccept) XyzIcons.Check else XyzIcons.ChevronDown,
                    contentDescription = null,
                    tint = if (canAccept) OnboardingColors.Accent else OnboardingColors.Muted,
                    modifier = Modifier.size(if (canAccept) 16.dp else 14.dp),
                )
                Spacer(modifier = Modifier.width(6.dp))
                Text(
                    text = stringResource(if (canAccept) strings.terms_ready else strings.terms_scroll_hint),
                    style = OnboardingType.hint,
                    color = OnboardingColors.Muted,
                    textAlign = TextAlign.Center,
                )
            }

            Row(
                modifier = Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.spacedBy(6.dp),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                OnboardingDeclineButton(
                    text = stringResource(strings.decline),
                    onClick = onDecline,
                )
                OnboardingPrimaryButton(
                    text = stringResource(strings.i_accept),
                    enabled = canAccept,
                    height = 56.dp,
                    shape = RoundedCornerShape(if (canAccept) 28.dp else 16.dp),
                    modifier = Modifier.weight(1f),
                    onClick = {
                        Settings.shown_disclaimer = true
                        onAccept()
                    },
                )
            }
        }
    }
}

@Composable
private fun TermsRow(
    icon: androidx.compose.ui.graphics.vector.ImageVector,
    title: String,
    body: String,
    shape: Shape,
) {
    Row(
        modifier =
            Modifier.fillMaxWidth()
                .clip(shape)
                .background(OnboardingColors.Card)
                .padding(horizontal = 16.dp, vertical = 14.dp),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(16.dp),
    ) {
        androidx.compose.material3.Surface(
            modifier = Modifier.size(40.dp),
            shape = XyzShapes.cookieShape(),
            color = OnboardingColors.Decline,
            contentColor = OnboardingColors.OnDecline,
        ) {
            Box(contentAlignment = Alignment.Center) {
                Icon(
                    imageVector = icon,
                    contentDescription = null,
                    modifier = Modifier.size(20.dp),
                )
            }
        }
        Column(modifier = Modifier.weight(1f)) {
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
}
