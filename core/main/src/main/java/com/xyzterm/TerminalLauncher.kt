package com.xyzterm

import android.app.Activity
import android.content.Context

object TerminalLauncher {
    // A delegate function to launch the terminal activity dynamically
    var handler:
        ((
            activity: Activity,
            sandbox: Boolean,
            exe: String,
            args: Array<String>,
            id: String,
            workingDir: String?,
            env: Array<String>,
        ) -> Unit)? =
        null

    fun launch(
        activity: Activity,
        sandbox: Boolean = true,
        exe: String,
        args: Array<String> = arrayOf(),
        id: String,
        workingDir: String? = null,
        env: Array<String> = arrayOf(),
    ) {
        handler?.invoke(activity, sandbox, exe, args, id, workingDir, env)
    }
}

/** Lets core settings code re-arm terminal background jobs without depending on :features:terminal. */
object TerminalBackgroundWork {
    @Volatile var rescheduleAutoBackup: ((Context) -> Unit)? = null
}
