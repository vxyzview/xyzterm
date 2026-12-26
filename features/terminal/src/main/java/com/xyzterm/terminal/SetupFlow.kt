@file:OptIn(androidx.compose.material3.ExperimentalMaterial3ExpressiveApi::class)

package com.xyzterm.terminal

import android.Manifest
import android.os.Build
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.animation.AnimatedContent
import androidx.compose.animation.core.Spring
import androidx.compose.animation.core.spring
import androidx.compose.animation.core.tween
import androidx.compose.animation.fadeIn
import androidx.compose.animation.fadeOut
import androidx.compose.animation.slideInVertically
import androidx.compose.animation.slideOutVertically
import androidx.compose.animation.togetherWith
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.rounded.Check
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.LifecycleEventObserver
import androidx.lifecycle.LifecycleOwner
import androidx.lifecycle.lifecycleScope
import com.xyzterm.activities.settings.DisclaimerScreen
import com.xyzterm.activities.terminal.Terminal
import com.xyzterm.components.OnboardingChip
import com.xyzterm.components.OnboardingHeroMark
import com.xyzterm.components.OnboardingPermissionCard
import com.xyzterm.components.OnboardingPrimaryButton
import com.xyzterm.components.OnboardingProgressBar
import com.xyzterm.components.OnboardingProgressDots
import com.xyzterm.components.OnboardingPromptGlyph
import com.xyzterm.components.OnboardingScaffold
import com.xyzterm.file.FilePermission
import com.xyzterm.resources.strings
import com.xyzterm.settings.Settings
import kotlinx.coroutines.launch

private enum class SetupStep {
    Terms,
    Permissions,
    Install,
}

/** Three calm steps before the first shell: terms, permissions, then install. */
@Composable
fun SetupFlow(
    activity: Terminal,
    installContent: @Composable () -> Unit,
) {
    var step by remember {
        mutableStateOf(
            when {
                !Settings.shown_disclaimer -> SetupStep.Terms
                FilePermission.needsStoragePermission(activity) ||
                    (activity.notificationPermissionNeeded() && !Settings.shown_permissions) -> SetupStep.Permissions
                else -> SetupStep.Install
            },
        )
    }

    AnimatedContent(
        targetState = step,
        transitionSpec = {
            val forward = targetState.ordinal > initialState.ordinal
            (slideInVertically(spring(dampingRatio = 0.85f, stiffness = Spring.StiffnessMediumLow)) {
                    if (forward) it / 12 else -it / 12
                } + fadeIn(tween(200)))
                .togetherWith(
                    slideOutVertically(spring(dampingRatio = 0.85f, stiffness = Spring.StiffnessMediumLow)) {
                        if (forward) -it / 16 else it / 16
                    } + fadeOut(tween(140)),
                )
        },
        label = "setupStep",
    ) { current ->
        when (current) {
            SetupStep.Terms ->
                DisclaimerScreen(
                    onAccept = { step = SetupStep.Permissions },
                    onDecline = { activity.finishAffinity() },
                )

            SetupStep.Permissions ->
                PermissionStep(
                    activity = activity,
                    onContinue = {
                        Settings.shown_permissions = true
                        step = SetupStep.Install
                    },
                )

            SetupStep.Install -> installContent()
        }
    }
}

@Composable
private fun PermissionStep(
    activity: Terminal,
    onContinue: () -> Unit,
) {
    val lifecycleOwner = LocalContext.current as LifecycleOwner
    var storageGranted by remember { mutableStateOf(FilePermission.hasStorageAccess(activity)) }
    var notificationsGranted by remember { mutableStateOf(!activity.notificationPermissionNeeded()) }

    val notificationLauncher =
        rememberLauncherForActivityResult(ActivityResultContracts.RequestPermission()) { granted ->
            notificationsGranted = granted
        }

    DisposableEffect(lifecycleOwner) {
        val observer = LifecycleEventObserver { _, event ->
            if (event == Lifecycle.Event.ON_RESUME) {
                storageGranted = FilePermission.hasStorageAccess(activity)
                notificationsGranted = !activity.notificationPermissionNeeded()
            }
        }
        lifecycleOwner.lifecycle.addObserver(observer)
        onDispose { lifecycleOwner.lifecycle.removeObserver(observer) }
    }

    OnboardingPermissionsScreen(
        storageGranted = storageGranted,
        notificationsGranted = notificationsGranted,
        onStorageClick = {
            activity.lifecycleScope.launch {
                FilePermission.verifyStoragePermission(activity)
                storageGranted = FilePermission.hasStorageAccess(activity)
            }
        },
        onNotificationsClick = {
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) {
                notificationLauncher.launch(Manifest.permission.POST_NOTIFICATIONS)
            }
        },
        onContinue = onContinue,
    )
}

/** Reference-style permissions step; split from [PermissionStep] so it can be screenshot-tested. */
@Composable
fun OnboardingPermissionsScreen(
    storageGranted: Boolean,
    notificationsGranted: Boolean,
    onStorageClick: () -> Unit,
    onNotificationsClick: () -> Unit,
    onContinue: () -> Unit,
) {
    OnboardingScaffold {
        OnboardingProgressDots(step = 2)

        Text(
            text = stringResource(strings.permission_heading),
            style = MaterialTheme.typography.headlineLargeEmphasized,
            color = MaterialTheme.colorScheme.onBackground,
        )
        Text(
            text = stringResource(strings.permission_desc),
            style = MaterialTheme.typography.bodyLarge,
            color = MaterialTheme.colorScheme.onSurfaceVariant,
        )

        Column(
            modifier = Modifier.fillMaxWidth().weight(1f).verticalScroll(rememberScrollState()),
            verticalArrangement = Arrangement.spacedBy(12.dp),
        ) {
            OnboardingPermissionCard(
                title = stringResource(strings.permission_storage),
                description = stringResource(strings.permission_storage_desc),
                granted = storageGranted,
                onClick = onStorageClick,
            )
            OnboardingPermissionCard(
                title = stringResource(strings.permission_notifications),
                description = stringResource(strings.permission_notifications_desc),
                granted = notificationsGranted,
                onClick = onNotificationsClick,
            )
        }

        OnboardingPrimaryButton(
            text = stringResource(strings.permission_continue),
            onClick = onContinue,
        )
    }
}

/** The installation stage, driven live by the rootfs copy progress. */
@Composable
fun InstallCopyingScreen(progress: Float?) {
    OnboardingScaffold {
        OnboardingProgressDots(step = 3)

        Column(
            modifier = Modifier.fillMaxWidth().weight(1f),
            horizontalAlignment = Alignment.CenterHorizontally,
            verticalArrangement = Arrangement.spacedBy(24.dp, Alignment.CenterVertically),
        ) {
            OnboardingHeroMark(modifier = Modifier.size(208.dp)) {
                OnboardingPromptGlyph(
                    modifier = Modifier.size(120.dp),
                    color = MaterialTheme.colorScheme.onTertiaryContainer,
                )
            }
            Column(
                horizontalAlignment = Alignment.CenterHorizontally,
                verticalArrangement = Arrangement.spacedBy(10.dp),
            ) {
                Text(
                    text = stringResource(strings.install_heading),
                    style = MaterialTheme.typography.headlineMediumEmphasized,
                    color = MaterialTheme.colorScheme.onBackground,
                    textAlign = TextAlign.Center,
                )
                Text(
                    text = stringResource(strings.install_desc),
                    style = MaterialTheme.typography.bodyLarge,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                    textAlign = TextAlign.Center,
                )
            }
            OnboardingProgressBar(progress = progress, modifier = Modifier.fillMaxWidth())
        }
    }
}

/** Final onboarding screen: the rootfs is ready and the user chooses when to enter the terminal. */
@Composable
fun InstallSuccessScreen(onOpenTerminal: () -> Unit) {
    OnboardingScaffold {
        Column(
            modifier = Modifier.fillMaxWidth().weight(1f),
            horizontalAlignment = Alignment.CenterHorizontally,
            verticalArrangement = Arrangement.spacedBy(24.dp, Alignment.CenterVertically),
        ) {
            OnboardingHeroMark(modifier = Modifier.size(232.dp)) {
                Icon(
                    imageVector = Icons.Rounded.Check,
                    contentDescription = null,
                    tint = MaterialTheme.colorScheme.onTertiaryContainer,
                    modifier = Modifier.size(104.dp),
                )
            }
            Column(
                horizontalAlignment = Alignment.CenterHorizontally,
                verticalArrangement = Arrangement.spacedBy(10.dp),
            ) {
                Text(
                    text = stringResource(strings.install_success_title),
                    style = MaterialTheme.typography.displaySmallEmphasized,
                    color = MaterialTheme.colorScheme.onBackground,
                    textAlign = TextAlign.Center,
                )
                Text(
                    text = stringResource(strings.install_success_desc),
                    style = MaterialTheme.typography.bodyLarge,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                    textAlign = TextAlign.Center,
                )
            }
            Row(
                horizontalArrangement = Arrangement.spacedBy(8.dp),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                OnboardingChip(
                    text = stringResource(strings.install_success_no_root),
                    icon = Icons.Rounded.Check,
                )
                OnboardingChip(
                    text = stringResource(strings.install_success_no_telemetry),
                    icon = Icons.Rounded.Check,
                )
                OnboardingChip(
                    text = stringResource(strings.install_success_arm64),
                    icon = Icons.Rounded.Check,
                )
            }
        }
        OnboardingPrimaryButton(
            text = stringResource(strings.install_open_terminal),
            onClick = onOpenTerminal,
        )
    }
}
