package com.xyzterm.activities.settings

import androidx.compose.animation.animateColorAsState
import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.selection.toggleable
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.outlined.Info
import androidx.compose.material.icons.outlined.Warning
import androidx.compose.material3.Button
import androidx.compose.material3.Checkbox
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.derivedStateOf
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import com.xyzterm.components.SetupCard
import com.xyzterm.components.SetupHeading
import com.xyzterm.components.SetupShell
import com.xyzterm.resources.strings
import com.xyzterm.settings.Settings
import com.xyzterm.theme.onWarningSurface
import com.xyzterm.theme.warningSurface
import com.xyzterm.utils.dialogRes

@Composable
fun DisclaimerScreen(
    onAccept: () -> Unit,
    onDecline: () -> Unit,
) {
    val scrollState = rememberScrollState()
    val termsTitle = stringResource(strings.terms_title)
    val termsIntro = stringResource(strings.disclaimer_read_carefully)
    var consentChecked by remember { mutableStateOf(false) }
    // Consent gate: terms read to the end AND the checkbox acknowledged.
    val canAccept by remember { derivedStateOf { !scrollState.canScrollForward && consentChecked } }

    SetupShell(
        step = 1,
        scrollState = scrollState,
        brandTrailing = {
            IconButton(
                onClick = { dialogRes(title = termsTitle, msg = termsIntro) },
            ) {
                Icon(
                    imageVector = Icons.Outlined.Info,
                    contentDescription = termsTitle,
                    tint = MaterialTheme.colorScheme.onSurfaceVariant,
                )
            }
        },
    ) {
        SetupHeading(title = termsTitle, description = termsIntro)

        SetupCard {
            Column {
                TermsSection(
                    title = stringResource(strings.data_loss_risk),
                    body = stringResource(strings.data_loss_risk_content),
                    important = true,
                )
                HorizontalDivider(
                    modifier = Modifier.padding(horizontal = 16.dp),
                    color = MaterialTheme.colorScheme.outlineVariant.copy(alpha = 0.4f),
                )
                TermsSection(
                    title = stringResource(strings.terminal_risks),
                    body = stringResource(strings.terminal_risks_content),
                    important = true,
                )
                HorizontalDivider(
                    modifier = Modifier.padding(horizontal = 16.dp),
                    color = MaterialTheme.colorScheme.outlineVariant.copy(alpha = 0.4f),
                )
                TermsSection(
                    title = stringResource(strings.no_warranty),
                    body = stringResource(strings.no_warranty_content),
                )
                HorizontalDivider(
                    modifier = Modifier.padding(horizontal = 16.dp),
                    color = MaterialTheme.colorScheme.outlineVariant.copy(alpha = 0.4f),
                )
                TermsSection(
                    title = stringResource(strings.not_liable),
                    body = stringResource(strings.not_liable_content),
                )
            }
        }

        // Consent as a tonal card: checking it fills the card, so the state reads at a glance.
        val consentColor by
            animateColorAsState(
                targetValue =
                    if (consentChecked) {
                        MaterialTheme.colorScheme.primaryContainer
                    } else {
                        MaterialTheme.colorScheme.surfaceContainerLow
                    },
                label = "consentCard",
            )
        Surface(
            modifier =
                Modifier.fillMaxWidth().toggleable(value = consentChecked, role = Role.Checkbox) {
                    consentChecked = it
                },
            shape = MaterialTheme.shapes.large,
            color = consentColor,
            border = BorderStroke(1.dp, MaterialTheme.colorScheme.outlineVariant.copy(alpha = 0.4f)),
        ) {
            Row(
                modifier = Modifier.padding(horizontal = 8.dp, vertical = 4.dp),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Checkbox(
                    checked = consentChecked,
                    onCheckedChange = null,
                    modifier = Modifier.clearAndSetSemantics {},
                )
                Text(
                    text = stringResource(strings.consent_statement),
                    style = MaterialTheme.typography.bodyMedium,
                    color =
                        if (consentChecked) {
                            MaterialTheme.colorScheme.onPrimaryContainer
                        } else {
                            MaterialTheme.colorScheme.onSurfaceVariant
                        },
                    modifier = Modifier.weight(1f).padding(vertical = 12.dp),
                )
            }
        }

        val hintColor by
            animateColorAsState(
                targetValue =
                    if (canAccept) {
                        MaterialTheme.colorScheme.primary
                    } else {
                        MaterialTheme.colorScheme.onSurfaceVariant
                    },
                label = "termsHint",
            )
        Text(
            text = stringResource(if (canAccept) strings.terms_ready else strings.terms_scroll_hint),
            style = MaterialTheme.typography.bodyMedium,
            fontWeight = if (canAccept) FontWeight.SemiBold else FontWeight.Normal,
            color = hintColor,
            modifier = Modifier.fillMaxWidth(),
        )

        Button(
            enabled = canAccept,
            modifier = Modifier.fillMaxWidth().heightIn(min = 56.dp),
            shape = CircleShape,
            onClick = {
                Settings.shown_disclaimer = true
                onAccept()
            },
        ) {
            Text(text = stringResource(strings.i_accept), maxLines = 1)
        }
        TextButton(
            modifier = Modifier.fillMaxWidth().heightIn(min = 48.dp),
            onClick = onDecline,
        ) {
            Text(text = stringResource(strings.decline), maxLines = 1)
        }
    }
}

/** One term as a row inside the notice sheet. Warnings stay amber; nothing here is a navigation target. */
@Composable
private fun TermsSection(
    title: String,
    body: String,
    important: Boolean = false,
) {
    Row(
        modifier = Modifier.fillMaxWidth().padding(horizontal = 16.dp, vertical = 14.dp),
        verticalAlignment = Alignment.Top,
    ) {
        Surface(
            modifier = Modifier.size(36.dp),
            shape = MaterialTheme.shapes.large,
            color =
                if (important) {
                    MaterialTheme.colorScheme.warningSurface
                } else {
                    MaterialTheme.colorScheme.secondaryContainer
                },
        ) {
            Icon(
                imageVector = if (important) Icons.Outlined.Warning else Icons.Outlined.Info,
                contentDescription = null,
                modifier = Modifier.padding(8.dp),
                tint =
                    if (important) {
                        MaterialTheme.colorScheme.onWarningSurface
                    } else {
                        MaterialTheme.colorScheme.onSecondaryContainer
                    },
            )
        }
        Spacer(modifier = Modifier.width(12.dp))
        Column(modifier = Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(4.dp)) {
            Text(text = title, style = MaterialTheme.typography.titleSmall, fontWeight = FontWeight.Bold)
            Text(
                text = body,
                style = MaterialTheme.typography.bodyMedium,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
            )
        }
    }
}
