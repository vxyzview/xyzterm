package com.xyzterm.terminal

import com.google.gson.Gson

/** A saved SSH destination; [port] is a string so an empty field round-trips as "default". */
data class SshProfile(
    val name: String,
    val user: String,
    val host: String,
    val port: String,
)

/** `user@host`, or just `host` when no user was given. */
internal fun sshTarget(profile: SshProfile): String =
    if (profile.user.isBlank()) profile.host else "${profile.user}@${profile.host}"

/** Session id for a profile: valid session-name characters only. */
internal fun sshSessionId(profile: SshProfile): String =
    "ssh-" + sshTarget(profile).replace(Regex("[^A-Za-z0-9._-]"), "-")

/** `-p <port>` is only passed when it is set and not the ssh default. */
internal fun sshArgs(profile: SshProfile): List<String> = buildList {
    if (profile.port.isNotBlank() && profile.port != "22") {
        add("-p")
        add(profile.port)
    }
    add(sshTarget(profile))
}

private val gson = Gson()

/** Decodes the stored JSON; malformed entries are skipped instead of failing the whole list. */
internal fun decodeSshProfiles(json: String): List<SshProfile> =
    runCatching {
        gson.fromJson(json, Array<SshProfile>::class.java)
            ?.filter { it.host.isNotBlank() }
            ?.map { it.copy(port = it.port.ifBlank { "22" }) }
            .orEmpty()
    }
        .getOrDefault(emptyList())

internal fun encodeSshProfiles(profiles: List<SshProfile>): String = gson.toJson(profiles)
