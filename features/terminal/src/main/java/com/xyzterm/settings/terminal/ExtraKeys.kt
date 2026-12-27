package com.xyzterm.settings.terminal

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.foundation.text.input.TextFieldLineLimits
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import com.xyzterm.components.compose.m3.XyzIconButton
import com.xyzterm.components.compose.m3.XyzIconTile
import com.xyzterm.components.compose.m3.rememberSyncedTextFieldState
import com.xyzterm.components.compose.m3.sectionHeading
import com.xyzterm.icons.XyzIcons
import com.xyzterm.resources.strings
import com.xyzterm.settings.DEFAULT_TERMINAL_EXTRA_KEYS
import com.xyzterm.settings.Preference
import com.xyzterm.settings.Settings
import com.xyzterm.utils.openUrl
import org.json.JSONArray
import org.json.JSONObject

@Composable
fun TerminalExtraKeys() {
    val context = LocalContext.current

    var text by remember { mutableStateOf(Settings.terminal_extra_keys) }

    // Live validation: surface a broken matrix while typing instead of only
    // showing the fallback toast after navigating back to the terminal.
    val jsonError = remember(text) { runCatching { JSONArray(text) }.exceptionOrNull() }

    fun save() {
        Settings.terminal_extra_keys = text
    }

    val state =
        rememberSyncedTextFieldState(text) {
            text = it
            Settings.terminal_extra_keys = it
        }

    com.xyzterm.components.compose.preferences.base.PreferenceScaffold(
        label = stringResource(strings.change_extra_keys),
        isExpandedScreen = com.xyzterm.components.compose.preferences.base.LocalIsExpandedScreen.current,
        actions = {
            XyzIconButton(
                icon = XyzIcons.Refresh,
                contentDescription = stringResource(strings.reset_all),
                onClick = {
                    text = DEFAULT_TERMINAL_EXTRA_KEYS
                    Preference.removeKey("terminal_extra_keys")
                    save()
                },
            )
        },
    ) { paddingValues ->
        Column(modifier = Modifier.fillMaxSize().padding(paddingValues).verticalScroll(rememberScrollState())) {
            // Format info row with a link to the Termux docs.
            Surface(
                modifier = Modifier.fillMaxWidth().padding(horizontal = 12.dp),
                shape = androidx.compose.foundation.shape.RoundedCornerShape(24.dp),
                color = MaterialTheme.colorScheme.surfaceContainer,
            ) {
                Row(
                    modifier = Modifier.fillMaxWidth().padding(start = 16.dp, top = 14.dp, bottom = 14.dp, end = 4.dp),
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(16.dp),
                ) {
                    XyzIconTile(
                        icon = XyzIcons.Info,
                        size = 40.dp,
                        iconSize = 20.dp,
                        containerColor = MaterialTheme.colorScheme.tertiaryContainer,
                        contentColor = MaterialTheme.colorScheme.onTertiaryContainer,
                    )
                    Text(
                        text = stringResource(strings.see_termux_extra_keys),
                        fontSize = 17.sp,
                        lineHeight = 22.sp,
                        fontWeight = FontWeight.SemiBold,
                        color = MaterialTheme.colorScheme.onSurface,
                        modifier = Modifier.weight(1f),
                    )
                    Surface(
                        onClick = {
                            context.openUrl("https://wiki.termux.com/wiki/Touch_Keyboard#Extra_Keys_Row")
                        },
                        modifier = Modifier.size(40.dp),
                        shape = androidx.compose.foundation.shape.CircleShape,
                        color = Color.Transparent,
                        contentColor = MaterialTheme.colorScheme.primary,
                    ) {
                        Box(contentAlignment = Alignment.Center) {
                            Icon(
                                imageVector = XyzIcons.Link,
                                contentDescription = stringResource(strings.open),
                                modifier = Modifier.size(22.dp),
                            )
                        }
                    }
                }
            }

            // JSON editor card
            val borderColor =
                if (jsonError != null) {
                    MaterialTheme.colorScheme.error
                } else {
                    MaterialTheme.colorScheme.primary
                }
            val editorShape = androidx.compose.foundation.shape.RoundedCornerShape(28.dp)
            Column(
                modifier =
                    Modifier.fillMaxWidth()
                        .padding(start = 12.dp, end = 12.dp, top = 12.dp)
                        .clip(editorShape)
                        .background(MaterialTheme.colorScheme.surfaceContainerLowest)
                        .border(2.dp, borderColor, editorShape)
                        .padding(16.dp),
            ) {
                Text(
                    text = stringResource(strings.extra_keys),
                    fontSize = 12.sp,
                    lineHeight = 16.sp,
                    fontWeight = FontWeight.Bold,
                    color = borderColor,
                )
                Spacer(modifier = Modifier.height(8.dp))
                BasicTextField(
                    state = state,
                    textStyle =
                        MaterialTheme.typography.bodyMedium.copy(
                            fontFamily = FontFamily.Monospace,
                            fontSize = 13.sp,
                            lineHeight = 20.sp,
                            color = MaterialTheme.colorScheme.onSurface,
                        ),
                    cursorBrush = SolidColor(MaterialTheme.colorScheme.primary),
                    lineLimits = TextFieldLineLimits.MultiLine(minHeightInLines = 10, maxHeightInLines = 16),
                    modifier = Modifier.fillMaxWidth().heightIn(min = 240.dp),
                )
                if (jsonError != null) {
                    Text(
                        text = stringResource(strings.invalid_terminal_extra_keys),
                        fontSize = 12.sp,
                        lineHeight = 16.sp,
                        color = MaterialTheme.colorScheme.error,
                        modifier = Modifier.padding(top = 8.dp),
                    )
                }
            }

            Text(
                text = stringResource(strings.preview),
                style = MaterialTheme.typography.sectionHeading,
                color = MaterialTheme.colorScheme.primary,
                modifier = Modifier.padding(start = 28.dp, end = 28.dp, top = 18.dp, bottom = 8.dp),
            )

            Surface(
                modifier = Modifier.fillMaxWidth().padding(horizontal = 12.dp),
                shape = androidx.compose.foundation.shape.RoundedCornerShape(24.dp),
                color = MaterialTheme.colorScheme.surfaceContainer,
            ) {
                ExtraKeysPreview(matrix = remember(text) { parsePreviewMatrix(text) })
            }
        }
    }
}

private fun parsePreviewMatrix(text: String): List<List<Pair<String, String?>>> = runCatching {
    val array = JSONArray(text)
    (0 until array.length()).map { rowIndex ->
        val row = array.optJSONArray(rowIndex) ?: JSONArray()
        (0 until row.length()).map { colIndex ->
            when (val entry = row.opt(colIndex)) {
                is JSONObject ->
                    (entry.optString("key").ifBlank { entry.optString("macro") }) to
                        entry.optString("popup").takeIf { it.isNotBlank() }
                else -> entry.toString() to null
            }
        }
    }
}
    .getOrDefault(emptyList())

@Composable
private fun ExtraKeysPreview(matrix: List<List<Pair<String, String?>>>) {
    Column(
        modifier = Modifier.fillMaxWidth().padding(horizontal = 8.dp, vertical = 10.dp),
        verticalArrangement = Arrangement.spacedBy(5.dp),
    ) {
        matrix.forEach { row ->
            if (row.isEmpty()) return@forEach
            Row(
                modifier = Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.spacedBy(5.dp),
            ) {
                row.forEach { (key, popup) ->
                    PreviewKey(
                        key = key,
                        popup = popup,
                        modifier = Modifier.weight(1f),
                    )
                }
            }
        }
    }
}

@Composable
private fun PreviewKey(
    key: String,
    popup: String?,
    modifier: Modifier = Modifier,
) {
    val normalized = key.uppercase()
    val arrowIcon =
        when (normalized) {
            "UP" -> XyzIcons.ArrowUp
            "DOWN" -> XyzIcons.ArrowDown
            "LEFT" -> XyzIcons.ArrowLeft
            "RIGHT" -> XyzIcons.ArrowRight
            else -> null
        }
    val special = normalized in listOf("ESC", "TAB", "CTRL", "ALT", "SHIFT", "FN", "ENTER", "ENTER".lowercase())
    val background =
        when {
            arrowIcon != null -> MaterialTheme.colorScheme.surfaceContainerHighest
            special -> MaterialTheme.colorScheme.secondaryContainer
            else -> MaterialTheme.colorScheme.surfaceContainerHigh
        }
    val foreground =
        when {
            arrowIcon != null -> MaterialTheme.colorScheme.primary
            special -> MaterialTheme.colorScheme.onSecondaryContainer
            else -> MaterialTheme.colorScheme.onSurface
        }
    Surface(
        modifier = modifier.height(48.dp),
        shape = androidx.compose.foundation.shape.RoundedCornerShape(if (arrowIcon != null) 24.dp else 14.dp),
        color = background,
        contentColor = foreground,
    ) {
        Box(contentAlignment = Alignment.Center) {
            if (arrowIcon != null) {
                Icon(
                    imageVector = arrowIcon,
                    contentDescription = key,
                    modifier = Modifier.size(20.dp),
                )
            } else {
                Column(horizontalAlignment = Alignment.CenterHorizontally) {
                    Text(
                        text = key,
                        fontSize = if (key == "/" || key == "-") 18.sp else 12.sp,
                        fontWeight = FontWeight.Bold,
                        color = foreground,
                    )
                    if (popup != null) {
                        Text(
                            text = popup,
                            fontSize = 10.sp,
                            lineHeight = 10.sp,
                            color = MaterialTheme.colorScheme.onSurfaceVariant,
                        )
                    }
                }
            }
        }
    }
}
