package com.xyzterm.components

import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Button
import androidx.compose.material3.FilledTonalButton
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.TextRange
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.input.PasswordVisualTransformation
import androidx.compose.ui.text.input.TextFieldValue
import androidx.compose.ui.text.input.VisualTransformation
import com.xyzterm.components.compose.utils.XyzShapes
import com.xyzterm.icons.Error
import com.xyzterm.icons.XyzIcons
import com.xyzterm.resources.strings

// shortcut: value-based OutlinedTextField + PasswordVisualTransformation; migrate to the state-based secure field when
// it stabilizes.
@Suppress("DEPRECATION")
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

    var textFieldValue by remember {
        mutableStateOf(TextFieldValue(text = inputValue, selection = TextRange(inputValue.length)))
    }

    AlertDialog(
        onDismissRequest = {
            onDismiss()
            onFinish()
        },
        shape = XyzShapes.Card,
        containerColor = MaterialTheme.colorScheme.surfaceContainer,
        title = { Text(text = title) },
        text = {
            Column {
                OutlinedTextField(
                    value = textFieldValue,
                    singleLine = singleLineMode,
                    onValueChange = {
                        textFieldValue = it
                        onInputValueChange(it.text)
                    },
                    label = { Text(inputLabel) },
                    shape = XyzShapes.CardSmall,
                    visualTransformation =
                        if (isPassword) PasswordVisualTransformation() else VisualTransformation.None,
                    modifier = Modifier.fillMaxWidth().focusRequester(focusRequester),
                    isError = errorMessage != null,
                    supportingText =
                        if (errorMessage != null) {
                            {
                                Text(
                                    text = errorMessage,
                                    color = MaterialTheme.colorScheme.error,
                                    modifier = Modifier.fillMaxWidth(),
                                )
                            }
                        } else null,
                    trailingIcon =
                        if (errorMessage != null) {
                            {
                                Icon(
                                    XyzIcons.Error,
                                    stringResource(strings.error),
                                    tint = MaterialTheme.colorScheme.error,
                                )
                            }
                        } else null,
                    keyboardActions =
                        KeyboardActions(
                            onDone = {
                                // The confirm button's guards apply to the IME too.
                                if (confirmEnabled && errorMessage == null) {
                                    onConfirm()
                                    onFinish()
                                }
                            },
                        ),
                    keyboardOptions = KeyboardOptions.Default.copy(imeAction = ImeAction.Done),
                )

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
