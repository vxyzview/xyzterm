package com.xyzterm.utils

import android.content.Context
import android.graphics.Typeface
import androidx.compose.ui.text.font.Font
import java.io.File

object FontCache {
    // Small LRU: every entry holds a parsed Typeface plus a Compose Font, so old
    // font picks must not accumulate for the life of the process.
    private const val MAX_CACHED_FONTS = 4

    private data class FontKey(val path: String, val isAsset: Boolean)

    // Written from the IO preload and read from the main thread; access order gives LRU eviction.
    private val cachedFonts =
        object : LinkedHashMap<FontKey, CachedFont>(MAX_CACHED_FONTS, 0.75f, true) {
            override fun removeEldestEntry(eldest: MutableMap.MutableEntry<FontKey, CachedFont>?): Boolean =
                size > MAX_CACHED_FONTS
        }

    data class CachedFont(val typeface: Typeface, val composeFont: Font)

    fun loadFont(context: Context, path: String, isAsset: Boolean) {
        val key = FontKey(path, isAsset)
        synchronized(cachedFonts) {
            if (cachedFonts.containsKey(key)) return
            val font = createFont(context, path, isAsset) ?: return
            cachedFonts[key] = font
        }
    }

    private fun createFont(context: Context, path: String, isAsset: Boolean): CachedFont? =
        runCatching {
            if (isAsset) {
                context.assets.open(path).close()
                val typeface = Typeface.createFromAsset(context.assets, path)
                val composeFont = Font(path, context.assets)
                CachedFont(typeface, composeFont)
            } else {
                val file = File(path)
                if (!file.exists()) {
                    return@runCatching null
                }
                val typeface = Typeface.createFromFile(file)
                val composeFont = Font(file)
                CachedFont(typeface, composeFont)
            }
        }
            .getOrNull()

    private fun getCachedFont(context: Context, path: String, isAsset: Boolean): CachedFont? {
        val key = FontKey(path, isAsset)
        synchronized(cachedFonts) {
            cachedFonts[key]?.let { return it }
            val font = createFont(context, path, isAsset) ?: return null
            cachedFonts[key] = font
            return font
        }
    }

    fun getTypeface(context: Context, path: String, isAsset: Boolean): Typeface? {
        return getCachedFont(context, path, isAsset)?.typeface
    }

    fun getFont(context: Context, path: String, isAsset: Boolean): Font? {
        return getCachedFont(context, path, isAsset)?.composeFont
    }

    /** Drop every cached entry for [path] so the next [getTypeface]/[getFont] re-reads it from disk. */
    fun invalidate(path: String) {
        synchronized(cachedFonts) { cachedFonts.keys.removeAll { it.path == path } }
    }
}
