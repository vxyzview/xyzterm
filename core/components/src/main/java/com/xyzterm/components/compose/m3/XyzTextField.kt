package com.xyzterm.components.compose.m3

import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.OutlinedTextFieldDefaults
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp

/**
 * The dialog input from the boards: 16 dp corners, 2 dp/1 dp outline, 12/16 floating label and 16/24 value text.
 * Monospace is used for paths, hosts and commands.
 */
@Composable
fun XyzTextField(
    value: String,
    onValueChange: (String) -> Unit,
    label: String,
    modifier: Modifier = Modifier,
    isError: Boolean = false,
    supportingText: String? = null,
    monospace: Boolean = false,
    singleLine: Boolean = true,
    enabled: Boolean = true,
    keyboardOptions: KeyboardOptions = KeyboardOptions.Default,
    trailingIcon: (@Composable () -> Unit)? = null,
) {
    val errorColor = MaterialTheme.colorScheme.error
    val neutralColor = MaterialTheme.colorScheme.onSurfaceVariant
    OutlinedTextField(
        value = value,
        onValueChange = onValueChange,
        modifier = modifier.fillMaxWidth(),
        enabled = enabled,
        label = { Text(text = label, fontSize = 12.sp, lineHeight = 16.sp) },
        isError = isError,
        supportingText =
            if (supportingText != null) {
                {
                    Text(
                        text = supportingText,
                        fontSize = 12.sp,
                        lineHeight = 16.sp,
                        color = if (isError) errorColor else neutralColor,
                    )
                }
            } else {
                null
            },
        trailingIcon = trailingIcon,
        singleLine = singleLine,
        shape = androidx.compose.foundation.shape.RoundedCornerShape(16.dp),
        textStyle =
            MaterialTheme.typography.bodyLarge.copy(
                fontSize = 16.sp,
                lineHeight = 24.sp,
                fontFamily = if (monospace) FontFamily.Monospace else FontFamily.Default,
            ),
        keyboardOptions = keyboardOptions,
        colors =
            OutlinedTextFieldDefaults.colors(
                focusedBorderColor = MaterialTheme.colorScheme.primary,
                unfocusedBorderColor = MaterialTheme.colorScheme.outline,
                disabledBorderColor = MaterialTheme.colorScheme.outlineVariant,
                focusedLabelColor = MaterialTheme.colorScheme.primary,
                unfocusedLabelColor = neutralColor,
                errorBorderColor = errorColor,
                errorLabelColor = errorColor,
                cursorColor = MaterialTheme.colorScheme.primary,
                focusedContainerColor = Color.Transparent,
                unfocusedContainerColor = Color.Transparent,
                errorContainerColor = Color.Transparent,
                disabledContainerColor = Color.Transparent,
            ),
    )
}
