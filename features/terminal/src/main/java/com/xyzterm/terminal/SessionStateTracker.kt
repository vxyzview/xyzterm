package com.xyzterm.terminal

import androidx.compose.runtime.mutableStateListOf
import androidx.compose.runtime.mutableStateMapOf
import androidx.compose.runtime.snapshots.SnapshotStateList

/** UI-visible state of one terminal session. */
enum class SessionState {
    LIVE,
    STARTING,
    DORMANT,
    FAILED,
}

/**
 * Pure Compose-state holder for the session list plus its transient starting/failed markers. Kept independent from
 * [SessionService] so the restore/activate/rename/close transitions can be unit-tested without Android.
 */
internal class SessionStateTracker {
    val sessionList: SnapshotStateList<String> = mutableStateListOf()
    private val starting = mutableStateMapOf<String, Unit>()
    private val failed = mutableStateMapOf<String, String>()

    fun ensureListed(id: String) {
        if (id !in sessionList) sessionList.add(id)
    }

    fun markStarting(id: String) {
        failed.remove(id)
        starting[id] = Unit
    }

    fun clearStarting(id: String) {
        starting.remove(id)
    }

    fun markFailed(id: String, message: String) {
        starting.remove(id)
        failed[id] = message
    }

    fun markLive(id: String) {
        ensureListed(id)
        starting.remove(id)
        failed.remove(id)
    }

    fun clear(id: String) {
        starting.remove(id)
        failed.remove(id)
    }

    fun remove(id: String) {
        sessionList.remove(id)
        clear(id)
    }

    fun state(id: String, isLive: Boolean): SessionState =
        when {
            isLive -> SessionState.LIVE
            starting.containsKey(id) -> SessionState.STARTING
            failed.containsKey(id) -> SessionState.FAILED
            else -> SessionState.DORMANT
        }

    fun error(id: String): String? = failed[id]

    fun hasStarting(): Boolean = starting.isNotEmpty()

    fun rename(oldId: String, newId: String) {
        val index = sessionList.indexOf(oldId)
        if (index != -1) {
            sessionList[index] = newId
        }
        if (starting.containsKey(oldId)) {
            starting.remove(oldId)
            starting[newId] = Unit
        }
        failed.remove(oldId)?.let { failed[newId] = it }
    }

    fun clearTransient() {
        starting.clear()
        failed.clear()
    }
}
