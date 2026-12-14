@file:OptIn(androidx.compose.material3.ExperimentalMaterial3ExpressiveApi::class)

package com.xyzterm.terminal

import android.Manifest
import android.os.Build
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.animation.AnimatedContent
import androidx.compose.animation.animateContentSize
import androidx.compose.animation.core.Spring
import androidx.compose.animation.core.animateFloatAsState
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
import androidx.compose.material3.ContainedLoadingIndicator
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.LinearWavyProgressIndicator
import androidx.compose.material3.LoadingIndicator
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Surface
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
import androidx.compose.ui.graphics.TransformOrigin
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.platform.LocalContext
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
import com.xyzterm.file.FilePermission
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
                            .height(10.dp)
                            .clip(CircleShape)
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
        Surface(
            modifier = Modifier.size(44.dp),
            shape = MaterialTheme.shapes.small,
            color =
                if (granted) {
                    MaterialTheme.colorScheme.primaryContainer
                } else {
                    MaterialTheme.colorScheme.surfaceContainerHigh
                },
        ) {
            Box(contentAlignment = Alignment.Center) {
                Icon(
                    imageVector = icon,
                    contentDescription = null,
                    modifier = Modifier.size(22.dp),
                    tint =
                        if (granted) {
                            MaterialTheme.colorScheme.onPrimaryContainer
                        } else {
                            MaterialTheme.colorScheme.onSurfaceVariant
                        },
                )
            }
        }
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
        modifier = Modifier.animateContentSize(spring(dampingRatio = 0.8f, stiffness = Spring.StiffnessMediumLow)),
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
 * The installation stage, driven live by the copy callbacks: a contained expressive loading indicator morphing with
 * progress, the percentage, the wavy bar and the size label. No staged or artificial waiting anywhere.
 */
@Composable
fun InstallCopyingScreen(
    progress: Float?,
    downloadedBytes: Long,
    totalBytes: Long,
) {
    val percent = ((progress ?: 0f) * 100).toInt()
    val installStatus = "${stringResource(strings.installing)} $percent%"

    SetupShell(step = 3) {
        SetupHeading(
            title = stringResource(strings.install_heading),
            description = stringResource(strings.install_desc),
        )
        Column(
            modifier = Modifier.fillMaxWidth().padding(vertical = 8.dp),
            horizontalAlignment = Alignment.CenterHorizontally,
            verticalArrangement = Arrangement.spacedBy(20.dp),
        ) {
            if (progress != null) {
                ContainedLoadingIndicator(progress = { progress }, modifier = Modifier.size(132.dp))
            } else {
                LoadingIndicator(modifier = Modifier.size(132.dp))
            }
            Text(
                text = "$percent%",
                style = MaterialTheme.typography.displayMedium.copy(fontFeatureSettings = "tnum"),
                fontWeight = FontWeight.ExtraBold,
            )
            if (progress != null) {
                LinearWavyProgressIndicator(
                    progress = { progress },
                    modifier =
                        Modifier.fillMaxWidth().height(10.dp).clip(CircleShape).semantics(mergeDescendants = true) {
                            contentDescription = installStatus
                        },
                )
            } else {
                LinearWavyProgressIndicator(
                    modifier =
                        Modifier.fillMaxWidth().height(10.dp).clip(CircleShape).semantics(mergeDescendants = true) {
                            contentDescription = installStatus
                        },
                )
            }
            if (totalBytes > 0) {
                Row(
                    horizontalArrangement = Arrangement.spacedBy(10.dp),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    InstallStatChip(text = formatFileSize(downloadedBytes), container = true)
                    Text(
                        text = "/",
                        style = MaterialTheme.typography.titleMedium,
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                    )
                    InstallStatChip(text = formatFileSize(totalBytes), container = false)
                }
            } else {
                Text(
                    text = stringResource(strings.installing),
                    style = MaterialTheme.typography.labelMedium,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                )
            }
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

/** One live size readout on the install screen: downloaded size filled, total size tonal. */
@Composable
private fun InstallStatChip(
    text: String,
    container: Boolean,
) {
    Surface(
        shape = CircleShape,
        color =
            if (container) {
                MaterialTheme.colorScheme.primaryContainer
            } else {
                MaterialTheme.colorScheme.surfaceContainerHigh
            },
    ) {
        Text(
            text = text,
            style = MaterialTheme.typography.labelLarge.copy(fontFeatureSettings = "tnum"),
            fontWeight = FontWeight.Bold,
            color =
                if (container) {
                    MaterialTheme.colorScheme.onPrimaryContainer
                } else {
                    MaterialTheme.colorScheme.onSurfaceVariant
                },
            modifier = Modifier.padding(horizontal = 14.dp, vertical = 7.dp),
        )
    }
}
