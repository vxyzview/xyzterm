package com.xyzterm.terminal.blood

/** Process-wide terminal palette updated whenever the app theme changes. */
object TerminalColors {
    val COLOR_SCHEME: TerminalColorScheme = TerminalColorScheme()
}

/**
 * Validates and stores the app's terminal color properties.
 *
 * Supported keys match Termux's JSON/Properties format: `foreground`, `background`, `cursor` and `color0` through
 * `color255`.
 */
class TerminalColorScheme {
    private val values = LinkedHashMap<String, Int>()

    fun updateWith(properties: java.util.Properties) {
        val next = LinkedHashMap<String, Int>()
        for ((rawKey, rawValue) in properties) {
            val key = rawKey.toString()
            if (!isValidKey(key)) {
                throw IllegalArgumentException("Unsupported terminal color key: $key")
            }
            val value = rawValue.toString()
            next[key] = parseColor(value)
        }
        values.clear()
        values.putAll(next)
    }

    /** Returns the parsed ARGB value for [key], or null when it is not set. */
    fun get(key: String): Int? = values[key]

    fun getColor(key: String, fallback: Int): Int = values[key] ?: fallback

    fun toMap(): Map<String, Int> = values.toMap()

    companion object {
        private val COLOR_KEY = Regex("""color(0|[1-9][0-9]?|1[0-9]{2}|2[0-4][0-9]|25[0-5])""")

        internal fun isValidKey(key: String): Boolean =
            key == "foreground" || key == "background" || key == "cursor" || COLOR_KEY.matches(key)

        internal fun parseColor(value: String): Int {
            val hex = value.trim().removePrefix("#")
            require(hex.length == 6) { "Invalid terminal color: $value" }
            require(hex.all { it in '0'..'9' || it in 'a'..'f' || it in 'A'..'F' }) {
                "Invalid terminal color: $value"
            }
            return (0xFF000000L or hex.toLong(16)).toInt()
        }
    }
}
