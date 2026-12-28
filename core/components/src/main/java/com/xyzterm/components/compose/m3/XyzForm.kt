package com.xyzterm.components.compose.m3

import androidx.compose.foundation.text.input.TextFieldState
import androidx.compose.foundation.text.input.rememberTextFieldState
import androidx.compose.foundation.text.input.setTextAndPlaceCursorAtEnd
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.snapshotFlow
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.withTimeoutOrNull

/** Bridges a value/onValueChange caller to Compose's state-based text fields. */
@Composable
fun rememberSyncedTextFieldState(value: String, onValueChange: (String) -> Unit): TextFieldState {
    val state = rememberTextFieldState(initialText = value)
    val currentValue by rememberUpdatedState(value)
    val currentOnValueChange by rememberUpdatedState(onValueChange)

    LaunchedEffect(state) {
        snapshotFlow { state.text.toString() }
            .collect { text ->
                if (text != currentValue) {
                    val previous = currentValue
                    currentOnValueChange(text)
                    // Wait for the parent to accept or normalize the edit. If it
                    // rejects a character and value never changes, pull the field
                    // back to the parent's value instead of desyncing.
                    withTimeoutOrNull(100) {
                        snapshotFlow { currentValue }.first { it != previous }
                    }
                    if (state.text.toString() == text && text != currentValue) {
                        state.setTextAndPlaceCursorAtEnd(currentValue)
                    }
                }
            }
    }
    LaunchedEffect(value) {
        if (state.text.toString() != value) state.setTextAndPlaceCursorAtEnd(value)
    }
    return state
}
