@file:OptIn(androidx.compose.material3.ExperimentalMaterial3ExpressiveApi::class)

package com.xyzterm.utils

import android.util.Log
import androidx.appcompat.app.AppCompatActivity
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.material3.LoadingIndicator
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.runtime.mutableStateOf
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.unit.dp
import androidx.lifecycle.lifecycleScope
import com.xyzterm.components.compose.utils.XyzShapes
import com.xyzterm.resources.getString
import com.xyzterm.resources.strings
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch

/**
 * Progress popup that survives configuration changes by rendering through [DialogHost]. Safe to create from any thread;
 * [show]/[hide]/[setMessage] are idempotent.
 */
class LoadingPopup(private val activity: AppCompatActivity?, hideAfterMillis: Long? = null) {
    private val id = DialogHost.nextId()
    private val message = mutableStateOf(strings.wait.getString())

    init {
        if (activity == null) {
            Log.e(this::class.java.simpleName, "Activity is null this loading popup will not show")
        }

        hideAfterMillis?.let { delayMillis ->
            show()
            activity?.lifecycleScope?.launch {
                delay(delayMillis)
                hide()
            }
        }
    }

    fun setMessage(message: String): LoadingPopup {
        this.message.value = message
        return this
    }

    fun show(): LoadingPopup {
        val activity = activity ?: return this
        if (activity.isFinishing || activity.isDestroyed) return this

        if (DialogHost.loadings.none { it.id == id }) {
            DialogHost.pushLoading(
                DialogRequest(id = id, createdAt = System.currentTimeMillis(), cancelable = false) {
                    Surface(
                        shape = XyzShapes.Dialog,
                        color = MaterialTheme.colorScheme.surfaceContainerHigh,
                        contentColor = MaterialTheme.colorScheme.onSurface,
                    ) {
                        Row(
                            modifier = Modifier.padding(horizontal = 20.dp, vertical = 16.dp),
                            verticalAlignment = Alignment.CenterVertically,
                        ) {
                            LoadingIndicator(modifier = Modifier.size(48.dp))
                            Spacer(modifier = Modifier.width(12.dp))
                            Text(text = message.value, style = MaterialTheme.typography.bodyLarge)
                        }
                    }
                },
            )
        }

        return this
    }

    fun hide() {
        DialogHost.remove(id)
    }
}
