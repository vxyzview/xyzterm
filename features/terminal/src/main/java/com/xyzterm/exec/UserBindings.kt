package com.xyzterm.exec

import org.json.JSONArray
import org.json.JSONObject

/**
 * User-defined tawcroot bindings persisted in Settings ("custom_bindings").
 *
 * Each entry exposes a host folder inside the guest filesystem. Binds are read-write: tawcroot's read-only flag is
 * not exposed per binding, so the settings screen warns about this.
 */
object UserBindings {
    // decode() runs on every session spawn; the persisted string almost never changes between spawns,
    // so keep the last parse and only re-parse when the stored JSON actually changes.
    @Volatile private var cachedJson: String? = null

    @Volatile private var cachedResult: List<Binding> = emptyList()

    fun decode(json: String): List<Binding> {
        if (cachedJson == json) return cachedResult
        val result = decodeUncached(json)
        synchronized(this) {
            if (cachedJson != json) {
                // Result first, then its key: a reader that sees the new key is guaranteed to
                // see the matching result (two independent volatile writes have no such order).
                cachedResult = result
                cachedJson = json
            }
        }
        return result
    }

    private fun decodeUncached(json: String): List<Binding> = runCatching {
        val array = JSONArray(json)
        val seenGuests = mutableSetOf<String>()
        (0 until array.length()).mapNotNull { i ->
            val obj = array.optJSONObject(i) ?: return@mapNotNull null
            val outside = obj.optString("outside").trim()
            val inside = obj.optString("inside").trim().ifEmpty { null }

            // Shape check only: a host path that is currently missing
            // (storage unmounted, permission revoked) must survive the
            // roundtrip, otherwise saving the list would silently delete
            // it. attachTo() skips missing paths at launch time anyway.
            if (!isWellFormedHost(outside)) {
                return@mapNotNull null
            }
            if (inside != null && !isValidGuestPath(inside)) {
                return@mapNotNull null
            }
            val binding = Binding(outside, inside)
            // Two binds to one guest target would silently shadow each other.
            if (seenGuests.add(binding.inside ?: binding.outside)) binding else null
        }
    }
        .getOrDefault(emptyList())

    fun encode(bindings: List<Binding>): String {
        val array = JSONArray()
        bindings.forEach { binding ->
            val obj = JSONObject().put("outside", binding.outside)
            binding.inside?.let { obj.put("inside", it) }
            array.put(obj)
        }
        return array.toString()
    }

    fun isValid(outside: String, inside: String?): Boolean =
        isValidHostPath(outside) && (inside == null || isValidGuestPath(inside))

    /** Add-time validation: the host folder must exist and be a directory (tawcroot binds are directories). */
    fun isValidHostPath(path: String): Boolean = isWellFormedHost(path) && java.io.File(path).isDirectory

    fun isValidGuestPath(path: String): Boolean =
        isWellFormedHost(path) && path.trim('/').isNotEmpty() && path.split('/').none { it == ".." }

    // tawcroot splits "-b source:target[:ro]" on ':' and sandbox.sh reads newline-separated binds;
    // a path containing either would silently bind the wrong directory.
    internal fun isWellFormedHost(path: String): Boolean =
        path.startsWith("/") && path.length > 1 && ':' !in path && '\\' !in path && path.none { it.isISOControl() }
}
