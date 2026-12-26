package com.xyzterm.components

import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.text.input.TextFieldLineLimits
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Button
import androidx.compose.material3.FilledTonalButton
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedSecureTextField
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.remember
import androidx.compose.ui.Modifier
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.unit.dp
import com.xyzterm.components.compose.utils.XyzShapes
import com.xyzterm.icons.Error
import com.xyzterm.icons.XyzIcons
import com.xyzterm.resources.strings

@Composable
fun SingleInputDialog(
    title: String,
    inputLabel: String,
    inputValue: String,
    onInputValueChange: (String) -> Unit,
    onConfirm: () -> Unit,
    onDismiss: () -> Unit = {},
    onFinish: () -> Unit = {},
    singleLineMode: Boolean = true,
    confirmText: String = stringResource(strings.apply),
    confirmEnabled: Boolean = true,
    errorMessage: String? = null,
    isPassword: Boolean = false,
) {
    val focusRequester = remember { FocusRequester() }
    val state = rememberSyncedTextFieldState(inputValue, onInputValueChange)
    val onImeDone = {
        // The confirm button's guards apply to the IME too.
        if (confirmEnabled && errorMessage == null) {
            onConfirm()
            onFinish()
        }
    }
    val supportingText: (@Composable () -> Unit)? =
        if (errorMessage != null) {
            {
                Text(
                    text = errorMessage,
                    color = MaterialTheme.colorScheme.error,
                    modifier = Modifier.fillMaxWidth(),
                )
            }
        } else {
            null
        }
    val trailingIcon: (@Composable () -> Unit)? =
        if (errorMessage != null) {
            {
                Icon(
                    XyzIcons.Error,
                    stringResource(strings.error),
                    tint = MaterialTheme.colorScheme.error,
                )
            }
        } else {
            null
        }

    AlertDialog(
        onDismissRequest = {
            onDismiss()
            onFinish()
        },
        shape = XyzShapes.Dialog,
        containerColor = MaterialTheme.colorScheme.surfaceContainerHigh,
        title = { Text(text = title, style = MaterialTheme.typography.headlineSmall) },
        text = {
            Column(modifier = Modifier.fillMaxWidth().padding(top = 4.dp)) {
                if (isPassword) {
                    OutlinedSecureTextField(
                        state = state,
                        label = { Text(inputLabel) },
                        modifier = Modifier.fillMaxWidth().focusRequester(focusRequester),
                        isError = errorMessage != null,
                        supportingText = supportingText,
                        trailingIcon = trailingIcon,
                        shape = XyzShapes.Field,
                        keyboardOptions = KeyboardOptions.Default.copy(imeAction = ImeAction.Done),
                        onKeyboardAction = { _ -> onImeDone() },
                    )
                } else {
                    OutlinedTextField(
                        state = state,
                        label = { Text(inputLabel) },
                        modifier = Modifier.fillMaxWidth().focusRequester(focusRequester),
                        isError = errorMessage != null,
                        supportingText = supportingText,
                        trailingIcon = trailingIcon,
                        shape = XyzShapes.Field,
                        keyboardOptions = KeyboardOptions.Default.copy(imeAction = ImeAction.Done),
                        onKeyboardAction = { _ -> onImeDone() },
                        lineLimits =
                            if (singleLineMode) {
                                TextFieldLineLimits.SingleLine
                            } else {
                                TextFieldLineLimits.Default
                            },
                    )
                }

                LaunchedEffect(Unit) { focusRequester.requestFocus() }
            }
        },
        confirmButton = {
            Button(
                enabled = confirmEnabled && errorMessage == null,
                onClick = {
                    onConfirm()
                    onFinish()
                },
            ) {
                Text(confirmText)
            }
        },
        dismissButton = {
            FilledTonalButton(
                onClick = {
                    onDismiss()
                    onFinish()
                },
            ) {
                Text(stringResource(id = strings.cancel))
            }
        },
    )
}
