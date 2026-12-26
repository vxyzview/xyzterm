package com.xyzterm.utils

import android.app.Activity
import androidx.annotation.StringRes
import androidx.appcompat.app.AlertDialog
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.Button
import androidx.compose.material3.FilledTonalButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.mutableStateListOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.unit.dp
import androidx.compose.ui.window.Dialog
import androidx.compose.ui.window.DialogProperties
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.LifecycleEventObserver
import androidx.lifecycle.LifecycleOwner
import com.xyzterm.components.compose.utils.XyzShapes
import com.xyzterm.extension.ActivityProvider
import com.xyzterm.resources.getString
import com.xyzterm.resources.strings
import com.xyzterm.theme.XyzTheme
import java.util.concurrent.atomic.AtomicLong
import kotlinx.coroutines.delay

// Requests outlive configuration changes by design; this caps orphans left behind
// when no host ever renders them again.
private const val REQUEST_TTL_MS = 5 * 60 * 1000L

class DialogRequest(
    val id: Long,
    val createdAt: Long,
    val cancelable: Boolean,
    val content: @Composable () -> Unit,
)

/**
 * Process-singleton store for state-hoisted dialogs. [dialog] and [LoadingPopup] push requests here; every activity
 * root must compose [AppDialogHost] once so the requests render.
 */
object DialogHost {
    val dialogs = mutableStateListOf<DialogRequest>()
    val loadings = mutableStateListOf<DialogRequest>()

    private val idCounter = AtomicLong()

    fun nextId(): Long = idCounter.getAndIncrement()

    fun push(request: DialogRequest) {
        dialogs.add(request)
    }

    fun pushLoading(request: DialogRequest) {
        loadings.add(request)
    }

    fun remove(id: Long) {
        dialogs.removeAll { it.id == id }
        loadings.removeAll { it.id == id }
    }
}

/** Renders every pending [DialogHost] request. Compose once per activity root, inside XyzTheme. */
@Composable
fun AppDialogHost() {
    if (!rememberHostResumed()) {
        // Paused hosts stay silent so a request is only visible in the foreground
        // activity, matching the old window-attached behaviour.
        return
    }

    DialogHost.dialogs.forEach { HostEntry(it) }

    DialogHost.loadings.forEach { HostEntry(it) }
}

@Composable
private fun rememberHostResumed(): Boolean {
    val lifecycleOwner = LocalContext.current as? LifecycleOwner
    val resumed = remember {
        mutableStateOf(lifecycleOwner?.lifecycle?.currentState?.isAtLeast(Lifecycle.State.RESUMED) ?: true)
    }
    DisposableEffect(lifecycleOwner) {
        if (lifecycleOwner == null) {
            onDispose {}
        } else {
            val observer = LifecycleEventObserver { _, event -> resumed.value = event == Lifecycle.Event.ON_RESUME }
            lifecycleOwner.lifecycle.addObserver(observer)
            onDispose { lifecycleOwner.lifecycle.removeObserver(observer) }
        }
    }
    return resumed.value
}

@Composable
private fun HostEntry(request: DialogRequest) {
    LaunchedEffect(request.id) {
        val remaining = REQUEST_TTL_MS - (System.currentTimeMillis() - request.createdAt)
        if (remaining > 0) {
            delay(remaining)
        }
        DialogHost.remove(request.id)
    }

    Dialog(
        onDismissRequest = { DialogHost.remove(request.id) },
        properties =
            DialogProperties(
                usePlatformDefaultWidth = true,
                dismissOnBackPress = request.cancelable,
                dismissOnClickOutside = request.cancelable,
            ),
    ) {
        XyzTheme { request.content() }
    }
}

fun dialogRes(
    activity: Activity? = ActivityProvider.currentActivity,
    title: String? = null,
    msg: String,
    @StringRes cancelRes: Int = strings.cancel,
    @StringRes okRes: Int = strings.ok,
    onOk: (AlertDialog?) -> Unit = {},
    onCancel: ((AlertDialog?) -> Unit)? = null,
    cancelable: Boolean = true,
) {
    dialog(
        activity = activity,
        title = title,
        msg = msg,
        cancelText = cancelRes.getString(),
        okText = okRes.getString(),
        onOk = onOk,
        onCancel = onCancel,
        cancelable = cancelable,
    )
}

/**
 * Shows a confirm dialog that survives configuration changes.
 *
 * The callbacks receive `null` instead of an [AlertDialog]: there is no AppCompat handle anymore. Callers must treat
 * the parameter as nullable-and-always-null (existing `?.dismiss()` style call sites are unaffected).
 */
fun dialog(
    activity: Activity? = ActivityProvider.currentActivity,
    title: String? = null,
    msg: String,
    cancelText: String = strings.cancel.getString(),
    okText: String = strings.ok.getString(),
    onOk: (AlertDialog?) -> Unit = {},
    onCancel: ((AlertDialog?) -> Unit)? = null,
    cancelable: Boolean = true,
) {
    if (activity == null) {
        toast(strings.unknown_error)
        return
    }
    if (activity.isFinishing || activity.isDestroyed) {
        toast(msg)
        return
    }

    val id = DialogHost.nextId()
    DialogHost.push(
        DialogRequest(id = id, createdAt = System.currentTimeMillis(), cancelable = cancelable) {
            Surface(
                shape = XyzShapes.Dialog,
                color = MaterialTheme.colorScheme.surfaceContainerHigh,
                contentColor = MaterialTheme.colorScheme.onSurface,
            ) {
                DialogContent(
                    title = title,
                    msg = msg,
                    cancelString = cancelText,
                    okString = okText,
                    onOk = {
                        DialogHost.remove(id)
                        onOk(null)
                    },
                    onCancel =
                        if (onCancel == null) {
                            null
                        } else {
                            {
                                DialogHost.remove(id)
                                onCancel.invoke(null)
                            }
                        },
                )
            }
        },
    )
}

@Composable
private fun DialogContent(
    title: String?,
    msg: String,
    cancelString: String,
    okString: String,
    onOk: () -> Unit,
    onCancel: (() -> Unit)? = null,
) {
    Column(modifier = Modifier.padding(24.dp)) {
        if (title != null) {
            Text(
                text = title,
                style = MaterialTheme.typography.headlineSmall,
                modifier = Modifier.padding(bottom = 16.dp),
            )
        }

        Column(modifier = Modifier.weight(1f, fill = false).verticalScroll(rememberScrollState())) {
            Text(
                text = msg,
                style = MaterialTheme.typography.bodyLarge,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
                modifier = Modifier.padding(bottom = 24.dp),
            )
        }

        Row(
            modifier = Modifier.fillMaxWidth(),
            horizontalArrangement = Arrangement.End,
            verticalAlignment = Alignment.CenterVertically,
        ) {
            if (onCancel != null) {
                FilledTonalButton(onClick = { onCancel() }) { Text(cancelString) }

                Spacer(modifier = Modifier.width(8.dp))
            }

            Button(onClick = { onOk() }) { Text(okString) }
        }
    }
}
