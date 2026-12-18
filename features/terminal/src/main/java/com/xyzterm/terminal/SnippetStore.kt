package com.xyzterm.terminal

import java.text.SimpleDateFormat
import java.util.Date
import java.util.Locale
import org.json.JSONArray
import org.json.JSONObject

/** A one-tap command shown as a chip above the keyboard. */
data class Snippet(val label: String, val command: String)

object SnippetStore {
    /**
     * Expands the insertion-time variables $CWD, $CLIP and $DATE. The values are single-quoted for the shell: a
     * clipboard or folder name containing `;`, `$(...)` or a newline is data, not more commands. There is no escape for
     * a literal marker; the commands are shell text where these tokens are far more useful than they are likely to
     * appear by accident.
     */
    fun expand(command: String, cwd: String?, clipboard: String?, date: Date = Date()): String {
        val stamp = SimpleDateFormat("yyyy-MM-dd HH:mm", Locale.US).format(date)
        return command
            .replace("\$CWD", shellQuote(cwd.orEmpty()))
            .replace("\$CLIP", shellQuote(clipboard.orEmpty()))
            .replace("\$DATE", shellQuote(stamp))
    }

    /** Single-quotes [value] for the shell: expanded text is data, never commands. */
    internal fun shellQuote(value: String): String = "'" + value.replace("'", "'\\''") + "'"

    fun decode(json: String): List<Snippet> = runCatching {
        val array = JSONArray(json)
        (0 until array.length()).mapNotNull { i ->
            val obj = array.optJSONObject(i) ?: return@mapNotNull null
            val label = obj.optString("label").trim()
            val command = obj.optString("command")
            if (label.isEmpty() || command.isEmpty()) null else Snippet(label, command)
        }
    }
        .getOrDefault(emptyList())

    fun encode(snippets: List<Snippet>): String {
        val array = JSONArray()
        snippets.forEach { snippet ->
            array.put(JSONObject().put("label", snippet.label).put("command", snippet.command))
        }
        return array.toString()
    }
}
