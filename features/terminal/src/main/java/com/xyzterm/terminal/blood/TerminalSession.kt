package com.xyzterm.terminal.blood

import android.os.Handler
import android.os.Looper
import android.os.Process
import java.util.concurrent.atomic.AtomicBoolean

/**
 * One shell session backed by a real PTY and the Blood VT emulator.
 *
 * Output from the PTY is fed into [TerminalEmulator]; session callbacks are delivered on the main thread just like
 * Termux's terminal session.
 */
class TerminalSession(
    shell: String,
    cwd: String,
    args: Array<String>,
    env: Array<String>,
    transcriptRowsLimit: Int,
    client: TerminalSessionClient,
) {
    val emulator: TerminalEmulator = TerminalEmulator()
    val transcriptRows: Int =
        transcriptRowsLimit.coerceIn(
            TerminalEmulator.TERMINAL_TRANSCRIPT_ROWS_MIN,
            TerminalEmulator.TERMINAL_TRANSCRIPT_ROWS_MAX,
        )

    @Volatile private var sessionClient: TerminalSessionClient = client
    @Volatile private var running: Boolean = true
    @Volatile private var exitStatus: Int = 0
    private val mainHandler = Handler(Looper.getMainLooper())
    private val fdLock = Any()
    private val writeLock = Any()
    private val updatePending = AtomicBoolean(false)
    private val finishNotified = AtomicBoolean(false)
    private val suppressFinishedCallback = AtomicBoolean(false)
    private var masterFd: Int = -1
    private val shellPid: Int
    private var lastTitle: String = ""

    init {
        val argv = arrayOf(shell) + args
        val pidOut = IntArray(1)
        val fd = Pty.createSubprocess(argv, env, cwd, pidOut, emulator.rows, emulator.cols)
        if (fd < 0) {
            emulator.close()
            throw RuntimeException("Could not start shell: $shell")
        }
        masterFd = fd
        shellPid = pidOut[0]
        Pty.setPtyUTF8Mode(fd)
        Pty.setPtyWindowSize(fd, emulator.rows, emulator.cols, 0, 0)
        Thread({ readLoop() }, "xyzterm-pty-reader").apply {
            isDaemon = true
            start()
        }
    }

    val pid: Int
        get() = shellPid

    val isRunning: Boolean
        get() = running

    fun getTitle(): String? = emulator.title

    fun getExitStatus(): Int = exitStatus

    fun updateTerminalSessionClient(client: TerminalSessionClient) {
        sessionClient = client
    }

    fun updateSize(
        rows: Int,
        cols: Int,
        cellWidth: Int,
        cellHeight: Int,
    ) {
        if (rows <= 0 || cols <= 0) return
        emulator.resize(rows, cols)
        val fd = synchronized(fdLock) { masterFd }
        if (fd >= 0 && running) {
            Pty.setPtyWindowSize(fd, rows, cols, cellWidth, cellHeight)
        }
    }

    fun write(text: String) {
        write(text.toByteArray(Charsets.UTF_8))
    }

    fun write(bytes: ByteArray) {
        if (bytes.isEmpty() || !running) return
        synchronized(writeLock) {
            var offset = 0
            while (offset < bytes.size) {
                val fd = synchronized(fdLock) { masterFd }
                if (fd < 0 || !running) return
                val written = Pty.write(fd, bytes, offset, bytes.size - offset)
                if (written <= 0) return
                offset += written
            }
        }
    }

    fun reset() {
        emulator.reset()
    }

    fun onCopyTextToClipboard(text: String) {
        sessionClient.onCopyTextToClipboard(this, text)
    }

    fun finishIfRunning() {
        if (!running) return
        suppressFinishedCallback.set(true)
        running = false
        if (shellPid > 0) {
            Pty.sendSignal(-shellPid, Process.SIGNAL_KILL)
            Pty.sendSignal(shellPid, Process.SIGNAL_KILL)
        }
        val fd =
            synchronized(fdLock) {
                val current = masterFd
                masterFd = -1
                current
            }
        if (fd >= 0) Pty.close(fd)
    }

    private fun readLoop() {
        val buffer = ByteArray(8192)
        try {
            while (true) {
                val fd = synchronized(fdLock) { masterFd }
                if (fd < 0) break
                val count = Pty.read(fd, buffer, 0, buffer.size)
                if (count <= 0) break
                emulator.feed(buffer.copyOf(count))
                val bell = emulator.takeBell()
                val title = emulator.title
                if (bell) {
                    mainHandler.post { sessionClient.onBell(this) }
                }
                if (title != lastTitle) {
                    lastTitle = title
                    mainHandler.post { sessionClient.onTitleChanged(this) }
                }
                notifyTextChanged()
                if (!running) break
            }
        } catch (_: Throwable) {
            // PTY closed or process exited.
        } finally {
            val status = if (shellPid > 0) Pty.waitFor(shellPid) else 0
            exitStatus = status
            running = false
            synchronized(fdLock) {
                if (masterFd >= 0) {
                    Pty.close(masterFd)
                    masterFd = -1
                }
            }
            if (!suppressFinishedCallback.get() && finishNotified.compareAndSet(false, true)) {
                mainHandler.post {
                    sessionClient.onTextChanged(this)
                    sessionClient.onSessionFinished(this)
                }
            }
        }
    }

    private fun notifyTextChanged() {
        if (updatePending.compareAndSet(false, true)) {
            mainHandler.post {
                updatePending.set(false)
                sessionClient.onTextChanged(this)
            }
        }
    }
}
