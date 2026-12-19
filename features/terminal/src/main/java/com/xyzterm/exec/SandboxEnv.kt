package com.xyzterm.exec

import android.content.Context
import com.xyzterm.feature.FeatureRegistry
import com.xyzterm.file.localDir
import com.xyzterm.file.localLibDir
import com.xyzterm.file.sandboxHomeDir
import com.xyzterm.settings.Settings
import com.xyzterm.utils.getTempDir
import java.io.File
import java.util.TimeZone

/**
 * Single source of truth for the environment handed to proot sessions and one-shot sandbox commands. Previously
 * MkSession and sandboxProcess each hand-rolled this map and drifted apart over time.
 */
object SandboxEnv {
    fun build(context: Context, prootTmpDir: String): MutableMap<String, String> {
        val nativeLibDir = context.applicationInfo.nativeLibraryDir
        val debugMode = FeatureRegistry.isEnabled("debug_mode")
        val env =
            mutableMapOf(
                "PROOT" to "$nativeLibDir/libproot.so",
                "PROOT_LOADER" to "$nativeLibDir/libloader.so",
                "NATIVE_LIB_DIR" to nativeLibDir,
                "LINKER" to
                    if (File("/system/bin/linker64").exists()) {
                        "/system/bin/linker64"
                    } else {
                        "/system/bin/linker"
                    },
                "COLORTERM" to "truecolor",
                "TERM" to "xterm-256color",
                "EDITOR" to "nano",
                "VISUAL" to "nano",
                "LANG" to "C.UTF-8",
                "DEBUG" to debugMode.toString(),
                "PUBLIC_HOME" to context.getExternalFilesDir(null)?.absolutePath.orEmpty(),
                "HOME" to
                    if (Settings.sandbox) {
                        "/home"
                    } else {
                        sandboxHomeDir(context).absolutePath
                    },
                "PROMPT_DIRTRIM" to "2",
                "DEFAULT_SHELL" to Settings.default_shell,
                "SANDBOX" to Settings.sandbox.toString(),
                "LOCAL" to localDir(context).absolutePath,
                "PRIVATE_DIR" to context.filesDir.parentFile!!.absolutePath,
                "EXT_HOME" to sandboxHomeDir(context).absolutePath,
                "LD_LIBRARY_PATH" to localLibDir(context).absolutePath,
                "TMP_DIR" to getTempDir().absolutePath,
                // TMPDIR is inherited by commands inside Debian. Keep it in the
                // guest namespace; PROOT_TMP_DIR separately names PRoot's host temp dir.
                "TMPDIR" to "/tmp",
                "TZ" to TimeZone.getDefault().id,
                "DOTNET_GCHeapHardLimit" to "1C0000000",
                "SOURCE_DIR" to context.applicationInfo.sourceDir,
            )

        if (debugMode) env["PROOT_VERBOSE"] = "1"

        listOf(
                "ANDROID_ART_ROOT",
                "ANDROID_DATA",
                "ANDROID_I18N_ROOT",
                "ANDROID_ROOT",
                "ANDROID_RUNTIME_ROOT",
                "ANDROID_TZDATA_ROOT",
                "BOOTCLASSPATH",
                "DEX2OATBOOTCLASSPATH",
                "EXTERNAL_STORAGE",
            )
            .forEach { env[it] = System.getenv(it).orEmpty() }

        // proot only reads PROOT_NO_SECCOMP (to disable its seccomp fast path);
        // there is no flag to force seccomp on, so "yes" was a no-op option.
        if (Settings.seccomp_mode == "no") env["PROOT_NO_SECCOMP"] = "1"

        // sandbox.sh builds its own proot args and never runs getDefaultBindings(),
        // so hand it the user's custom binds here. Newline-separated entries of
        // "outside" or "outside:inside"; the script drops missing sources.
        // sandbox.sh reads these via a <<__CUSTOM_BINDS__ heredoc; a bind
        // containing that literal would terminate the heredoc early.
        val bindDelimiter = "__CUSTOM_BINDS__"
        env["CUSTOM_BINDS"] =
            UserBindings.decode(Settings.custom_bindings)
                .map { binding ->
                    if (binding.inside.isNullOrBlank()) binding.outside else "${binding.outside}:${binding.inside}"
                }
                .filter { !it.contains(bindDelimiter) }
                .joinToString("\n")

        val loader32 = "$nativeLibDir/libloader32.so"
        if (File(loader32).exists()) {
            env["PROOT_LOADER_32"] = loader32
        }

        env["PROOT_TMP_DIR"] = prootTmpDir

        return env
    }
}
