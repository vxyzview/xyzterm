package com.xyzterm.terminal

import java.io.File
import java.io.InputStream
import java.util.zip.GZIPInputStream

/** One member of a tar archive, exactly as its header declares it. */
internal data class TarMember(val name: String, val type: Char, val linkName: String?)

/** The members of [archive], a gzipped tar, or null when the stream is not a well-formed tar. */
internal fun readTarMembers(archive: File): List<TarMember>? = runCatching {
    GZIPInputStream(archive.inputStream().buffered()).use { readTarMembers(it) }
}
    .getOrNull()

private const val BLOCK = 512

/**
 * The members of a tar stream, or null when it is malformed. Reads only headers (and the metadata entries that carry
 * long names), validating every length first: the archive is untrusted input.
 */
internal fun readTarMembers(input: InputStream): List<TarMember>? {
    val members = mutableListOf<TarMember>()
    val header = ByteArray(BLOCK)
    var longName: String? = null
    var longLink: String? = null
    var paxPath: String? = null
    var paxLink: String? = null
    while (true) {
        if (!readFully(input, header)) return null
        if (header.all { it == 0.toByte() }) return members
        if (!checksumOk(header)) return null
        val type = header[156].toInt().toChar().takeIf { it != '\u0000' } ?: '0'
        val size = size(header) ?: return null
        when (type) {
            // GNU long name / long link, and PAX extended headers: their data is metadata.
            'L',
            'K',
            'x',
            'g' -> {
                val data = readData(input, size) ?: return null
                when (type) {
                    'L' -> longName = data
                    'K' -> longLink = data
                    'x' ->
                        parsePax(data).let { records ->
                            paxPath = records["path"] ?: paxPath
                            paxLink = records["linkpath"] ?: paxLink
                        }
                }
            }
            else -> {
                // The 155-byte prefix is part of the POSIX ustar header only; GNU's old format
                // stores atime/ctime there, which would corrupt the name.
                val posix = header[262].toInt() == 0 && text(header, 257, 6) == "ustar"
                val prefix = if (posix) text(header, 345, 155) else ""
                val short = text(header, 0, 100)
                members +=
                    TarMember(
                        name = paxPath ?: longName ?: if (prefix.isEmpty()) short else "$prefix/$short",
                        type = type,
                        linkName = (paxLink ?: longLink ?: text(header, 157, 100)).takeIf { it.isNotEmpty() },
                    )
                longName = null
                longLink = null
                paxPath = null
                paxLink = null
                if (!skipData(input, size)) return null
            }
        }
    }
}

private fun readFully(input: InputStream, buffer: ByteArray, length: Int = buffer.size): Boolean {
    var offset = 0
    while (offset < length) {
        val read = input.read(buffer, offset, length - offset)
        if (read < 0) return false
        offset += read
    }
    return true
}

/** Skips [count] bytes. */
private fun skipBytes(input: InputStream, count: Long): Boolean {
    var remaining = count
    val scratch = ByteArray(BLOCK)
    while (remaining > 0) {
        val chunk = minOf(remaining, BLOCK.toLong()).toInt()
        if (!readFully(input, scratch, chunk)) return false
        remaining -= chunk
    }
    return true
}

/** Skips a member's data plus its padding to the next block boundary. */
private fun skipData(input: InputStream, size: Long): Boolean = skipBytes(input, size + (BLOCK - size % BLOCK) % BLOCK)

/** The bytes of a metadata entry as text (NUL-terminated for the GNU long-name form). */
private fun readData(input: InputStream, size: Long): String? {
    if (size < 0 || size > 1 shl 20) return null
    val data = ByteArray(size.toInt())
    if (!readFully(input, data)) return null
    if (!skipBytes(input, (BLOCK - size % BLOCK) % BLOCK)) return null
    return data.toString(Charsets.UTF_8).substringBefore('\u0000')
}

private fun checksumOk(header: ByteArray): Boolean {
    val stored = octal(header, 148, 8) ?: return false
    var sum = 0L
    for (i in header.indices) sum += if (i in 148..155) ' '.code else header[i].toInt() and 0xFF
    return stored == sum
}

/** The size field: octal, or GNU base-256 for values too large to fit. */
private fun size(header: ByteArray): Long? {
    if (header[124].toInt() and 0x80 != 0) {
        var value = (header[124].toInt() and 0x7F).toLong()
        for (i in 125..135) value = (value shl 8) or (header[i].toLong() and 0xFF)
        return value
    }
    return octal(header, 124, 12)
}

private fun octal(header: ByteArray, offset: Int, length: Int): Long? {
    var value = 0L
    for (i in offset until offset + length) {
        val byte = header[i].toInt() and 0xFF
        when {
            byte == 0 || byte == ' '.code -> continue
            byte in '0'.code..'7'.code -> value = value * 8 + (byte - '0'.code)
            else -> return null
        }
    }
    return value
}

private fun text(header: ByteArray, offset: Int, length: Int): String {
    val end = (offset until offset + length).firstOrNull { header[it] == 0.toByte() } ?: offset + length
    return header.copyOfRange(offset, end).toString(Charsets.UTF_8)
}

/** Dot and empty segments removed, so "./a" and "a" compare equal. */
private fun normalizeMemberName(name: String): String =
    name.split('/').filter { it.isNotEmpty() && it != "." }.joinToString("/")

/** True when some proper ancestor directory of [name] is a link created earlier. */
private fun hasLinkAncestor(name: String, links: Set<String>): Boolean {
    var index = name.indexOf('/')
    while (index > 0) {
        if (name.substring(0, index) in links) return true
        index = name.indexOf('/', index + 1)
    }
    return false
}

/**
 * Why these members must not be extracted, or null when they are safe. Member names must stay inside the extraction
 * root, and no member may be written through a link extracted before it (tar follows links in archive order).
 */
internal fun unsafeArchiveReason(members: List<TarMember>): String? {
    val symlinks = HashSet<String>()
    for (member in members) {
        if (member.name.startsWith("/") || member.name.split('/').any { it == ".." }) {
            return "backup contains unsafe member names"
        }
        val name = normalizeMemberName(member.name)
        if (name in symlinks || hasLinkAncestor(name, symlinks)) return "backup writes through a link"
        if (member.type == '1') {
            val target = member.linkName ?: return "backup contains unsafe hard links"
            // A hard link is created through the host path: it must not be absolute, escape,
            // or resolve through a link.
            if (
                target.startsWith("/") ||
                    target.split('/').any { it == ".." } ||
                    hasLinkAncestor(normalizeMemberName(target), symlinks)
            ) {
                return "backup contains unsafe hard links"
            }
        }
        // '2' is a symlink in the tar header ('l' is only the listing's mode column).
        if (member.type == '2') symlinks += name
    }
    return null
}

private fun parsePax(data: String): Map<String, String> {
    val records = mutableMapOf<String, String>()
    var rest = data
    while (rest.isNotEmpty()) {
        val length = rest.substringBefore(' ').toIntOrNull() ?: return records
        if (length <= rest.substringBefore(' ').length + 1 || length > rest.length) return records
        val record = rest.substring(0, length).substringAfter(' ').trimEnd('\n')
        val key = record.substringBefore('=')
        if (key.isNotEmpty() && '=' in record) records[key] = record.substringAfter('=')
        rest = rest.substring(length)
    }
    return records
}
