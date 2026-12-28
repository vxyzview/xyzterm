package com.xyzterm.components

import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.text.input.TextFieldLineLimits
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedSecureTextField
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.OutlinedTextFieldDefaults
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.remember
import androidx.compose.ui.Modifier
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.unit.dp
import com.xyzterm.components.compose.m3.XyzButton
import com.xyzterm.components.compose.m3.XyzDialog
import com.xyzterm.components.compose.m3.XyzTonalButton
import com.xyzterm.components.compose.m3.rememberSyncedTextFieldState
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
    icon: ImageVector? = null,
) {
    val focusRequester = remember { FocusRequester() }
    val state = rememberSyncedTextFieldState(inputValue, onInputValueChange)
    val onImeDone = {
        // The confirm button's guards apply to the IME too.
        if (confirmEnabled && errorMessage == null) {
            onInputValueChange(state.text.toString())
            onConfirm()
            onFinish()
        }
    }

    val fieldShape = RoundedCornerShape(16.dp)
    val supportingText: (@Composable () -> Unit)? =
        if (errorMessage != null) {
            {
                Text(
                    text = errorMessage,
                    color = MaterialTheme.colorScheme.error,
                    style = MaterialTheme.typography.bodySmall,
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
                    XyzIcons.Warning,
                    stringResource(strings.error),
                    tint = MaterialTheme.colorScheme.error,
                    modifier = Modifier.size(22.dp),
                )
            }
        } else {
            null
        }
    val fieldColors =
        OutlinedTextFieldDefaults.colors(
            focusedBorderColor = MaterialTheme.colorScheme.primary,
            unfocusedBorderColor = MaterialTheme.colorScheme.outline,
            focusedLabelColor = MaterialTheme.colorScheme.primary,
            unfocusedLabelColor = MaterialTheme.colorScheme.onSurfaceVariant,
            errorBorderColor = MaterialTheme.colorScheme.error,
            errorLabelColor = MaterialTheme.colorScheme.error,
            focusedContainerColor = androidx.compose.ui.graphics.Color.Transparent,
            unfocusedContainerColor = androidx.compose.ui.graphics.Color.Transparent,
            errorContainerColor = androidx.compose.ui.graphics.Color.Transparent,
        )

    XyzDialog(
        onDismissRequest = {
            onDismiss()
            onFinish()
        },
        title = title,
        icon = icon,
        content = {
            Column {
                if (isPassword) {
                    OutlinedSecureTextField(
                        state = state,
                        label = { Text(inputLabel) },
                        modifier = Modifier.fillMaxWidth().focusRequester(focusRequester),
                        isError = errorMessage != null,
                        supportingText = supportingText,
                        trailingIcon = trailingIcon,
                        shape = fieldShape,
                        colors = fieldColors,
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
                        shape = fieldShape,
                        colors = fieldColors,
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
        buttons = {
            XyzTonalButton(
                text = stringResource(id = strings.cancel),
                onClick = {
                    onDismiss()
                    onFinish()
                },
            )
            Spacer(modifier = Modifier.size(8.dp))
            XyzButton(
                text = confirmText,
                enabled = confirmEnabled && errorMessage == null,
                onClick = {
                    onInputValueChange(state.text.toString())
                    onConfirm()
                    onFinish()
                },
            )
        },
    )
}
