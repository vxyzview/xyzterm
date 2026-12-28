package com.xyzterm.components.compose.m3

import androidx.compose.animation.AnimatedVisibility
import androidx.compose.animation.fadeIn
import androidx.compose.animation.fadeOut
import androidx.compose.animation.slideInVertically
import androidx.compose.animation.slideOutVertically
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import kotlinx.coroutines.delay

/** One transient message; [id] makes repeated identical messages restart the timer. */
data class XyzSnackbarMessage(val id: Int, val text: String)

/**
 * Process-wide snackbar state. [com.xyzterm.utils.toast] routes through this when a host is composed, so short messages
 * use the board's inverseSurface pill instead of a system toast.
 */
object XyzSnackbar {
    var current by mutableStateOf<XyzSnackbarMessage?>(null)
        private set

    private var nextId = 0
    private var shownId = -1
    private var hosts by mutableIntStateOf(0)

    fun show(text: String) {
        current = XyzSnackbarMessage(nextId++, text)
    }

    /** Claims [message] for the first host that sees it; later/new hosts must not replay it. */
    internal fun claim(message: XyzSnackbarMessage): Boolean {
        if (current?.id != message.id || shownId == message.id) return false
        shownId = message.id
        return true
    }

    fun hasHost(): Boolean = hosts > 0

    internal fun registerHost() {
        hosts++
    }

    internal fun unregisterHost() {
        hosts = (hosts - 1).coerceAtLeast(0)
    }
}

/** Draws the current snackbar at the bottom of the screen: 14 dp corners, inverseSurface, 14 sp medium text. */
@Composable
fun XyzSnackbarHost(modifier: Modifier = Modifier) {
    DisposableEffect(Unit) {
        XyzSnackbar.registerHost()
        onDispose { XyzSnackbar.unregisterHost() }
    }

    val message = XyzSnackbar.current
    var displayed by remember { mutableStateOf<XyzSnackbarMessage?>(null) }
    var visible by remember { mutableStateOf(false) }
    LaunchedEffect(message?.id) {
        val incoming = message ?: return@LaunchedEffect
        if (!XyzSnackbar.claim(incoming)) return@LaunchedEffect
        displayed = incoming
        visible = true
        delay(2600)
        if (displayed?.id == incoming.id) visible = false
    }

    AnimatedVisibility(
        visible = visible,
        enter = fadeIn() + slideInVertically { it / 2 },
        exit = fadeOut() + slideOutVertically { it / 2 },
        modifier = modifier,
    ) {
        Surface(
            modifier =
                Modifier.fillMaxWidth()
                    .navigationBarsPadding()
                    .imePadding()
                    .padding(horizontal = 12.dp)
                    .padding(bottom = 12.dp),
            shape = RoundedCornerShape(14.dp),
            color = MaterialTheme.colorScheme.inverseSurface,
            contentColor = MaterialTheme.colorScheme.inverseOnSurface,
            shadowElevation = 4.dp,
        ) {
            Box(
                modifier = Modifier.fillMaxWidth().heightIn(min = 52.dp).padding(start = 16.dp, end = 12.dp),
                contentAlignment = Alignment.CenterStart,
            ) {
                Text(
                    text = displayed?.text.orEmpty(),
                    style = MaterialTheme.typography.bodyMedium,
                    fontWeight = FontWeight.Medium,
                )
            }
        }
    }
}
