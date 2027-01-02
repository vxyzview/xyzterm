package com.xyzterm.terminal

import android.annotation.SuppressLint
import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.app.Service
import android.content.Intent
import android.os.Binder
import android.os.Handler
import android.os.IBinder
import android.os.Looper
import android.os.PowerManager
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.runtime.snapshots.SnapshotStateList
import androidx.core.app.NotificationCompat
import androidx.lifecycle.lifecycleScope
import com.xyzterm.activities.terminal.Terminal
import com.xyzterm.events.AppEvent
import com.xyzterm.events.EventSubscription
import com.xyzterm.events.Events
import com.xyzterm.resources.drawables
import com.xyzterm.resources.getQuantityString
import com.xyzterm.resources.getString
import com.xyzterm.resources.plurals
import com.xyzterm.resources.strings
import com.xyzterm.settings.Preference
import com.xyzterm.settings.Settings
import com.xyzterm.terminal.blood.TerminalSession
import com.xyzterm.terminal.blood.TerminalSessionClient
import com.xyzterm.utils.XyzNotifications
import java.lang.ref.WeakReference
import java.util.concurrent.ConcurrentHashMap
import kotlin.coroutines.resume
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.DelicateCoroutinesApi
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.async
import kotlinx.coroutines.awaitAll
import kotlinx.coroutines.cancel
import kotlinx.coroutines.launch
import kotlinx.coroutines.suspendCancellableCoroutine
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.Semaphore
import kotlinx.coroutines.sync.withLock
import kotlinx.coroutines.sync.withPermit
import kotlinx.coroutines.withContext
import org.json.JSONObject

class SessionService : Service() {
    // Read from terminal reader threads (sessionIdFor) and
    // written on Main; a plain HashMap is not safe under that.
    private val sessions = ConcurrentHashMap<SessionId, TerminalSession>()
    private val sessionWorkDirs = ConcurrentHashMap<SessionId, SessionPwd>()
    // Saved shells that are listed but not spawned until the user selects them.
    private val dormantSessions = ConcurrentHashMap<SessionId, SessionPwd>()
    // Parsed saved-session map, invalidated whenever its raw preference changes.
    private var savedSessionsCacheRaw: String? = null
    private var savedSessionsCache: Map<SessionId, SessionPwd> = emptyMap()
    // UI-observable transient states: a shell being spawned and the last spawn error.
    private val sessionTracker = SessionStateTracker()
    // Serializes the check-then-create window so two deep links cannot spawn one id twice.
    private val sessionCreationMutex = Mutex()
    val sessionList: SnapshotStateList<String>
        get() = sessionTracker.sessionList

    var currentSession = mutableStateOf("main")

    // Written on Main, read from backup threads (hasActiveWork).
    var restorePending by mutableStateOf(false)
    // Bumped whenever sessions start, stop or are removed, so screens that call
    // hasActiveWork() observe the change.
    private var sessionStateVersion by mutableIntStateOf(0)

    fun notifySessionStateChanged() {
        sessionStateVersion++
    }

    // The active shell is usable before the remaining saved shells finish building.
    private var activePublished = false
    private val restoreCallbacks = mutableListOf<() -> Unit>()
    private val restoreScope = CoroutineScope(SupervisorJob() + Dispatchers.IO)
    private var restoreJob: Job? = null
    private var daemonRunning = false
    @Volatile private var closingForBackup = false

    inner class SessionBinder : Binder() {
        fun getService(): SessionService {
            return this@SessionService
        }

        suspend fun createSession(
            id: SessionId,
            client: TerminalSessionClient,
            activity: Terminal,
            cwd: String? = null,
        ): SessionInfo = sessionCreationMutex.withLock { createSessionLocked(id, client, activity, cwd) }

        /** Allocates the next free numbered name and creates it under the same lock as [createSession]. */
        suspend fun createNumberedSession(
            client: TerminalSessionClient,
            activity: Terminal,
        ): SessionInfo = sessionCreationMutex.withLock {
            val existing = sessionList.toSet()
            val base = strings.default_session_numbered.getString()
            var index = 1
            var name = base.format(index)
            while (name in existing) {
                index++
                val formatted = base.format(index)
                // A translation without the placeholder never changes: number
                // it here so the loop always makes progress.
                name = if (formatted == base.format(index - 1)) "$base $index" else formatted
            }
            createSessionLocked(name, client, activity, null)
        }

        private suspend fun createSessionLocked(
            id: SessionId,
            client: TerminalSessionClient,
            activity: Terminal,
            cwd: String?,
        ): SessionInfo {
            // Deep-link and in-app callers can both ask for the same id; reuse a
            // session that was already published instead of spawning a second
            // shell. The maps are only touched on Main.
            val existing =
                withContext(Dispatchers.Main.immediate) {
                    sessions[id]?.also { session ->
                        if (!session.isRunning) {
                            // A finished shell stays listed until the user closes it:
                            // drop it so this id gets a live session again instead of a corpse.
                            sessions.remove(id)
                            sessionWorkDirs.remove(id)
                            sessionTracker.remove(id)
                            notifySessionStateChanged()
                        }
                    }
                }
            if (existing != null && existing.isRunning) {
                return SessionInfo(id, sessionWorkDirs[id].orEmpty(), existing)
            }
            // No SessionInfo can be returned for an unusable id — fail before
            // creating a directory or shell for it.
            if (id.isBlank()) throw IllegalArgumentException("Session id must not be blank")

            // A dormant session keeps its cwd across a lazy restore, and a session
            // closed for a backup can still be resumed at its saved cwd.
            val resumeCwd = cwd ?: dormantSessions.remove(id) ?: savedSessions()[id]
            withContext(Dispatchers.Main.immediate) {
                sessionTracker.markStarting(id)
            }
            try {
                if (closingForBackup) {
                    throw IllegalStateException(strings.sessions_closing.getString())
                }
                val info =
                    MkSession.createSession(activity, client, id, resumeCwd).let {
                        val (session, pwd) = it
                        val published =
                            withContext(Dispatchers.Main.immediate) {
                                if (closingForBackup) {
                                    session.finishIfRunning()
                                    false
                                } else {
                                    sessions[id] = session
                                    sessionWorkDirs[id] = pwd
                                    sessionTracker.markLive(id)
                                    saveSession(id, pwd)
                                    updateNotification()
                                    notifySessionStateChanged()
                                    true
                                }
                            }
                        if (!published) {
                            throw IllegalStateException(strings.sessions_closing.getString())
                        }
                        SessionInfo(id, pwd, session)
                    }
                return info
            } catch (e: CancellationException) {
                throw e
            } catch (e: Exception) {
                withContext(Dispatchers.Main.immediate) {
                    sessionTracker.markFailed(
                        id,
                        e.message?.takeIf { it.isNotBlank() } ?: strings.error.getString(),
                    )
                    notifySessionStateChanged()
                }
                throw e
            } finally {
                withContext(Dispatchers.Main.immediate) {
                    sessionTracker.clearStarting(id)
                    notifySessionStateChanged()
                }
            }
        }

        fun getSession(id: SessionId): TerminalSession? {
            return sessions[id]
        }

        fun getSessionInfoByPwd(pwd: SessionPwd): SessionInfo? {
            return sessionWorkDirs.keys
                .find { sessionWorkDirs[it] == pwd }
                ?.let { SessionInfo(it, sessionWorkDirs[it]!!, sessions[it]!!) }
        }

        fun restoreSessions(activity: Terminal) {
            if (sessions.isNotEmpty() || restorePending) return
            val saved = savedSessions()
            if (saved.isEmpty()) return
            closingForBackup = false

            // Spawn the saved shells off the main thread — xyzroot startup takes
            // hundreds of ms per session, and doing it synchronously froze the
            // first frames of cold start. The terminal view defers attaching
            // until the current session is published below.
            restorePending = true
            restoreJob = restoreScope.launch {
                var activePublishedLocally = false
                try {
                    // Spawn at most two saved shells at a time. xyzroot startup is
                    // expensive and N parallel processes on a low-end device can
                    // jank or OOM; two keeps cold start quick without spiking.
                    val gate = Semaphore(2)
                    val activeId = Preference.getString(ACTIVE_SESSION_KEY, "")
                    val ordered = saved.entries.sortedByDescending { it.key == activeId }

                    suspend fun build(id: String, pwd: String): Pair<String, Pair<TerminalSession, String>>? {
                        withContext(Dispatchers.Main.immediate) {
                            sessionTracker.markStarting(id)
                        }
                        return gate.withPermit {
                            try {
                                id to
                                    MkSession.createSession(
                                        activity,
                                        TerminalBackEnd(),
                                        id,
                                        pwd,
                                        consumePendingCommand = false,
                                    )
                            } catch (e: CancellationException) {
                                throw e
                            } catch (e: Exception) {
                                withContext(Dispatchers.Main.immediate) {
                                    sessionTracker.markFailed(
                                        id,
                                        e.message?.takeIf { it.isNotBlank() } ?: strings.error.getString(),
                                    )
                                }
                                null
                            }
                        }
                    }

                    fun publish(built: Pair<String, Pair<TerminalSession, String>>) {
                        val (id, pair) = built
                        val (session, pwd) = pair
                        if (!daemonRunning || closingForBackup || sessions.containsKey(id)) {
                            // Already created elsewhere or service stopped — drop the duplicate.
                            session.finishIfRunning()
                            sessionTracker.clearStarting(id)
                        } else {
                            sessions[id] = session
                            sessionWorkDirs[id] = pwd
                            sessionTracker.markLive(id)
                        }
                        notifySessionStateChanged()
                    }

                    // Frame the saved list up front. With lazy restore only the
                    // active shell is built now; the rest stay dormant and are
                    // spawned on first selection, so a cold start with many saved
                    // sessions does not pay for every xyzroot + shell.
                    val restoreAll = Settings.restore_all_sessions
                    dormantSessions.clear()
                    if (!restoreAll) {
                        ordered.drop(1).forEach { (id, pwd) -> dormantSessions[id] = pwd }
                    }

                    // Build the active shell first and publish it immediately so the
                    // UI can attach, while restorePending stays true until every
                    // saved shell is ready (hasActiveWork/awaitRestored rely on it).
                    val first = ordered.first()
                    val firstBuilt = build(first.key, first.value)
                    withContext(Dispatchers.Main) {
                        if (daemonRunning && firstBuilt != null) {
                            publish(firstBuilt)
                            if (!restoreAll) {
                                ordered.forEach { (id, _) ->
                                    sessionTracker.ensureListed(id)
                                }
                            }
                            if (sessionList.isNotEmpty()) {
                                currentSession.value = activeId.takeIf { it in sessionList } ?: sessionList.first()
                            }
                            updateNotification()
                            // If a view is already attached to a finished shell (for
                            // example after closing sessions for a backup), swap it to
                            // the restored active session.
                            val restored = sessions[first.key]
                            if (
                                restored != null &&
                                    terminalView.get()?.mTermSession !== restored &&
                                    !activity.isFinishing
                            ) {
                                activity.lifecycleScope.launch { activity.changeSession(first.key) }
                            }
                        } else {
                            firstBuilt?.second?.first?.finishIfRunning()
                            sessionTracker.clearStarting(first.key)
                            notifySessionStateChanged()
                        }
                        activePublished = true
                        activePublishedLocally = true
                        val callbacks = restoreCallbacks.toList()
                        restoreCallbacks.clear()
                        callbacks.forEach {
                            try {
                                it()
                            } catch (e: Exception) {}
                        }
                    }
                    if (firstBuilt == null || !daemonRunning || !restoreAll) return@launch

                    ordered
                        .drop(1)
                        .map { (id, pwd) -> async { build(id, pwd) } }
                        .awaitAll()
                        .filterNotNull()
                        .forEach { built -> withContext(Dispatchers.Main) { publish(built) } }
                    withContext(Dispatchers.Main) { updateNotification() }
                } finally {
                    withContext(Dispatchers.Main) {
                        restorePending = false
                        activePublished = false
                        notifySessionStateChanged()
                        if (!activePublishedLocally) {
                            val callbacks = restoreCallbacks.toList()
                            restoreCallbacks.clear()
                            callbacks.forEach {
                                try {
                                    it()
                                } catch (e: Exception) {}
                            }
                        }
                    }
                }
            }
        }

        fun terminateSession(id: SessionId) {
            sessions[id]?.finishIfRunning()
            sessions.remove(id)
            dormantSessions.remove(id)
            sessionTracker.remove(id)
            sessionWorkDirs.remove(id)
            removeSession(id)
            notifySessionStateChanged()

            if (sessions.isEmpty()) {
                stopSelf()
                if (daemonRunning) {
                    daemonRunning = false
                }
            } else {
                updateNotification()
            }
        }

        fun renameSession(oldId: String, newId: String) {
            if (oldId == newId || !isValidSessionName(newId) || newId in sessionList) return

            val session = sessions[oldId]
            val pwd = sessionWorkDirs[oldId] ?: dormantSessions[oldId] ?: return
            sessions.remove(oldId)
            sessionWorkDirs.remove(oldId)
            dormantSessions.remove(oldId)
            if (session != null) {
                sessions[newId] = session
                sessionWorkDirs[newId] = pwd
            } else {
                dormantSessions[newId] = pwd
            }

            sessionTracker.rename(oldId, newId)

            if (currentSession.value == oldId) {
                currentSession.value = newId
            }

            if (Preference.getString(ACTIVE_SESSION_KEY, "") == oldId) {
                Preference.setString(ACTIVE_SESSION_KEY, newId)
            }

            // Keep the persisted list in sync, otherwise the old name comes back
            // after a restart and the renamed session is not restored.
            removeSession(oldId)
            saveSession(newId, pwd)

            updateNotification()
            notifySessionStateChanged()
        }
    }

    private val binder = SessionBinder()
    private val notificationManager by lazy { getSystemService(NotificationManager::class.java) }

    /** True while shells are running or being restored - backups and restores must wait. */
    fun hasActiveWork(): Boolean {
        // Reading the version makes composable callers recompose when a session changes.
        val version = sessionStateVersion
        return version >= 0 && (restorePending || sessionTracker.hasStarting() || sessions.values.any { it.isRunning })
    }

    /** Runs [callback] once the in-flight session restore has published, or immediately. */
    fun onRestored(callback: () -> Unit) {
        if (restorePending && !activePublished) {
            restoreCallbacks.add(callback)
        } else {
            callback()
        }
    }

    /** Suspends until any cold-start restore has published its sessions. */
    suspend fun awaitRestored() = suspendCancellableCoroutine<Unit> { cont -> onRestored { cont.resume(Unit) } }

    override fun onBind(intent: Intent?): IBinder {
        return binder
    }

    /** Identity lookup for a live session; map values are the TerminalSession objects themselves. */
    fun sessionIdFor(session: TerminalSession): SessionId? = sessions.entries.firstOrNull { it.value === session }?.key

    override fun onDestroy() {
        sessions.forEach { s -> s.value.finishIfRunning() }

        themeSubscription?.unsubscribe()
        restoreScope.cancel()
        daemonRunning = false
        // Only an explicit destroy clears the choice; an LMK kill skips this
        // method, so onCreate still restores it after a low-memory restart.
        setWakeLockActive(false)
        if (Settings.auto_backup) {
            // Fire-and-forget here loses the backup when the process dies; let the OS run it.
            AutoBackupJobService.schedule(this)
        }
        instanceRef.clear()
        super.onDestroy()
    }

    override fun onTaskRemoved(rootIntent: Intent?) {
        super.onTaskRemoved(rootIntent)
        if (Settings.terminate_sessions_on_exit) {
            actionExit()
        }
    }

    @OptIn(DelicateCoroutinesApi::class)
    override fun onCreate() {
        super.onCreate()
        instanceRef = WeakReference(this)
        createNotificationChannel()
        // The ongoing notification carries the theme accent color and a themed
        // large icon; rebuild it when the user switches themes mid-service.
        themeSubscription =
            Events.subscribe<AppEvent.ThemeChanged> {
                updateNotification()
            }

        if (wakeLock == null) {
            wakeLock =
                (getSystemService(POWER_SERVICE) as PowerManager).newWakeLock(
                    PowerManager.PARTIAL_WAKE_LOCK,
                    "${strings.app_name.getString()}::${this::class.java.simpleName}",
                )
        }
        // A process kill drops the wakelock; restore the user's choice before the
        // notification is built so its label matches reality.
        setWakeLockActive(Settings.wake_lock_active)

        val notification = createNotification()
        if (android.os.Build.VERSION.SDK_INT >= android.os.Build.VERSION_CODES.UPSIDE_DOWN_CAKE) {
            startForeground(
                1,
                notification,
                android.content.pm.ServiceInfo.FOREGROUND_SERVICE_TYPE_SPECIAL_USE,
            )
        } else {
            startForeground(1, notification)
        }

        if (daemonRunning.not()) {
            daemonRunning = true
        }
    }

    var wakeLock: PowerManager.WakeLock? = null

    /** Single source of truth for the lock and its persisted choice. */
    @SuppressLint("WakelockTimeout", "Wakelock")
    private fun setWakeLockActive(active: Boolean) {
        val lock = wakeLock ?: return
        if (active != lock.isHeld) {
            if (active) {
                lock.acquire()
            } else {
                lock.release()
            }
        }
        Settings.wake_lock_active = lock.isHeld
    }

    fun actionExit() {
        sessions.forEach { s -> s.value.finishIfRunning() }
        if (daemonRunning) {
            daemonRunning = false
        }
        stopSelf()
    }

    fun isSessionLive(id: SessionId): Boolean = sessions[id]?.isRunning == true

    fun sessionState(id: SessionId): SessionState = sessionTracker.state(id, sessions[id]?.isRunning == true)

    fun sessionError(id: SessionId): String? = sessionTracker.error(id)

    fun sessionCwd(id: SessionId): String? {
        val session = sessions[id]
        if (session != null) return TerminalLiveState.cwds[session] ?: sessionWorkDirs[id]
        return dormantSessions[id] ?: savedSessions()[id]
    }

    fun hasDormantSessions(): Boolean = sessionList.any { sessionState(it) == SessionState.DORMANT }

    fun closeDormantSessions() {
        val ids = sessionList.filter { sessionState(it) == SessionState.DORMANT }
        ids.forEach { id ->
            dormantSessions.remove(id)
            sessionTracker.remove(id)
            removeSession(id)
        }
        if (currentSession.value !in sessionList && sessionList.isNotEmpty()) {
            currentSession.value = sessionList.first()
        }
        updateNotification()
        notifySessionStateChanged()
    }

    /**
     * Stops every live shell so a full backup can run. The saved-session list and its working directories are kept, so
     * returning to the terminal restores the active shell and leaves the others dormant until selected.
     */
    fun closeAllSessionsForBackup() {
        closingForBackup = true
        restoreJob?.cancel()
        restoreJob = null
        suppressFinishedFeedbackFor(2_000L)
        sessions.values.forEach { it.finishIfRunning() }
        sessions.clear()
        sessionWorkDirs.clear()
        sessionTracker.sessionList.clear()
        dormantSessions.clear()
        sessionTracker.clearTransient()
        restorePending = false
        if (daemonRunning) {
            daemonRunning = false
        }
        notificationHandler.removeCallbacks(notificationRunnable)
        stopForeground(android.app.Service.STOP_FOREGROUND_REMOVE)
        stopSelf()
        notifySessionStateChanged()
    }

    override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
        when (intent?.action) {
            "ACTION_EXIT" -> {
                actionExit()
            }

            "ACTION_WAKE_LOCK" -> {
                setWakeLockActive(wakeLock?.isHeld != true)
                // User tapped a notification action: show the new state now,
                // not after the 500ms session-churn coalescing window.
                postNotificationNow()
            }
        }
        // Let the system recreate the service after an LMK kill; an explicit
        // stopSelf() from ACTION_EXIT still keeps it down.
        return START_STICKY
    }

    private fun createNotification(): Notification {
        val intent = Intent(this, Terminal::class.java)
        val pendingIntent =
            PendingIntent.getActivity(
                this,
                0,
                intent,
                PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT,
            )
        val exitIntent = Intent(this, SessionService::class.java).apply { action = "ACTION_EXIT" }
        val wakeLockIntent = Intent(this, SessionService::class.java).apply { action = "ACTION_WAKE_LOCK" }

        val exitPendingIntent =
            PendingIntent.getService(
                this,
                1,
                exitIntent,
                PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT,
            )
        val wakelockPendingIntent =
            PendingIntent.getService(
                this,
                2,
                wakeLockIntent,
                PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT,
            )
        return NotificationCompat.Builder(this, CHANNEL_ID)
            .setContentTitle(getNotificationTitle())
            .setContentText(getNotificationContentText(wakeLock?.isHeld == true))
            .setSmallIcon(drawables.terminal)
            .setLargeIcon(XyzNotifications.largeIcon(this))
            .setColor(XyzNotifications.accentColor(this))
            .setCategory(NotificationCompat.CATEGORY_SERVICE)
            .setVisibility(NotificationCompat.VISIBILITY_PRIVATE)
            .setContentIntent(pendingIntent)
            .addAction(NotificationCompat.Action.Builder(null, strings.exit.getString(), exitPendingIntent).build())
            .addAction(
                NotificationCompat.Action.Builder(
                        null,
                        if (wakeLock?.isHeld == true) {
                            strings.release_wakelock.getString()
                        } else {
                            strings.acquire_wakelock.getString()
                        },
                        wakelockPendingIntent,
                    )
                    .build(),
            )
            .setOngoing(true)
            .build()
    }

    private val CHANNEL_ID = "session_service_channel"

    private fun createNotificationChannel() {
        val channel =
            NotificationChannel(
                    CHANNEL_ID,
                    strings.notification_channel_name.getString(),
                    NotificationManager.IMPORTANCE_LOW,
                )
                .apply { description = strings.notification_channel_desc.getString() }
        notificationManager.createNotificationChannel(channel)
    }

    private val notificationHandler = Handler(Looper.getMainLooper())
    private val notificationRunnable = Runnable { postNotificationNow() }

    // Keeps the ongoing notification's accent and large icon in step with the palette.
    private var themeSubscription: EventSubscription? = null

    private fun updateNotification() {
        // Coalesce bursts (a script spawning many shells) into a single post.
        // ponytail: 500ms window, last call wins; bump if session churn needs tighter counts.
        notificationHandler.removeCallbacks(notificationRunnable)
        notificationHandler.postDelayed(notificationRunnable, 500)
    }

    private fun postNotificationNow() {
        runCatching {
            val notification = createNotification()
            notificationManager.notify(1, notification)
        }
            .onFailure { it.printStackTrace() }
    }

    private fun getNotificationTitle(): String =
        plurals.sessions_running.getQuantityString(sessions.size, sessions.size)

    private fun getNotificationContentText(wakelock: Boolean): String =
        if (wakelock) {
            strings.wake_lock_on_tap_to_open.getString()
        } else {
            strings.tap_to_open.getString()
        }

    companion object {
        const val SAVED_SESSIONS_KEY = "saved_sessions"

        /** Cap for externally triggered session creation (deep links, cwd intents). */
        const val MAX_SESSIONS = 32
        private var instanceRef = WeakReference<SessionService>(null)
        val instance: SessionService?
            get() = instanceRef.get()
    }

    @Synchronized
    fun clearSavedSessions() {
        Preference.removeKey(SAVED_SESSIONS_KEY)
        Preference.removeKey(ACTIVE_SESSION_KEY)
        savedSessionsCacheRaw = null
        savedSessionsCache = emptyMap()
        dormantSessions.clear()
        sessionTracker.clearTransient()
    }

    @Synchronized
    private fun saveSession(id: SessionId, pwd: SessionPwd) {
        writeSavedSessions(savedSessions() + (id to pwd))
    }

    private fun writeSavedSessions(sessions: Map<SessionId, SessionPwd>) {
        val map = JSONObject()
        sessions.forEach { (id, pwd) -> map.put(id, pwd) }
        val raw = map.toString()
        Preference.setString(SAVED_SESSIONS_KEY, raw)
        savedSessionsCacheRaw = raw
        savedSessionsCache = sessions.toMap()
    }

    @Synchronized
    private fun removeSession(id: SessionId) {
        val current = savedSessions()
        if (id in current) writeSavedSessions(current - id)
    }

    @Synchronized
    private fun savedSessions(): Map<SessionId, SessionPwd> {
        val raw = Preference.getString(SAVED_SESSIONS_KEY, "{}")
        if (raw == savedSessionsCacheRaw) return savedSessionsCache
        val obj = runCatching { JSONObject(raw) }.getOrElse { JSONObject() }
        val parsed = buildMap {
            obj.keys().forEach { key ->
                if (obj.opt(key) is String) {
                    put(key, obj.optString(key))
                }
            }
        }
        savedSessionsCacheRaw = raw
        savedSessionsCache = parsed
        return parsed
    }
}

typealias SessionId = String

typealias SessionPwd = String

/** Preference key holding the id of the last active session (restored on restart). */
const val ACTIVE_SESSION_KEY = "active_session"

data class SessionInfo(val id: SessionId, val pwd: SessionPwd, val session: TerminalSession)
