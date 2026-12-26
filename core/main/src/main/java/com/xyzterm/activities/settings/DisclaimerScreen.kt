@file:OptIn(androidx.compose.material3.ExperimentalMaterial3ExpressiveApi::class)

package com.xyzterm.activities.settings

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.derivedStateOf
import androidx.compose.runtime.getValue
import androidx.compose.runtime.remember
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import com.xyzterm.components.OnboardingDeclineButton
import com.xyzterm.components.OnboardingPrimaryButton
import com.xyzterm.components.OnboardingProgressDots
import com.xyzterm.components.OnboardingScaffold
import com.xyzterm.components.compose.utils.XyzShapes
import com.xyzterm.components.compose.utils.cardBorder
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

    OnboardingScaffold {
        OnboardingProgressDots(step = 1)

        Column(
            modifier = Modifier.fillMaxWidth().weight(1f).verticalScroll(scrollState),
            verticalArrangement = Arrangement.spacedBy(12.dp),
        ) {
            Text(
                text = stringResource(strings.terms_title),
                style = MaterialTheme.typography.headlineLargeEmphasized,
                color = MaterialTheme.colorScheme.onBackground,
            )
            Text(
                text = stringResource(strings.disclaimer_read_carefully),
                style = MaterialTheme.typography.bodyLarge,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
            )
            Surface(
                modifier = Modifier.fillMaxWidth().padding(top = 4.dp),
                shape = XyzShapes.Card,
                color = MaterialTheme.colorScheme.surfaceContainer,
                border = cardBorder(),
            ) {
                Column {
                    TermsRow(
                        title = stringResource(strings.data_loss_risk),
                        body = stringResource(strings.data_loss_risk_content),
                    )
                    TermsDivider()
                    TermsRow(
                        title = stringResource(strings.terminal_risks),
                        body = stringResource(strings.terminal_risks_content),
                    )
                    TermsDivider()
                    TermsRow(
                        title = stringResource(strings.no_warranty),
                        body = stringResource(strings.no_warranty_content),
                    )
                    TermsDivider()
                    TermsRow(
                        title = stringResource(strings.not_liable),
                        body = stringResource(strings.not_liable_content),
                    )
                    Surface(
                        color = MaterialTheme.colorScheme.tertiaryContainer,
                        contentColor = MaterialTheme.colorScheme.onTertiaryContainer,
                    ) {
                        Column(
                            modifier = Modifier.fillMaxWidth().padding(horizontal = 20.dp, vertical = 18.dp),
                            verticalArrangement = Arrangement.spacedBy(6.dp),
                        ) {
                            Text(
                                text = stringResource(strings.consent_title),
                                style = MaterialTheme.typography.titleMedium,
                            )
                            Text(
                                text = stringResource(strings.consent_statement),
                                style = MaterialTheme.typography.bodyMedium,
                            )
                        }
                    }
                }
            }
        }

        Text(
            text = stringResource(if (canAccept) strings.terms_ready else strings.terms_scroll_hint),
            style = MaterialTheme.typography.labelLarge,
            color = if (canAccept) MaterialTheme.colorScheme.tertiary else MaterialTheme.colorScheme.onSurfaceVariant,
            textAlign = TextAlign.Center,
            modifier = Modifier.fillMaxWidth(),
        )

        Row(
            modifier = Modifier.fillMaxWidth(),
            horizontalArrangement = Arrangement.spacedBy(10.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            OnboardingDeclineButton(
                text = stringResource(strings.decline),
                onClick = onDecline,
            )
            OnboardingPrimaryButton(
                text = stringResource(strings.i_accept),
                enabled = canAccept,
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
private fun TermsDivider() {
    HorizontalDivider(
        modifier = Modifier.padding(horizontal = 20.dp),
        thickness = 1.dp,
        color = MaterialTheme.colorScheme.outlineVariant.copy(alpha = 0.5f),
    )
}

@Composable
private fun TermsRow(title: String, body: String) {
    Column(
        modifier = Modifier.fillMaxWidth().padding(horizontal = 20.dp, vertical = 16.dp),
        verticalArrangement = Arrangement.spacedBy(4.dp),
    ) {
        Text(
            text = title,
            style = MaterialTheme.typography.titleMedium,
            color = MaterialTheme.colorScheme.onSurface,
        )
        Text(
            text = body,
            style = MaterialTheme.typography.bodyMedium,
            color = MaterialTheme.colorScheme.onSurfaceVariant,
        )
    }
}
