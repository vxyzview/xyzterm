package com.xyzterm.settings

/**
 * Preferences that only make sense on the device that wrote them: values sealed with the AndroidKeyStore key, a SAF
 * grant, or live runtime state. Backups never carry them, and an import never applies them.
 */
val DEVICE_BOUND_SETTINGS = setOf("auto_backup_passphrase_cipher", "backup_tree_uri", "wake_lock_active")
