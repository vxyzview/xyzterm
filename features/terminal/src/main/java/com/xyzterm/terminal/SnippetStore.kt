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
     * Expands the insertion-time variables $CWD, $CLIP and $DATE. There is no escape for a literal marker; the commands
     * are shell text where these tokens are far more useful than they are likely to appear by accident. Use
     * [isSafeToAutoRun] before executing the result in one tap: an expanded value can change what the shell parses.
     */
    fun expand(command: String, cwd: String?, clipboard: String?, date: Date = Date()): String {
        val stamp = SimpleDateFormat("yyyy-MM-dd HH:mm", Locale.US).format(date)
        // $DATE first: a clipboard that itself contains "$DATE" must not be
        // rewritten. Control characters are dropped from the substituted
        // values: an embedded newline would run a second command without Enter.
        return command
            .replace("\$DATE", stamp)
            .replace("\$CWD", withoutControls(cwd.orEmpty()))
            .replace("\$CLIP", withoutControls(clipboard.orEmpty()))
    }

    private fun withoutControls(value: String): String = value.filterNot { it.isISOControl() }

    /**
     * True when the expanded values contain nothing that could add or change shell syntax, so the snippet can run in
     * one tap. Conservative on purpose: anything else - a space, a quote, a shell character - only means the user
     * presses Enter.
     */
    fun isSafeToAutoRun(vararg values: String?): Boolean = values.all { value ->
        value.orEmpty().all { it.isLetterOrDigit() || it in "/._:@%+=,-" }
    }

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
