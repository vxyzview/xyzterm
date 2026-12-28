package com.xyzterm.terminal

import android.content.ClipboardManager
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.remember
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import com.xyzterm.components.compose.m3.XyzPressableSurface
import com.xyzterm.icons.XyzIcons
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
        modifier = Modifier.fillMaxWidth().horizontalScroll(rememberScrollState()),
        horizontalArrangement = Arrangement.spacedBy(6.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        snippets.forEach { snippet ->
            XyzPressableSurface(
                onClick = {
                    val view = terminalView.get() ?: return@XyzPressableSurface
                    val session = view.mTermSession ?: return@XyzPressableSurface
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
                modifier = Modifier.height(36.dp),
                shape = RoundedCornerShape(12.dp),
                pressedShape = RoundedCornerShape(8.dp),
                color = MaterialTheme.colorScheme.surfaceContainerHighest,
                contentColor = MaterialTheme.colorScheme.onSurface,
            ) {
                Row(
                    modifier = Modifier.padding(horizontal = 14.dp),
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(6.dp),
                ) {
                    Icon(
                        imageVector = XyzIcons.Bolt,
                        contentDescription = null,
                        tint = MaterialTheme.colorScheme.primary,
                        modifier = Modifier.size(14.dp),
                    )
                    Text(
                        text = snippet.label,
                        fontSize = 13.sp,
                        fontWeight = FontWeight.SemiBold,
                        maxLines = 1,
                    )
                }
            }
        }
    }
}
