package com.xyzterm.terminal

import android.content.ClipboardManager
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.SuggestionChip
import androidx.compose.material3.SuggestionChipDefaults
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.remember
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import com.xyzterm.components.compose.utils.XyzShapes
import com.xyzterm.settings.Settings

/**
 * One-tap command chips rendered between the terminal output and the extra-keys row. Tapping a chip writes the command
 * plus a newline into the active session.
 */
@Composable
fun SnippetsRow() {
    val context = LocalContext.current
    val snippets = remember(Settings.terminal_snippets) { SnippetStore.decode(Settings.terminal_snippets) }
    if (snippets.isEmpty()) return

    Row(
        modifier =
            Modifier.fillMaxWidth()
                .horizontalScroll(rememberScrollState())
                .padding(horizontal = 16.dp, vertical = 6.dp),
        horizontalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        snippets.forEach { snippet ->
            SuggestionChip(
                onClick = {
                    val view = terminalView.get() ?: return@SuggestionChip
                    val session = view.mTermSession ?: return@SuggestionChip
                    val cwd = TerminalLiveState.cwds[session]
                    val clipboard =
                        context
                            .getSystemService(ClipboardManager::class.java)
                            ?.primaryClip
                            ?.getItemAt(0)
                            ?.text
                            ?.toString()
                    val command = SnippetStore.expand(snippet.command, cwd, clipboard)
                    // One tap runs it: auto-enter only when the expanded values
                    // cannot change what the shell parses (otherwise the user
                    // reviews the line and presses Enter). A referenced value
                    // that is missing expands to nothing, which can turn
                    // "rm -rf $CWD/*" into "rm -rf /*": never auto-run then.
                    val enter = if (SnippetStore.canAutoRun(snippet.command, cwd, clipboard)) "\n" else ""
                    session.write(command + enter)
                    // Jump back to the live line so the effect is visible.
                    view.setTopRow(0)
                },
                label = {
                    Text(
                        text = snippet.label,
                        style = MaterialTheme.typography.labelLarge,
                        fontWeight = FontWeight.SemiBold,
                        maxLines = 1,
                    )
                },
                shape = XyzShapes.Pill,
                colors =
                    SuggestionChipDefaults.suggestionChipColors(
                        containerColor = MaterialTheme.colorScheme.secondaryContainer,
                        labelColor = MaterialTheme.colorScheme.onSecondaryContainer,
                    ),
                border =
                    SuggestionChipDefaults.suggestionChipBorder(
                        enabled = true,
                        borderColor = MaterialTheme.colorScheme.outlineVariant.copy(alpha = 0.4f),
                    ),
                contentPadding = PaddingValues(horizontal = 14.dp, vertical = 8.dp),
            )
        }
    }
}
