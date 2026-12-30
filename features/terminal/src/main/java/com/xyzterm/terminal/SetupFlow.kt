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
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.Icon
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.LifecycleEventObserver
import androidx.lifecycle.LifecycleOwner
import androidx.lifecycle.lifecycleScope
import com.xyzterm.activities.settings.DisclaimerScreen
import com.xyzterm.activities.terminal.Terminal
import com.xyzterm.components.OnboardingCheckGlyph
import com.xyzterm.components.OnboardingChip
import com.xyzterm.components.OnboardingColors
import com.xyzterm.components.OnboardingPermissionCard
import com.xyzterm.components.OnboardingPrimaryButton
import com.xyzterm.components.OnboardingProgressBar
import com.xyzterm.components.OnboardingProgressDots
import com.xyzterm.components.OnboardingPromptGlyph
import com.xyzterm.components.OnboardingScaffold
import com.xyzterm.components.OnboardingType
import com.xyzterm.components.OnboardingWavyBlob
import com.xyzterm.file.FilePermission
import com.xyzterm.icons.XyzIcons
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

        Column(modifier = Modifier.padding(horizontal = 24.dp)) {
            Text(
                text = stringResource(strings.permission_heading),
                style = OnboardingType.pageTitle,
                color = OnboardingColors.Content,
            )
            Spacer(modifier = Modifier.height(10.dp))
            Text(
                text = stringResource(strings.permission_desc),
                style = OnboardingType.intro,
                color = OnboardingColors.Muted,
            )
        }

        Column(
            modifier = Modifier.fillMaxWidth().weight(1f).padding(top = 28.dp).verticalScroll(rememberScrollState()),
            verticalArrangement = Arrangement.spacedBy(12.dp),
        ) {
            OnboardingPermissionCard(
                title = stringResource(strings.permission_storage),
                description = stringResource(strings.permission_storage_desc),
                granted = storageGranted,
                shape = RoundedCornerShape(28.dp),
                icon = XyzIcons.Folder,
                lobes = 9,
                modifier = Modifier.padding(horizontal = 16.dp),
                onClick = onStorageClick,
            )
            OnboardingPermissionCard(
                title = stringResource(strings.permission_notifications),
                description = stringResource(strings.permission_notifications_desc),
                granted = notificationsGranted,
                shape = RoundedCornerShape(44.dp),
                icon = XyzIcons.Bell,
                modifier = Modifier.padding(horizontal = 16.dp),
                onClick = onNotificationsClick,
            )
        }

        Box(modifier = Modifier.fillMaxWidth().padding(start = 16.dp, end = 16.dp, top = 16.dp, bottom = 24.dp)) {
            OnboardingPrimaryButton(
                text = stringResource(strings.permission_continue),
                height = 72.dp,
                shape = RoundedCornerShape(36.dp),
                onClick = onContinue,
            )
        }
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
            verticalArrangement = Arrangement.spacedBy(20.dp, Alignment.CenterVertically),
        ) {
            OnboardingWavyBlob(
                modifier = Modifier.size(216.dp),
                color = OnboardingColors.Inactive,
                lobes = 9,
            ) {
                OnboardingPromptGlyph(modifier = Modifier.size(96.dp))
            }
            Column(
                modifier = Modifier.fillMaxWidth().padding(horizontal = 24.dp),
                horizontalAlignment = Alignment.CenterHorizontally,
            ) {
                Text(
                    text = stringResource(strings.install_heading),
                    style = OnboardingType.installTitle,
                    color = OnboardingColors.Content,
                    textAlign = TextAlign.Center,
                )
                Spacer(modifier = Modifier.height(10.dp))
                Text(
                    text = stringResource(strings.install_desc),
                    style = OnboardingType.intro,
                    color = OnboardingColors.Muted,
                    textAlign = TextAlign.Center,
                )
            }
            Column(
                modifier = Modifier.fillMaxWidth(),
                horizontalAlignment = Alignment.CenterHorizontally,
                verticalArrangement = Arrangement.spacedBy(8.dp),
            ) {
                OnboardingProgressBar(
                    progress = progress,
                    modifier = Modifier.fillMaxWidth().padding(horizontal = 35.dp),
                )
                Text(
                    text = stringResource(strings.installing),
                    style = OnboardingType.progressLabel,
                    fontWeight = FontWeight.Bold,
                    color = OnboardingColors.Accent,
                )
            }
        }

        Row(
            modifier =
                Modifier.fillMaxWidth()
                    .padding(start = 12.dp, end = 12.dp, bottom = 24.dp)
                    .clip(RoundedCornerShape(24.dp))
                    .background(OnboardingColors.WarningBackground)
                    .padding(16.dp),
            horizontalArrangement = Arrangement.spacedBy(14.dp),
            verticalAlignment = Alignment.Top,
        ) {
            Icon(
                imageVector = XyzIcons.Warning,
                contentDescription = null,
                tint = OnboardingColors.OnWarning,
                modifier = Modifier.size(22.dp),
            )
            Text(
                text = stringResource(strings.warn_dont_leave_setup),
                fontSize = 14.sp,
                lineHeight = 20.sp,
                color = OnboardingColors.OnWarning,
            )
        }
    }
}

/** Final onboarding screen: the rootfs is ready and the user chooses when to enter the terminal. */
@Composable
fun InstallSuccessScreen(onOpenTerminal: () -> Unit) {
    val context = LocalContext.current
    val abiLabel = remember {
        val available = context.assets.list("terminal")?.toSet().orEmpty()
        pickRootfsAsset(rootfsAssetForAbi(Build.SUPPORTED_ABIS), available)?.abi
            ?: rootfsAssetForAbi(Build.SUPPORTED_ABIS)?.abi
            ?: "Linux"
    }
    OnboardingScaffold {
        OnboardingProgressDots(step = 3)

        Column(
            modifier = Modifier.fillMaxWidth().weight(1f),
            horizontalAlignment = Alignment.CenterHorizontally,
            verticalArrangement = Arrangement.spacedBy(20.dp, Alignment.CenterVertically),
        ) {
            OnboardingWavyBlob(
                modifier = Modifier.size(232.dp),
                color = OnboardingColors.Teal,
                lobes = 12,
            ) {
                OnboardingCheckGlyph(modifier = Modifier.size(112.dp), color = OnboardingColors.GrantedLabel)
            }
            Column(
                modifier = Modifier.fillMaxWidth().padding(horizontal = 24.dp),
                horizontalAlignment = Alignment.CenterHorizontally,
            ) {
                Text(
                    text = stringResource(strings.install_success_title),
                    style = OnboardingType.successTitle,
                    color = OnboardingColors.Content,
                    textAlign = TextAlign.Center,
                )
                Spacer(modifier = Modifier.height(10.dp))
                Text(
                    text = stringResource(strings.install_success_desc),
                    style = OnboardingType.intro,
                    color = OnboardingColors.Muted,
                    textAlign = TextAlign.Center,
                )
            }
            Row(
                horizontalArrangement = Arrangement.spacedBy(8.dp),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                OnboardingChip(
                    text = stringResource(strings.install_success_no_root),
                    icon = XyzIcons.Shield,
                )
                OnboardingChip(
                    text = stringResource(strings.install_success_no_telemetry),
                    icon = XyzIcons.Eye,
                )
                OnboardingChip(
                    text = abiLabel,
                    icon = XyzIcons.Cpu,
                )
            }
        }
        Box(modifier = Modifier.fillMaxWidth().padding(start = 16.dp, end = 16.dp, top = 16.dp, bottom = 24.dp)) {
            OnboardingPrimaryButton(
                text = stringResource(strings.install_open_terminal),
                height = 72.dp,
                shape = RoundedCornerShape(36.dp),
                icon = XyzIcons.Terminal,
                onClick = onOpenTerminal,
            )
        }
    }
}
