package com.xyzterm.commands

import android.view.KeyEvent
import com.xyzterm.resources.getString
import com.xyzterm.resources.strings
import com.xyzterm.settings.keybinds.KeyUtils
import com.xyzterm.utils.application
import java.io.File
import java.nio.file.Files
import java.nio.file.StandardCopyOption
import kotlinx.serialization.Serializable
import kotlinx.serialization.builtins.MapSerializer
import kotlinx.serialization.builtins.serializer
import kotlinx.serialization.json.Json

@Serializable
data class KeyCombination(
    val keyCode: Int,
    val ctrl: Boolean = false,
    val alt: Boolean = false,
    val shift: Boolean = false,
) {
    fun getDisplayName(): String {
        return buildString {
            if (ctrl) append("${strings.ctrl.getString()}-")
            if (shift) append("${strings.shift.getString()}-")
            if (alt) append("${strings.alt.getString()}-")

            append(KeyUtils.getShortDisplayName(keyCode))
        }
    }

    companion object {
        // Native Android KeyEvent
        fun fromEvent(event: KeyEvent): KeyCombination =
            KeyCombination(
                keyCode = event.keyCode,
                ctrl = event.isCtrlPressed,
                alt = event.isAltPressed,
                shift = event.isShiftPressed,
            )

        // Compose KeyEvent
        fun fromEvent(event: androidx.compose.ui.input.key.KeyEvent): KeyCombination = fromEvent(event.nativeKeyEvent)
    }
}

private val keybindingsJson = Json {
    ignoreUnknownKeys = true
    allowTrailingComma = true
}

private val keybindingsSerializer = MapSerializer(String.serializer(), KeyCombination.serializer())

internal fun parseKeybindings(content: String): Map<String, KeyCombination> = runCatching {
    keybindingsJson.decodeFromString(keybindingsSerializer, content)
}
    .getOrDefault(emptyMap())

internal fun encodeKeybindings(bindings: Map<String, KeyCombination>): String =
    keybindingsJson.encodeToString(keybindingsSerializer, bindings)

/** Merges command defaults with user overrides: a custom bind replaces its command's default and wins ties. */
internal fun mergeKeybindings(
    defaults: List<Pair<String, KeyCombination?>>,
    custom: Map<String, KeyCombination>,
): Map<KeyCombination, String> {
    val map = mutableMapOf<KeyCombination, String>()
    for ((commandId, defaultKey) in defaults) {
        if (commandId in custom) continue
        defaultKey?.let { map[it] = commandId }
    }
    // Custom binds go last so the user's key is never shadowed by another
    // command's default combination.
    custom.forEach { (commandId, keyCombination) -> map[keyCombination] = commandId }
    return map
}

object KeybindingsManager {
    private val lock = Any()

    @Volatile private var customKeybinds: Map<String, KeyCombination> = emptyMap()

    private var _keybindMap: Map<KeyCombination, String>? = null
    private val keybindMap: Map<KeyCombination, String>
        get() =
            synchronized(lock) {
                _keybindMap ?: buildKeybindMap().also { _keybindMap = it }
            }

    fun invalidate() {
        synchronized(lock) { _keybindMap = null }
    }

    fun saveKeybindings() {
        val snapshot = synchronized(lock) { customKeybinds }
        writeKeybindings(encodeKeybindings(snapshot))
    }

    /**
     * Atomically replaces the stored keybindings with [content] and reloads them. Returns false when the file could not
     * be written; the current binds stay loaded in that case.
     */
    fun replaceKeybindings(content: String): Boolean =
        try {
            writeKeybindings(content)
            loadKeybindings()
            true
        } catch (e: Exception) {
            false
        }

    private fun writeKeybindings(content: String) {
        val file = keybindingsFile()
        // Write beside the target and replace by rename so a crash mid-write
        // cannot leave a half-written keybindings file behind.
        val temp = Files.createTempFile(file.parentFile!!.toPath(), "keybindings-", ".tmp")
        try {
            Files.write(temp, content.toByteArray())
            Files.move(temp, file.toPath(), StandardCopyOption.REPLACE_EXISTING)
        } finally {
            Files.deleteIfExists(temp)
        }
    }

    fun loadKeybindings() {
        val file = keybindingsFile()
        if (!file.exists()) return

        val content = runCatching { file.readText() }.getOrNull() ?: return
        if (content.isEmpty()) return

        // A corrupt file is left untouched; bad binds must not break startup.
        val parsed = parseKeybindings(content)
        synchronized(lock) {
            customKeybinds = parsed
            _keybindMap = null
        }
    }

    fun conflictsWithExisting(keyCombination: KeyCombination, command: Command): Boolean {
        return keybindMap[keyCombination]?.let { it != command.id } ?: false
    }

    fun resetCustomKey(commandId: String) {
        synchronized(lock) {
            customKeybinds = customKeybinds - commandId
            _keybindMap = null
        }
        saveKeybindings()
    }

    fun resetAllKeys() {
        synchronized(lock) {
            customKeybinds = emptyMap()
            _keybindMap = null
        }
        saveKeybindings()
    }

    fun editCustomKey(commandId: String, keyCombination: KeyCombination) {
        synchronized(lock) {
            customKeybinds = customKeybinds + (commandId to keyCombination)
            _keybindMap = null
        }
        saveKeybindings()
    }

    private fun keybindingsFile(): File = application!!.filesDir.resolve("keybindings.json")

    private fun buildKeybindMap(): Map<KeyCombination, String> =
        mergeKeybindings(
            defaults = CommandProvider.commandList.map { it.id to it.defaultKeybinds },
            custom = customKeybinds,
        )

    fun getKeyCombinationForCommand(command: Command): KeyCombination? {
        return customKeybinds[command.id] ?: command.defaultKeybinds
    }

    /**
     * Resolves a pressed key combination to its bound command, if any. This is the runtime half of the keybindings
     * screen: without it, saved binds are persisted but nothing ever fires them.
     */
    fun findCommandForKey(keyCombination: KeyCombination): Command? {
        val commandId = keybindMap[keyCombination] ?: return null
        return CommandProvider.commandList.firstOrNull { it.id == commandId }
    }
}
