package com.xyzterm

import android.app.Application
import android.content.Context
import android.os.Build
import android.os.StrictMode
import androidx.appcompat.app.AppCompatDelegate
import androidx.core.content.pm.PackageInfoCompat
import androidx.core.os.LocaleListCompat
import com.github.anrwatchdog.ANRWatchDog
import com.xyzterm.commands.CommandProvider
import com.xyzterm.commands.KeybindingsManager
import com.xyzterm.crashhandler.CrashHandler
import com.xyzterm.extension.ActivityProvider
import com.xyzterm.file.child
import com.xyzterm.file.deleteSafely
import com.xyzterm.file.sandboxDir
import com.xyzterm.resources.Res
import com.xyzterm.settings.Settings
import com.xyzterm.settings.debugOptions.LogcatService
import com.xyzterm.settings.debugOptions.startThemeFlipperIfNotRunning
import com.xyzterm.utils.DEFAULT_APP_FONT_PATH
import com.xyzterm.utils.DEFAULT_TERMINAL_FONT_PATH
import com.xyzterm.utils.FontCache
import com.xyzterm.utils.application
import com.xyzterm.utils.getPackageInfoCompat
import com.xyzterm.utils.getTempDir
import java.util.Locale
import java.util.concurrent.Executors
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.launch

open class App : Application() {
    companion object {
        val versionCode: Long by lazy {
            val app = application ?: throw IllegalStateException("Application is not initialized yet")
            PackageInfoCompat.getLongVersionCode(app.packageManager.getPackageInfoCompat(app.packageName, 0))
        }
    }

    init {
        CrashHandler.install()
    }

    /** App-lifetime scope for startup IO; replaces GlobalScope so work is structured and testable. */
    private val appScope = CoroutineScope(SupervisorJob() + Dispatchers.Main)

    override fun attachBaseContext(base: Context) {
        super.attachBaseContext(base)
        // Content providers run before onCreate (and can be queried then):
        // anything they reach through Res or application must be ready here.
        application = this
        Res.application = this
    }

    override fun onCreate() {
        super.onCreate()
        // Tracks the resumed activity; toast() and dialogs() read it. Without this
        // registration currentActivity stays null forever and every toast is dropped.
        registerActivityLifecycleCallbacks(ActivityProvider)

        // Must run before any UI or feature init reads CommandProvider.SettingsCommand,
        // a lateinit set only here. Building commands is in-memory (no IO), so doing it
        // synchronously on the main thread is safe and removes the startup race that
        // crashed the app (lateinit property SettingsCommand has not been initialized).
        CommandProvider.buildCommands()

        // Locale must be applied before the first activity; read the preference once
        // instead of racing a background warm-up that the main thread immediately waits on.
        val currentLocale = Locale.forLanguageTag(Settings.current_lang)
        val appLocale = LocaleListCompat.create(currentLocale)
        AppCompatDelegate.setApplicationLocales(appLocale)

        appScope.launch(Dispatchers.IO) {
            // Command registration now runs synchronously in onCreate() before
            // features init; only keybind loading (file IO) stays off the critical path.
            launch(Dispatchers.IO) { KeybindingsManager.loadKeybindings() }
            launch(Dispatchers.IO) {
                // The bundled defaults are assets even though the stored is_*_asset flags
                // default to false: compute the flags from the raw setting, not from the
                // already-substituted path, or the preload looks for a file named
                // "fonts/Outfit-Regular.ttf" on disk and caches nothing.
                val appFontSetting = Settings.app_font_path
                val appFontPath = appFontSetting.ifEmpty { DEFAULT_APP_FONT_PATH }
                val isAppAsset = appFontSetting.isEmpty() || Settings.is_app_font_asset

                val terminalFontSetting = Settings.terminal_font_path
                val terminalFontPath = terminalFontSetting.ifEmpty { DEFAULT_TERMINAL_FONT_PATH }
                val isTerminalAsset = terminalFontSetting.isEmpty() || Settings.is_terminal_font_asset

                FontCache.loadFont(this@App, appFontPath, isAppAsset)
                FontCache.loadFont(this@App, terminalFontPath, isTerminalAsset)
                // Legacy in-container font is parsed during the first terminal
                // frame unless it is preloaded here.
                val legacyFont = sandboxDir().child("etc/font.ttf")
                if (legacyFont.exists()) FontCache.loadFont(this@App, legacyFont.absolutePath, false)
            }

            launch(Dispatchers.IO) { DocumentProvider.setDocumentProviderEnabled(this@App, Settings.expose_home_dir) }

            launch(Dispatchers.IO) {
                getTempDir().listFiles()?.forEach { file -> file.deleteSafely() }
            }

            // Version migrations do recursive deletes and file copies; keep
            // them off the main thread. Nothing during startup reads their
            // results synchronously (strict_mode/keybind migrations only
            // matter after first frame, and keybinds reload inside inspect).
            launch(Dispatchers.IO) { UpdateManager.inspect() }

            // debug options
            startThemeFlipperIfNotRunning()
            if (Settings.enable_logcat) {
                LogcatService.start(this@App)
            }
        }

        if (Settings.anr_watchdog) {
            ANRWatchDog().start()
        }

        if (Settings.strict_mode) {
            StrictMode.setVmPolicy(
                StrictMode.VmPolicy.Builder()
                    .apply {
                        detectAll()
                        penaltyLog()
                        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.P) {
                            penaltyListener(Executors.newSingleThreadExecutor()) { violation ->
                                violation.printStackTrace()
                                violation.cause?.let { throw it }
                            }
                        }
                    }
                    .build(),
            )
        }
    }
}
