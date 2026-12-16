package com.xyzterm.terminal

/** Longest accepted session name: it becomes a directory and deep-link segment. */
internal const val MAX_SESSION_NAME_LENGTH = 64

/** Session ids become path segments and deep-link targets; reject names that could escape either. */
internal fun isValidSessionName(name: String): Boolean =
    name.isNotEmpty() &&
        name.length <= MAX_SESSION_NAME_LENGTH &&
        name != "." &&
        name != ".." &&
        !name.contains("/") &&
        !name.contains("\\") &&
        name.none { it.isISOControl() }
