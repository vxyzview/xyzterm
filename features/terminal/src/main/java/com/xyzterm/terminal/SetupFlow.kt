@file:OptIn(androidx.compose.material3.ExperimentalMaterial3ExpressiveApi::class)

package com.xyzterm.terminal

import android.Manifest
import android.os.Build
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.animation.AnimatedContent
import androidx.compose.animation.core.RepeatMode
import androidx.compose.animation.core.Spring
import androidx.compose.animation.core.animateFloat
import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.animation.core.infiniteRepeatable
import androidx.compose.animation.core.rememberInfiniteTransition
import androidx.compose.animation.core.spring
import androidx.compose.animation.core.tween
import androidx.compose.animation.fadeIn
import androidx.compose.animation.fadeOut
import androidx.compose.animation.slideInVertically
import androidx.compose.animation.slideOutVertically
import androidx.compose.animation.togetherWith
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.Check
import androidx.compose.material.icons.outlined.Info
import androidx.compose.material.icons.outlined.Notifications
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.LinearWavyProgressIndicator
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.TransformOrigin
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.role
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.LifecycleEventObserver
import androidx.lifecycle.LifecycleOwner
import androidx.lifecycle.lifecycleScope
import com.xyzterm.activities.settings.DisclaimerScreen
import com.xyzterm.activities.terminal.Terminal
import com.xyzterm.components.SetupCard
import com.xyzterm.components.SetupHeading
import com.xyzterm.components.SetupPrimaryAction
import com.xyzterm.components.SetupSecondaryAction
import com.xyzterm.components.SetupShell
import com.xyzterm.components.SetupStateHero
import com.xyzterm.file.FilePermission
import com.xyzterm.resources.drawables
import com.xyzterm.resources.strings
import com.xyzterm.settings.Settings
import com.xyzterm.utils.formatFileSize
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
            (slideInVertically(tween(280)) { if (forward) it / 12 else -it / 12 } + fadeIn(tween(260))).togetherWith(
                slideOutVertically(tween(200)) { if (forward) -it / 16 else it / 16 } + fadeOut(tween(160)),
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

/** Final step after the install finishes: one check, one sentence, one action. */
@Composable
fun SetupCompleteScreen(
    onOpen: () -> Unit,
    onHome: () -> Unit,
) {
    var visible by remember { mutableStateOf(false) }
    LaunchedEffect(Unit) { visible = true }
    val scale by
        animateFloatAsState(
            targetValue = if (visible) 1f else 0.86f,
            animationSpec = spring(dampingRatio = 0.6f, stiffness = Spring.StiffnessMediumLow),
            label = "completeScale",
        )
    val alpha by
        animateFloatAsState(
            targetValue = if (visible) 1f else 0f,
            animationSpec = tween(300),
            label = "completeAlpha",
        )

    SetupShell(step = 3) {
        Column(
            modifier =
                Modifier.fillMaxWidth().graphicsLayer {
                    scaleX = scale
                    scaleY = scale
                    this.alpha = alpha
                },
            verticalArrangement = Arrangement.spacedBy(6.dp),
        ) {
            SetupStateHero(
                icon = Icons.Default.Check,
                title = stringResource(strings.setup_complete_title),
                message = stringResource(strings.setup_complete_desc),
            ) {
                Text(
                    text = stringResource(strings.setup_complete_info),
                    style = MaterialTheme.typography.bodyMedium,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                    textAlign = TextAlign.Center,
                    modifier = Modifier.fillMaxWidth().padding(bottom = 8.dp),
                )
                SetupPrimaryAction(text = stringResource(strings.setup_complete_open), onClick = onOpen)
                SetupSecondaryAction(text = stringResource(strings.back_to_home), onClick = onHome)
            }
        }
    }
}

@Composable
private fun PermissionStep(
    activity: Terminal,
    onContinue: () -> Unit,
) {
    val lifecycleOwner = LocalContext.current as LifecycleOwner
    val showNotifications = Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU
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

    val required = if (showNotifications) 2 else 1
    val allowed = (if (storageGranted) 1 else 0) + (if (showNotifications && notificationsGranted) 1 else 0)
    val complete = allowed == required

    SetupShell(step = 2) {
        SetupHeading(
            title = stringResource(strings.permission_heading),
            description = stringResource(strings.permission_desc),
        )
        PermissionProgress(allowed = allowed, required = required)

        SetupCard {
            Column {
                PermissionRow(
                    icon = Icons.Outlined.Info,
                    label = stringResource(strings.permission_storage),
                    description = stringResource(strings.permission_storage_desc),
                    granted = storageGranted,
                    onClick = {
                        activity.lifecycleScope.launch {
                            FilePermission.verifyStoragePermission(activity)
                            storageGranted = FilePermission.hasStorageAccess(activity)
                        }
                    },
                )
                if (showNotifications) {
                    HorizontalDivider(
                        modifier = Modifier.padding(horizontal = 16.dp),
                        color = MaterialTheme.colorScheme.outlineVariant.copy(alpha = 0.4f),
                    )
                    PermissionRow(
                        icon = Icons.Outlined.Notifications,
                        label = stringResource(strings.permission_notifications),
                        description = stringResource(strings.permission_notifications_desc),
                        granted = notificationsGranted,
                        onClick = { notificationLauncher.launch(Manifest.permission.POST_NOTIFICATIONS) },
                    )
                }
            }
        }

        SetupPrimaryAction(text = stringResource(strings.permission_continue), onClick = onContinue)
        if (!complete) {
            SetupSecondaryAction(text = stringResource(strings.permission_skip), onClick = onContinue)
        }
    }
}

@Composable
private fun PermissionProgress(
    allowed: Int,
    required: Int,
) {
    val status =
        if (allowed == required) {
            stringResource(strings.permission_all_set)
        } else {
            stringResource(strings.permission_allowed_count, allowed, required)
        }
    val complete = allowed == required
    Row(
        modifier =
            Modifier.fillMaxWidth().semantics(mergeDescendants = true) {
                liveRegion = LiveRegionMode.Polite
                contentDescription = status
            },
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(12.dp),
    ) {
        Row(modifier = Modifier.weight(1f), horizontalArrangement = Arrangement.spacedBy(6.dp)) {
            repeat(required) { index ->
                val filled = index < allowed
                val fraction by
                    animateFloatAsState(
                        targetValue = if (filled) 1f else 0f,
                        animationSpec = spring(dampingRatio = 0.7f, stiffness = Spring.StiffnessMediumLow),
                        label = "permissionSegment",
                    )
                Box(
                    modifier =
                        Modifier.weight(1f)
                            .height(3.dp)
                            .clip(MaterialTheme.shapes.extraSmall)
                            .background(
                                if (filled) {
                                    MaterialTheme.colorScheme.primary
                                } else {
                                    MaterialTheme.colorScheme.surfaceContainerHighest
                                },
                            )
                            .graphicsLayer {
                                transformOrigin = TransformOrigin(0f, 0.5f)
                                scaleX = 0.35f + 0.65f * fraction
                                alpha = 0.45f + 0.55f * fraction
                            },
                )
            }
        }
        Text(
            text = status,
            style = MaterialTheme.typography.labelMedium,
            fontWeight = FontWeight.SemiBold,
            color =
                if (complete) {
                    MaterialTheme.colorScheme.primary
                } else {
                    MaterialTheme.colorScheme.onSurfaceVariant
                },
        )
    }
}

/** One optional permission: icon, label, description, and a trailing Allow / Granted status. */
@Composable
private fun PermissionRow(
    icon: ImageVector,
    label: String,
    description: String,
    granted: Boolean,
    onClick: () -> Unit,
) {
    Row(
        modifier =
            Modifier.fillMaxWidth()
                .heightIn(min = 72.dp)
                // A granted row is a status, not an action: don't announce it as a button.
                .semantics { if (!granted) role = Role.Button }
                .clickable(
                    enabled = !granted,
                    onClickLabel =
                        stringResource(if (granted) strings.permission_granted else strings.permission_not_granted),
                    onClick = onClick,
                )
                .padding(horizontal = 16.dp, vertical = 12.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Icon(
            imageVector = icon,
            contentDescription = null,
            modifier = Modifier.size(24.dp),
            tint = MaterialTheme.colorScheme.onSurfaceVariant,
        )
        Spacer(modifier = Modifier.width(14.dp))
        Column(modifier = Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(2.dp)) {
            Text(text = label, style = MaterialTheme.typography.titleSmall, fontWeight = FontWeight.Bold)
            Text(
                text = description,
                style = MaterialTheme.typography.bodySmall,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
            )
        }
        Spacer(modifier = Modifier.width(8.dp))
        PermissionStatus(granted = granted)
    }
}

@Composable
private fun PermissionStatus(granted: Boolean) {
    Surface(
        shape = CircleShape,
        color =
            if (granted) {
                MaterialTheme.colorScheme.primaryContainer
            } else {
                MaterialTheme.colorScheme.surfaceContainerHigh
            },
    ) {
        Row(
            modifier = Modifier.padding(horizontal = 10.dp, vertical = 5.dp),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(4.dp),
        ) {
            if (granted) {
                Icon(
                    imageVector = Icons.Default.Check,
                    contentDescription = null,
                    modifier = Modifier.size(14.dp),
                    tint = MaterialTheme.colorScheme.onPrimaryContainer,
                )
            }
            Text(
                text = stringResource(if (granted) strings.permission_granted else strings.permission_allow),
                style = MaterialTheme.typography.labelMedium,
                fontWeight = FontWeight.SemiBold,
                color =
                    if (granted) {
                        MaterialTheme.colorScheme.onPrimaryContainer
                    } else {
                        MaterialTheme.colorScheme.onSurfaceVariant
                    },
            )
        }
    }
}

/**
 * The copying stage: a calm alpine mark with a soft pulsing halo, a tabular percentage, one thin progress bar and the
 * size label. Nothing moves except the halo and the bar.
 */
@Composable
fun InstallCopyingScreen(
    progress: Float?,
    downloadedBytes: Long,
    totalBytes: Long,
) {
    val percent = ((progress ?: 0f) * 100).toInt()
    val installStatus = "${stringResource(strings.installing)} $percent%"
    val haloTransition = rememberInfiniteTransition(label = "installHalo")
    val halo by
        haloTransition.animateFloat(
            initialValue = 0f,
            targetValue = 1f,
            animationSpec = infiniteRepeatable(animation = tween(1800), repeatMode = RepeatMode.Restart),
            label = "installHaloAlpha",
        )

    SetupShell(step = 3) {
        SetupHeading(
            title = stringResource(strings.install_heading),
            description = stringResource(strings.install_desc),
        )
        Column(
            modifier = Modifier.fillMaxWidth().padding(vertical = 8.dp),
            horizontalAlignment = Alignment.CenterHorizontally,
            verticalArrangement = Arrangement.spacedBy(16.dp),
        ) {
            Box(contentAlignment = Alignment.Center) {
                Surface(
                    modifier = Modifier.size(120.dp),
                    shape = CircleShape,
                    color = MaterialTheme.colorScheme.primaryContainer.copy(alpha = 0.18f + 0.22f * (1f - halo)),
                ) {}
                Surface(
                    modifier = Modifier.size(80.dp),
                    shape = MaterialTheme.shapes.extraLarge,
                    color = MaterialTheme.colorScheme.primaryContainer,
                ) {
                    Icon(
                        painter = painterResource(drawables.alpine_linux),
                        contentDescription = null,
                        modifier = Modifier.padding(18.dp),
                        tint = MaterialTheme.colorScheme.onPrimaryContainer,
                    )
                }
            }
            Text(
                text = "$percent%",
                style = MaterialTheme.typography.displaySmall.copy(fontFeatureSettings = "tnum"),
                fontWeight = FontWeight.ExtraBold,
            )
            LinearWavyProgressIndicator(
                progress = { progress ?: 0f },
                modifier =
                    Modifier.fillMaxWidth().height(6.dp).clip(CircleShape).semantics(mergeDescendants = true) {
                        contentDescription = installStatus
                    },
            )
            Text(
                text =
                    if (totalBytes > 0) {
                        "${formatFileSize(downloadedBytes)} / ${formatFileSize(totalBytes)}"
                    } else {
                        stringResource(strings.installing)
                    },
                style = MaterialTheme.typography.labelMedium,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
            )
        }
        Text(
            text = stringResource(strings.warn_dont_leave_setup),
            style = MaterialTheme.typography.bodyMedium,
            color = MaterialTheme.colorScheme.onSurfaceVariant,
            textAlign = TextAlign.Center,
            modifier = Modifier.fillMaxWidth(),
        )
    }
}
