package com.xyzterm.terminal

import java.io.ByteArrayOutputStream
import java.io.File
import java.io.OutputStream
import java.util.concurrent.Semaphore
import java.util.concurrent.atomic.AtomicReference
import java.util.zip.ZipInputStream
import kotlin.coroutines.cancellation.CancellationException
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.NonCancellable
import kotlinx.coroutines.channels.Channel
import kotlinx.coroutines.coroutineScope
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext

/** The byte-budget unit of one in-flight file: one MiB. */
internal const val PERMIT_BYTES = 1 shl 20

/** A file the rootfs install has to put on disk. */
internal class RootfsWrite(
    val target: File,
    val data: ByteArray,
    /** The mode to apply, or 0 to keep the created one. */
    val mode: Int,
    /** The [PERMIT_BYTES] budget units held while it is queued or written. */
    val permits: Int,
    /** Optional streaming body for entries too large to buffer; [data] stays empty in that case. */
    val stream: (suspend (OutputStream) -> Unit)? = null,
    /** Bytes represented by this write (either [data] or the streamed entry size). */
    val byteCount: Long = data.size.toLong(),
    /** Completed after the writer finishes this entry, so a sequential source can advance safely. */
    val done: CompletableDeferred<Unit>? = null,
)

/** What [copyRootfsEntries] did: the bytes produced, and the first error if any. */
internal class RootfsCopyResult(val copied: Long, val error: Throwable?)

/**
 * Copies the files [produce] yields to disk through [writers] concurrent writers. The source is sequential (a zip
 * stream), the writes are not: overlapping them hides each file's open/write/close latency. [budgetMiB] bounds the
 * bytes in flight, so a large file cannot pile up on a low-end device.
 *
 * A failed write is recorded and the remaining entries are still consumed, so the producer never blocks; the caller
 * abandons the install on the returned error.
 */
internal suspend fun copyRootfsEntries(
    writers: Int,
    budgetMiB: Int,
    chmod: (File, Int) -> Unit,
    onCopied: suspend (Long) -> Unit = {},
    produce: suspend (emit: suspend (RootfsWrite) -> Unit) -> Unit,
): RootfsCopyResult = coroutineScope {
    val budget = Semaphore(budgetMiB)
    // A single entry can be bigger than the whole budget: it is already fully
    // buffered, so the budget only limits how many are queued. Clamping is what
    // keeps acquire() from waiting forever for permits that cannot exist.
    fun granted(task: RootfsWrite): Int = minOf(task.permits, budgetMiB)
    val writes = Channel<RootfsWrite>(capacity = writers)
    val failure = AtomicReference<Throwable?>(null)
    val workers =
        List(writers) {
            launch(Dispatchers.IO) {
                for (task in writes) {
                    try {
                        task.target.outputStream().use { out ->
                            val stream = task.stream
                            if (stream != null) {
                                stream.invoke(out)
                            } else {
                                out.write(task.data)
                            }
                        }
                        if (task.mode != 0) chmod(task.target, task.mode)
                    } catch (e: Exception) {
                        failure.compareAndSet(null, e)
                    } finally {
                        budget.release(granted(task))
                        task.done?.complete(Unit)
                    }
                }
            }
        }
    var copied = 0L
    var producerError: Throwable? = null
    try {
        produce { task ->
            budget.acquire(granted(task))
            try {
                writes.send(task)
            } catch (e: Throwable) {
                budget.release(granted(task))
                throw e
            }
            copied += task.byteCount
            onCopied(copied)
        }
    } catch (e: CancellationException) {
        throw e
    } catch (t: Throwable) {
        producerError = t
    } finally {
        writes.close()
        withContext(NonCancellable) { workers.forEach { it.join() } }
    }
    RootfsCopyResult(copied, failure.get() ?: producerError)
}

/** Reads at most [limit] bytes of the current zip entry; the rest stays in the stream. */
internal fun ZipInputStream.readEntryUpTo(limit: Int, buffer: ByteArray): ByteArray {
    val out = ByteArrayOutputStream()
    var remaining = limit
    while (remaining > 0) {
        val read = read(buffer, 0, minOf(buffer.size, remaining))
        if (read == -1) break
        out.write(buffer, 0, read)
        remaining -= read
    }
    return out.toByteArray()
}
