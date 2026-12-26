package com.xyzterm.settings.terminal

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.material3.FilledTonalIconButton
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextField
import androidx.compose.material3.TextFieldDefaults
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.unit.dp
import com.xyzterm.components.ResetButton
import com.xyzterm.components.XyzIconTile
import com.xyzterm.components.compose.preferences.base.LocalIsExpandedScreen
import com.xyzterm.components.compose.preferences.base.PreferenceScaffold
import com.xyzterm.components.compose.utils.XyzShapes
import com.xyzterm.components.compose.utils.cardBorder
import com.xyzterm.resources.drawables
import com.xyzterm.resources.strings
import com.xyzterm.settings.DEFAULT_TERMINAL_EXTRA_KEYS
import com.xyzterm.settings.Preference
import com.xyzterm.settings.Settings
import com.xyzterm.utils.openUrl

@Composable
fun TerminalExtraKeys() {
    val context = LocalContext.current

    var text by remember { mutableStateOf(Settings.terminal_extra_keys) }

    // Live validation: surface a broken matrix while typing instead of only
    // showing the fallback toast after navigating back to the terminal.
    val jsonError = remember(text) { runCatching { org.json.JSONArray(text) }.exceptionOrNull() }

    fun save() {
        Settings.terminal_extra_keys = text
    }

    PreferenceScaffold(
        label = stringResource(strings.change_extra_keys),
        isExpandedScreen = LocalIsExpandedScreen.current,
        actions = {
            ResetButton {
                text = DEFAULT_TERMINAL_EXTRA_KEYS
                Preference.removeKey("terminal_extra_keys")
                save()
            }
        },
    ) { paddingValues ->
        Column(
            modifier = Modifier.fillMaxSize().padding(paddingValues).padding(horizontal = 16.dp, vertical = 8.dp),
            verticalArrangement = Arrangement.spacedBy(12.dp),
        ) {
            Surface(
                modifier = Modifier.fillMaxWidth(),
                shape = XyzShapes.Card,
                color = MaterialTheme.colorScheme.secondaryContainer,
                contentColor = MaterialTheme.colorScheme.onSecondaryContainer,
                border = cardBorder(),
            ) {
                Row(
                    modifier = Modifier.fillMaxWidth().padding(horizontal = 16.dp, vertical = 12.dp),
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(12.dp),
                ) {
                    XyzIconTile(
                        iconRes = drawables.keyboard,
                        contentDescription = null,
                        containerColor = MaterialTheme.colorScheme.secondary,
                        contentColor = MaterialTheme.colorScheme.onSecondary,
                    )
                    Text(
                        text = stringResource(strings.see_termux_extra_keys),
                        style = MaterialTheme.typography.bodyMedium,
                        modifier = Modifier.weight(1f),
                    )
                    FilledTonalIconButton(
                        onClick = { context.openUrl("https://wiki.termux.com/wiki/Touch_Keyboard#Extra_Keys_Row") },
                    ) {
                        Icon(
                            painter = painterResource(drawables.open_in_new),
                            contentDescription = stringResource(strings.open),
                            modifier = Modifier.size(20.dp),
                        )
                    }
                }
            }

            Surface(
                modifier = Modifier.fillMaxWidth().weight(1f),
                shape = XyzShapes.Card,
                color = MaterialTheme.colorScheme.surfaceContainer,
                border = cardBorder(),
            ) {
                TextField(
                    value = text,
                    onValueChange = {
                        text = it
                        Settings.terminal_extra_keys = it
                    },
                    isError = jsonError != null,
                    supportingText = {
                        if (jsonError != null) {
                            Text(stringResource(strings.invalid_terminal_extra_keys))
                        }
                    },
                    placeholder = { Text("[[\"ESC\",\"CTRL\",\"ALT\"],[\"HOME\",\"END\"]]") },
                    colors =
                        TextFieldDefaults.colors(
                            focusedContainerColor = Color.Transparent,
                            unfocusedContainerColor = Color.Transparent,
                            disabledContainerColor = Color.Transparent,
                            errorContainerColor = Color.Transparent,
                            focusedIndicatorColor = Color.Transparent,
                            unfocusedIndicatorColor = Color.Transparent,
                            errorIndicatorColor = Color.Transparent,
                        ),
                    modifier = Modifier.fillMaxSize().padding(8.dp),
                    textStyle = MaterialTheme.typography.bodyMedium.copy(fontFamily = FontFamily.Monospace),
                )
            }
        }
    }
}
