package com.xyzterm.terminal.blood

/** JNI bridge implemented by `features/terminal/src/main/jni/xyzterm_pty.c`. */
internal object Pty {
    init {
        System.loadLibrary("xyzterm_pty")
    }

    external fun createSubprocess(
        argv: Array<String>,
        env: Array<String>,
        cwd: String,
        pidOut: IntArray,
        rows: Int,
        cols: Int,
    ): Int

    external fun setPtyWindowSize(
        fd: Int,
        rows: Int,
        cols: Int,
        cellWidth: Int,
        cellHeight: Int,
    )

    external fun setPtyUTF8Mode(fd: Int)

    external fun waitFor(pid: Int): Int

    external fun close(fd: Int)

    external fun read(
        fd: Int,
        buffer: ByteArray,
        offset: Int,
        length: Int,
    ): Int

    external fun write(
        fd: Int,
        buffer: ByteArray,
        offset: Int,
        length: Int,
    ): Int

    external fun sendSignal(
        pid: Int,
        signalNumber: Int,
    ): Int
}
