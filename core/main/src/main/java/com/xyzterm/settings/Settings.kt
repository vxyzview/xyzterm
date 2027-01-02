package com.xyzterm.settings

import android.content.Context
import android.content.SharedPreferences
import androidx.appcompat.app.AppCompatDelegate
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.core.content.edit
import com.xyzterm.BuildConfig
import com.xyzterm.feature.FeatureRegistry
import com.xyzterm.utils.application
import java.util.concurrent.ConcurrentHashMap
import kotlin.properties.ReadWriteProperty
import kotlin.reflect.KClass
import kotlin.reflect.KProperty

// NOTE: USE snake_case FOR KEYS!
object Settings {
    var shown_disclaimer by CachedPreference("shown_disclaimer", false)
    // The optional permission step is offered once; "Not now" must not bring it back on every launch.
    var shown_permissions by CachedPreference("shown_permissions", false)
    // The success screen is shown once after the first rootfs install.
    var shown_success by CachedPreference("shown_success", false)
    var amoled by CachedPreference("amoled", false)
    var check_for_update by CachedPreference("check_update", false)
    var is_app_font_asset by CachedPreference("is_app_font_asset", false)
    var is_terminal_font_asset by CachedPreference("is_terminal_font_asset", false)
    var ignore_storage_permission by CachedPreference("ignore_storage_permission", false)
    private var _anr_watchdog by CachedPreference("anr", BuildConfig.DEBUG)
    var anr_watchdog: Boolean
        get() = FeatureRegistry.isEnabled("debug_mode") && _anr_watchdog
        set(value) {
            _anr_watchdog = value
        }

    private var _strict_mode by CachedPreference("strict_mode", BuildConfig.DEBUG)
    var strict_mode: Boolean
        get() = FeatureRegistry.isEnabled("debug_mode") && _strict_mode
        set(value) {
            _strict_mode = value
        }

    var expose_home_dir by CachedPreference("expose_home_dir", false)

    private var _verbose_error by CachedPreference("verbose_error", BuildConfig.DEBUG)
    var verbose_error: Boolean
        get() = FeatureRegistry.isEnabled("debug_mode") && _verbose_error
        set(value) {
            _verbose_error = value
        }

    var terminate_sessions_on_exit by CachedPreference("terminate_sessions_on_exit", false)
    var command_finished_notifications by CachedPreference("command_finished_notifications", false)
    var auto_backup by CachedPreference("auto_backup", false)
    var auto_backup_interval_hours by CachedPreference("auto_backup_interval_hours", 6)
    var auto_backup_keep by CachedPreference("auto_backup_keep", 3)
    var backup_tree_uri by CachedPreference("backup_tree_uri", "")
    var backup_mode by CachedPreference("backup_mode", "full")
    // Survives an LMK kill even if it happens milliseconds after the tap.
    var wake_lock_active by CachedPreference("wake_lock_active", false, commitImmediately = true)
    var donated by CachedPreference("donated", false)
    var ssh_profiles by CachedPreference("ssh_profiles", "[]")
    var bell_vibration by CachedPreference("bell_vibration", true)
    var custom_bindings by CachedPreference("custom_bindings", "[]")
    private var _desktop_mode by CachedPreference("desktop_mode", false)
    var desktop_mode: Boolean
        get() = FeatureRegistry.isEnabled("debug_mode") && _desktop_mode
        set(value) {
            _desktop_mode = value
        }

    private var _theme_flipper by CachedPreference("theme_flipper", false)
    var theme_flipper: Boolean
        get() = FeatureRegistry.isEnabled("debug_mode") && _theme_flipper
        set(value) {
            _theme_flipper = value
        }

    var fullscreen by CachedPreference("fullscreen", false)
    var smart_toolbar by CachedPreference("smart_toolbar", false)
    var confirm_exit by CachedPreference("confirm_exit", true)
    var terminal_keep_screen_on by CachedPreference("terminal_keep_screen_on", true)
    var terminal_show_extra_keys by CachedPreference("terminal_show_extra_keys", true)
    var terminal_clipboard_keybindings by CachedPreference("terminal_clipboard_keybindings", true)
    var terminal_snippets by CachedPreference("terminal_snippets", "[]")
    var restore_all_sessions by CachedPreference("restore_all_sessions", false)
    var last_backup_light by CachedPreference("last_backup_light", false)

    private var _enable_logcat by CachedPreference("enable_logcat", false)
    var enable_logcat: Boolean
        get() = FeatureRegistry.isEnabled("debug_mode") && _enable_logcat
        set(value) {
            _enable_logcat = value
        }

    // Int settings
    var gamepad_input by CachedPreference("gamepad_input", true)

    var theme_mode by
        CachedPreference(
            "default_night_mode",
            AppCompatDelegate.MODE_NIGHT_FOLLOW_SYSTEM,
        )
    var terminal_font_size by CachedPreference("terminal_font_size", 13)
    // 2000 rows matches Termux's default and keeps each live session's
    // transcript (text + style cells per row) a fraction of the 5000-row cost.
    var terminal_scrollback_buffer by CachedPreference("terminal_scrollback_buffer", 2000)

    // String settings
    var theme by CachedPreference("theme", "omcolor")
    var app_font_path by CachedPreference("app_font_path", "")
    var terminal_font_path by CachedPreference("terminal_font_path", "")
    var terminal_cursor_style by CachedPreference("terminal_cursor_style", "block")
    var default_shell by CachedPreference("default_shell", "bash")
    var terminal_extra_keys by CachedPreference("terminal_extra_keys", DEFAULT_TERMINAL_EXTRA_KEYS)
    var current_lang: String by
        CachedPreference("current_lang", application!!.resources.configuration.locales[0].toLanguageTag())

    // Long settings
    var last_version_code by CachedPreference("last_version_code", -1L)
    var last_backup_at by CachedPreference("last_backup_at", -1L)
    var last_backup_error by CachedPreference("last_backup_error", "")
}

object Preference {
    private var sharedPreferences: SharedPreferences =
        application!!.getSharedPreferences("Settings", Context.MODE_PRIVATE)

    /**
     * Key -> value type for every declared setting. Built from the delegates that [Settings] registers while it
     * initialises, so it needs no kotlin-reflect (a ~3 MB dependency with slow first use).
     */
    val preferenceTypes: Map<String, KClass<*>> by lazy {
        // Touching Settings guarantees every CachedPreference delegate has registered itself.
        Settings.shown_disclaimer
        delegateRegistry.mapValues { (_, delegate) -> delegate.defaultValue!!::class }
    }

    // Registry mapping preference keys to their CachedPreference delegates so that
    // external Preference.setXxx() calls can propagate updates into the MutableState.
    private val delegateRegistry = ConcurrentHashMap<String, CachedPreference<*>>()

    internal fun registerDelegate(key: String, delegate: CachedPreference<*>) {
        delegateRegistry[key] = delegate
    }

    @Suppress("UNCHECKED_CAST")
    private fun <T> notifyDelegate(key: String, value: T) {
        (delegateRegistry[key] as? CachedPreference<T>)?.applyStateValue(value)
    }

    private val stringCache = ConcurrentHashMap<String, String>()
    private val boolCache = ConcurrentHashMap<String, Boolean>()
    private val intCache = ConcurrentHashMap<String, Int>()
    private val longCache = ConcurrentHashMap<String, Long>()
    private val floatCache = ConcurrentHashMap<String, Float>()

    fun getAll(): Map<String, Any?> {
        return sharedPreferences.all
    }

    fun put(key: String, value: Any) {
        when (value) {
            is String -> setString(key, value)
            is Boolean -> setBoolean(key, value)
            is Int -> setInt(key, value)
            is Long -> setLong(key, value)
            is Float -> setFloat(key, value)
            else -> throw IllegalArgumentException("Unsupported preference type")
        }
    }

    fun clearData() {
        sharedPreferences.edit(commit = true) { clear() }
        clearCaches()
        // Snap every registered delegate back to its default so open screens
        // stop showing pre-clear values until the process restarts.
        delegateRegistry.values.forEach { it.resetToDefault() }
    }

    fun clearCaches() {
        stringCache.clear()
        boolCache.clear()
        intCache.clear()
        longCache.clear()
        floatCache.clear()
    }

    fun removeKey(key: String) {
        if (sharedPreferences.contains(key).not()) {
            return
        }

        sharedPreferences.edit { remove(key) }
        clearKeyFromCache(key)
    }

    private fun clearKeyFromCache(key: String) {
        stringCache.remove(key)
        boolCache.remove(key)
        intCache.remove(key)
        longCache.remove(key)
        floatCache.remove(key)
    }

    fun getBoolean(key: String, default: Boolean): Boolean {
        return boolCache[key]
            ?: run {
                val value =
                    try {
                        sharedPreferences.getBoolean(key, default)
                    } catch (e: Exception) {
                        e.printStackTrace()
                        setBoolean(key, default)
                        default
                    }
                boolCache[key] = value
                value
            }
    }

    fun setBoolean(key: String, value: Boolean, commit: Boolean = false) {
        notifyDelegate(key, value)
        boolCache[key] = value
        runCatching {
            sharedPreferences.edit(commit = commit) {
                putBoolean(
                    key,
                    value,
                )
            }
        }
            .onFailure { it.printStackTrace() }
    }

    fun getString(key: String, default: String): String {
        return stringCache[key]
            ?: run {
                val value =
                    try {
                        sharedPreferences.getString(key, default) ?: default
                    } catch (e: Exception) {
                        e.printStackTrace()
                        setString(key, default)
                        default
                    }
                stringCache[key] = value
                value
            }
    }

    fun setString(key: String, value: String?) {
        notifyDelegate(key, value)
        // ConcurrentHashMap rejects null; a null write removes the pref, so drop the cached copy too.
        if (value != null) stringCache[key] = value else stringCache.remove(key)
        runCatching {
            sharedPreferences.edit {
                putString(
                    key,
                    value,
                )
            }
        }
            .onFailure { it.printStackTrace() }
    }

    fun getInt(key: String, default: Int): Int {
        return intCache[key]
            ?: run {
                val value =
                    try {
                        sharedPreferences.getInt(key, default)
                    } catch (e: Exception) {
                        e.printStackTrace()
                        setInt(key, default)
                        default
                    }
                intCache[key] = value
                value
            }
    }

    fun setInt(key: String, value: Int) {
        notifyDelegate(key, value)
        intCache[key] = value
        runCatching {
            sharedPreferences.edit {
                putInt(
                    key,
                    value,
                )
            }
        }
            .onFailure { it.printStackTrace() }
    }

    fun getLong(key: String, default: Long): Long {
        return longCache[key]
            ?: run {
                val value =
                    try {
                        sharedPreferences.getLong(key, default)
                    } catch (e: Exception) {
                        e.printStackTrace()
                        setLong(key, default)
                        default
                    }
                longCache[key] = value
                value
            }
    }

    fun setLong(key: String, value: Long) {
        notifyDelegate(key, value)
        longCache[key] = value
        runCatching {
            sharedPreferences.edit {
                putLong(
                    key,
                    value,
                )
            }
        }
            .onFailure { it.printStackTrace() }
    }

    fun getFloat(key: String, default: Float): Float {
        return floatCache[key]
            ?: run {
                val value =
                    try {
                        sharedPreferences.getFloat(key, default)
                    } catch (e: Exception) {
                        e.printStackTrace()
                        setFloat(key, default)
                        default
                    }
                floatCache[key] = value
                value
            }
    }

    fun setFloat(key: String, value: Float) {
        notifyDelegate(key, value)
        floatCache[key] = value
        runCatching {
            sharedPreferences.edit {
                putFloat(
                    key,
                    value,
                )
            }
        }
            .onFailure { it.printStackTrace() }
    }
}

@Suppress("UNCHECKED_CAST")
open class CachedPreference<T>(
    val key: String,
    val defaultValue: T,
    private val commitImmediately: Boolean = false,
) : ReadWriteProperty<Any?, T> {
    private var state by mutableStateOf(loadInitialValue())

    init {
        Preference.registerDelegate(key, this)
    }

    private fun loadInitialValue(): T {
        return when (defaultValue) {
            is Boolean -> Preference.getBoolean(key, defaultValue) as T
            is String -> Preference.getString(key, defaultValue) as T
            is Int -> Preference.getInt(key, defaultValue) as T
            is Long -> Preference.getLong(key, defaultValue) as T
            is Float -> Preference.getFloat(key, defaultValue) as T
            else -> throw IllegalArgumentException("Unsupported preference type")
        }
    }

    override fun getValue(thisRef: Any?, property: KProperty<*>): T = state

    override fun setValue(thisRef: Any?, property: KProperty<*>, value: T) {
        when (value) {
            is Boolean -> Preference.setBoolean(key, value, commitImmediately)
            is String -> Preference.setString(key, value)
            is Int -> Preference.setInt(key, value)
            is Long -> Preference.setLong(key, value)
            is Float -> Preference.setFloat(key, value)
            else -> throw IllegalArgumentException("Unsupported preference type")
        }
    }

    internal fun applyStateValue(value: T) {
        state = value
    }

    internal fun resetToDefault() {
        state = defaultValue
    }
}

const val DEFAULT_TERMINAL_EXTRA_KEYS =
    "[\n  [\n    \"ESC\",\n    {\n      \"key\": \"/\",\n      \"popup\": \"\\\\\"\n    },\n    {\n      \"key\": \"-\",\n      \"popup\": \"|\"\n    },\n    \"HOME\",\n    \"UP\",\n    \"END\",\n    \"PGUP\"\n  ],\n  [\n    \"TAB\",\n    \"CTRL\",\n    \"ALT\",\n    \"LEFT\",\n    \"DOWN\",\n    \"RIGHT\",\n    \"PGDN\"\n  ]\n]"
