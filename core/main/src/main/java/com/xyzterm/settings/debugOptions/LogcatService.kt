package com.xyzterm.settings.debugOptions

import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.app.Service
import android.content.Context
import android.content.Intent
import android.content.pm.ServiceInfo
import android.os.Build
import android.os.IBinder
import androidx.compose.runtime.mutableStateListOf
import androidx.core.app.NotificationCompat
import androidx.core.app.ServiceCompat
import androidx.core.content.ContextCompat
import com.xyzterm.activities.settings.SettingsActivity
import com.xyzterm.events.AppEvent
import com.xyzterm.events.EventSubscription
import com.xyzterm.events.Events
import com.xyzterm.resources.drawables
import com.xyzterm.resources.getString
import com.xyzterm.resources.strings
import com.xyzterm.settings.Settings
import com.xyzterm.utils.XyzNotifications
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.cancel
import kotlinx.coroutines.flow.MutableSharedFlow
import kotlinx.coroutines.flow.asSharedFlow
import kotlinx.coroutines.launch

class LogcatService : Service() {

    private val serviceScope = CoroutineScope(Dispatchers.IO + Job())
    private var logcatProcess: Process? = null

    // Keeps the ongoing notification's accent and large icon in step with the palette.
    private var themeSubscription: EventSubscription? = null

    companion object {
        private const val CHANNEL_ID = "logcat_service_channel"
        private const val NOTIFICATION_ID = 99

        // Built once: shouldCaptureLog runs for every logcat line.
        private val NOISY_KEYWORDS =
            listOf(
                "ViewRootImpl",
                "Choreographer",
                "OpenGLRenderer",
                "InputMethodManager",
                "RenderThread",
                "libEGL",
                "EGL_emulation",
                "CompatChangeReporter",
                "vndksupport",
                "ConfigStore",
                "Mono",
                "me.weishu.reflection",
                "chatty",
                "HostConnection",
                "gralloc",
                "GestureDetector",
                "WindowManager",
                "ImeFocusController",
                "Insets",
                "ImeBackDispatcher",
                "RemoteInputConnectionImpl",
                "AssistStructure",
            )

        // Compiled once: shouldCaptureLog runs for every logcat line.
        private val NOISY_LOG_REGEX =
            Regex(
                NOISY_KEYWORDS.joinToString("|") { Regex.escape(it) },
                RegexOption.IGNORE_CASE,
            )

        val logcatLogs = mutableStateListOf<String>()

        private val _logFlow = MutableSharedFlow<String>(extraBufferCapacity = 512)
        val logFlow = _logFlow.asSharedFlow()

        fun start(context: Context) {
            val intent = Intent(context, LogcatService::class.java)
            // A foreground service must be started with startForegroundService.
            // From a background process the OS may refuse; never crash the caller.
            try {
                ContextCompat.startForegroundService(context, intent)
            } catch (e: Exception) {}
        }

        fun stop(context: Context) {
            val intent = Intent(context, LogcatService::class.java)
            context.stopService(intent)
        }
    }

    override fun onBind(intent: Intent?): IBinder? = null

    private fun shouldCaptureLog(line: String): Boolean {
        // Filter out known noisy system verbose logs; everything else is captured.
        return line.isNotEmpty() && !NOISY_LOG_REGEX.containsMatchIn(line)
    }

    override fun onCreate() {
        super.onCreate()
        createNotificationChannel()
        // Without startForeground the system kills the continuous logcat reader
        // shortly after the app is backgrounded. The service type is mandatory
        // from Android 14.
        ServiceCompat.startForeground(
            this,
            NOTIFICATION_ID,
            createNotification(),
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.UPSIDE_DOWN_CAKE) {
                ServiceInfo.FOREGROUND_SERVICE_TYPE_SPECIAL_USE
            } else {
                0
            },
        )

        // The notification carries the theme accent color and a themed large icon;
        // rebuild it when the user switches themes while logcat runs.
        themeSubscription =
            Events.subscribe<AppEvent.ThemeChanged> {
                val manager = getSystemService(NotificationManager::class.java) ?: return@subscribe
                try {
                    manager.notify(NOTIFICATION_ID, createNotification())
                } catch (e: Exception) {
                    e.printStackTrace()
                }
            }

        // Start collecting logcat
        serviceScope.launch {
            try {
                // Clear any existing logs
                launch(Dispatchers.Main) { logcatLogs.clear() }

                // Run logcat continuously in brief format
                val process = Runtime.getRuntime().exec(arrayOf("logcat", "-v", "brief"))
                logcatProcess = process
                // onDestroy may have run while the process was starting, in
                // which case it saw no process to destroy.
                if (serviceScope.coroutineContext[Job]?.isActive == false) {
                    process.destroy()
                }

                val batch = mutableListOf<String>()
                var lastUpdateTime = System.currentTimeMillis()

                process.inputStream.bufferedReader().useLines { lines ->
                    lines.forEach { line ->
                        if (shouldCaptureLog(line)) {
                            _logFlow.tryEmit(line)
                            synchronized(batch) { batch.add(line) }

                            val now = System.currentTimeMillis()
                            if (batch.size >= 50 || now - lastUpdateTime > 100) {
                                val itemsToAdd =
                                    synchronized(batch) {
                                        val copy = batch.toList()
                                        batch.clear()
                                        copy
                                    }
                                lastUpdateTime = now
                                launch(Dispatchers.Main) {
                                    synchronized(logcatLogs) {
                                        logcatLogs.addAll(itemsToAdd)
                                        if (logcatLogs.size > 1000) {
                                            val toRemove = logcatLogs.size - 1000
                                            logcatLogs.removeRange(0, toRemove)
                                        }
                                    }
                                }
                            }
                        }
                    }
                }

                // Add any remaining items
                if (batch.isNotEmpty()) {
                    launch(Dispatchers.Main) {
                        synchronized(logcatLogs) {
                            logcatLogs.addAll(batch)
                            if (logcatLogs.size > 1000) {
                                val toRemove = logcatLogs.size - 1000
                                logcatLogs.removeRange(0, toRemove)
                            }
                        }
                    }
                }
            } catch (e: Exception) {
                e.printStackTrace()
            }
        }
    }

    override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
        if (intent?.action == "ACTION_STOP") {
            Settings.enable_logcat = false
            stopSelf()
            return START_NOT_STICKY
        }
        return START_STICKY
    }

    override fun onDestroy() {
        themeSubscription?.unsubscribe()
        serviceScope.cancel()
        logcatProcess?.destroy()
        ServiceCompat.stopForeground(this, ServiceCompat.STOP_FOREGROUND_REMOVE)
        super.onDestroy()
    }

    private fun createNotificationChannel() {
        val notificationManager = getSystemService(NotificationManager::class.java)
        val channel =
            NotificationChannel(CHANNEL_ID, "Logcat Service", NotificationManager.IMPORTANCE_LOW).apply {
                description = "Notification for Logcat Background Service"
            }
        notificationManager.createNotificationChannel(channel)
    }

    private fun createNotification(): Notification {
        val intent = Intent(this, SettingsActivity::class.java)
        val pendingIntent =
            PendingIntent.getActivity(
                this,
                0,
                intent,
                PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT,
            )

        val stopIntent = Intent(this, LogcatService::class.java).apply { action = "ACTION_STOP" }
        val stopPendingIntent =
            PendingIntent.getService(
                this,
                1,
                stopIntent,
                PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT,
            )

        return NotificationCompat.Builder(this, CHANNEL_ID)
            .setContentTitle(strings.logcat_running.getString())
            .setContentText(strings.logcat_running_desc.getString())
            .setSmallIcon(drawables.terminal)
            .setLargeIcon(XyzNotifications.largeIcon(this))
            .setColor(XyzNotifications.accentColor(this))
            .setCategory(NotificationCompat.CATEGORY_SERVICE)
            .setVisibility(NotificationCompat.VISIBILITY_PRIVATE)
            .setContentIntent(pendingIntent)
            .addAction(NotificationCompat.Action.Builder(null, strings.stop.getString(), stopPendingIntent).build())
            .setOngoing(true)
            .build()
    }
}
