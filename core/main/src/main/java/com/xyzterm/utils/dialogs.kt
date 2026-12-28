package com.xyzterm.utils

import android.app.Activity
import androidx.annotation.StringRes
import androidx.appcompat.app.AlertDialog
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.width
import androidx.compose.material3.MaterialTheme
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.mutableStateListOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.compose.ui.window.Dialog
import androidx.compose.ui.window.DialogProperties
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.LifecycleEventObserver
import androidx.lifecycle.LifecycleOwner
import com.xyzterm.components.compose.m3.XyzButton
import com.xyzterm.components.compose.m3.XyzDialogContent
import com.xyzterm.components.compose.m3.XyzDialogTone
import com.xyzterm.components.compose.m3.XyzTonalButton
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
        // The dialog window is transparent and the dialog card draws its own
        // rounded Surface; do not put an opaque rectangular background behind it.
        XyzTheme(snackbarHost = false, background = false) { request.content() }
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
    icon: ImageVector? = null,
    iconContainerColor: Color? = null,
    iconContentColor: Color? = null,
    tone: XyzDialogTone? = null,
    codeBlock: String? = null,
    codeBlockContainerColor: Color? = null,
    codeBlockContentColor: Color? = null,
    codeBlockTone: XyzDialogTone? = null,
    monospace: Boolean = false,
    textColor: Color? = null,
    extraContent: (@Composable ColumnScope.() -> Unit)? = null,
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
        icon = icon,
        iconContainerColor = iconContainerColor,
        iconContentColor = iconContentColor,
        tone = tone,
        codeBlock = codeBlock,
        codeBlockContainerColor = codeBlockContainerColor,
        codeBlockContentColor = codeBlockContentColor,
        codeBlockTone = codeBlockTone,
        monospace = monospace,
        textColor = textColor,
        extraContent = extraContent,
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
    icon: ImageVector? = null,
    iconContainerColor: Color? = null,
    iconContentColor: Color? = null,
    tone: XyzDialogTone? = null,
    codeBlock: String? = null,
    codeBlockContainerColor: Color? = null,
    codeBlockContentColor: Color? = null,
    codeBlockTone: XyzDialogTone? = null,
    monospace: Boolean = false,
    textColor: Color? = null,
    extraContent: (@Composable ColumnScope.() -> Unit)? = null,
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
            XyzDialogContent(
                title = title,
                icon = icon,
                iconContainerColor = iconContainerColor,
                iconContentColor = iconContentColor,
                tone = tone,
                text = msg,
                textStyle =
                    if (monospace) {
                        MaterialTheme.typography.bodyLarge.copy(
                            fontFamily = FontFamily.Monospace,
                            fontSize = 14.sp,
                            lineHeight = 20.sp,
                        )
                    } else {
                        null
                    },
                textColor = textColor,
                codeBlock = codeBlock,
                codeBlockContainerColor = codeBlockContainerColor,
                codeBlockContentColor = codeBlockContentColor,
                codeBlockTone = codeBlockTone,
                content = extraContent,
                buttons = {
                    if (onCancel != null) {
                        XyzTonalButton(
                            text = cancelText,
                            onClick = {
                                DialogHost.remove(id)
                                onCancel.invoke(null)
                            },
                        )
                        Spacer(modifier = Modifier.width(8.dp))
                    }
                    XyzButton(
                        text = okText,
                        onClick = {
                            DialogHost.remove(id)
                            onOk(null)
                        },
                    )
                },
            )
        },
    )
}
