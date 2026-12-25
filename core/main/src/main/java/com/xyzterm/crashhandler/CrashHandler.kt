package com.xyzterm.crashhandler

import android.content.Intent
import android.os.Looper
import android.util.Log
import com.xyzterm.file.child
import com.xyzterm.file.createFileIfNot
import com.xyzterm.settings.debugOptions.HarmlessException
import com.xyzterm.utils.application
import java.io.PrintWriter
import java.io.StringWriter
import kotlin.system.exitProcess

object CrashHandler : Thread.UncaughtExceptionHandler {
    // ponytail: Android's SavedState classes contain a literal '$' (e.g. View$BaseSavedState).
    // Build those names via a char literal so no string-template escaping is needed.
    private val VIEW_SAVED_STATE = "android.view.View" + '$' + "BaseSavedState"
    private val SCROLL_SAVED_STATE = "android.widget.HorizontalScrollView" + '$' + "SavedState"
    private var previousHandler: Thread.UncaughtExceptionHandler? = null

    /** Installs the crash screen handler while keeping the platform handler as a fallback. */
    fun install() {
        if (previousHandler == null) {
            previousHandler = Thread.getDefaultUncaughtExceptionHandler()
            Thread.setDefaultUncaughtExceptionHandler(this)
        }
    }

    override fun uncaughtException(thread: Thread, ex: Throwable) {
        // Persist the trace first: the crash screen may never be seen (process
        // killed, native follow-up), but files/crash.log stays readable.
        logErrorOrExit(ex)

        var ignored = false
        runCatching {
            if (
                ex.message.toString().contains(VIEW_SAVED_STATE) || ex.message.toString().contains(SCROLL_SAVED_STATE)
            ) {
                Log.w("CrashHandler", "Ignoring crash")
                ignored = true
                return@runCatching
            }

            if (
                ex.stackTrace.contentToString().contains(VIEW_SAVED_STATE) ||
                    ex.stackTrace.contentToString().contains(SCROLL_SAVED_STATE)
            ) {
                Log.w("CrashHandler", "Ignoring crash")
                ex.printStackTrace()
                ignored = true
                return@runCatching
            }

            val intent = Intent(application!!, CrashActivity::class.java)
            intent.flags = Intent.FLAG_ACTIVITY_NEW_TASK

            // Top-level exceptions often carry a null cause; toString() on it
            // would throw inside the handler and fall through to a silent
            // exitProcess(1) with no crash report.
            var cause = ex.cause?.toString() ?: ex.toString()
            val prefix = "java.lang.Throwable:"
            if (cause.startsWith(prefix)) {
                cause = cause.removePrefix(prefix)
            }

            intent.putExtra("force_crash", ex is HarmlessException)
            intent.putExtra("error_cause", cause)
            intent.putExtra("msg", ex.message)

            val stringWriter = StringWriter()
            val printWriter = PrintWriter(stringWriter)
            ex.printStackTrace(printWriter)
            val stackTraceString = stringWriter.toString()

            intent.putExtra("stacktrace", stackTraceString)
            intent.putExtra("thread", thread.name)

            application!!.startActivity(intent)
        }
            .onFailure {
                it.printStackTrace()
            }

        if (ignored) {
            // Deliberately ignored SavedState exceptions keep the old "stay alive"
            // workaround; real crashes never take this path.
            if (Looper.myLooper() != null) {
                Looper.loop()
            }
            return
        }

        // Hand the real crash to the platform handler (or exit) so the corrupted
        // process dies instead of spinning its main looper forever. CrashActivity
        // runs in its own :crash process and remains visible.
        val previous = previousHandler
        if (previous != null) {
            try {
                previous.uncaughtException(thread, ex)
            } catch (t: Throwable) {
                t.printStackTrace()
            }
        }
        exitProcess(1)
    }

    fun logErrorOrExit(throwable: Throwable) {
        runCatching {
            val writer = StringWriter()
            throwable.printStackTrace(PrintWriter(writer))
            val log = application!!.filesDir.child("crash.log")
            // A crash loop must not grow app data forever; keep the newest traces.
            if (log.length() > 512 * 1024) log.writeText("")
            log.createFileIfNot().appendText(writer.toString())
        }
            .onFailure {
                it.printStackTrace()
                exitProcess(-1)
            }
    }
}
