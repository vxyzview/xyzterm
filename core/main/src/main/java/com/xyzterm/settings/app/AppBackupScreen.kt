package com.xyzterm.settings.app

import androidx.appcompat.app.AppCompatDelegate
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Snackbar
import androidx.compose.material3.SnackbarHost
import androidx.compose.material3.SnackbarHostState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.ui.Modifier
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.unit.dp
import com.google.gson.GsonBuilder
import com.google.gson.reflect.TypeToken
import com.xyzterm.DocumentProvider
import com.xyzterm.TerminalBackgroundWork
import com.xyzterm.activities.settings.SettingsActivity
import com.xyzterm.components.SettingsItem
import com.xyzterm.components.compose.preferences.base.PreferenceGroup
import com.xyzterm.components.compose.preferences.base.PreferenceLayout
import com.xyzterm.feature.FeatureRegistry
import com.xyzterm.file.toFileObject
import com.xyzterm.icons.XyzIcons
import com.xyzterm.resources.getString
import com.xyzterm.resources.strings
import com.xyzterm.settings.DEVICE_BOUND_SETTINGS
import com.xyzterm.settings.Preference
import com.xyzterm.settings.Settings
import com.xyzterm.settings.language.setAppLanguage
import java.util.Locale
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.NonCancellable
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext

/** Export and import of the app's settings as JSON. */
@Composable
fun AppBackupScreen(activity: SettingsActivity) {
    val snackbarHostState = remember { SnackbarHostState() }
    PreferenceLayout(
        label = stringResource(strings.backup),
        backArrowVisible = true,
        snackbarHost = {
            SnackbarHost(hostState = snackbarHostState) { data ->
                Snackbar(
                    snackbarData = data,
                    modifier = Modifier.padding(horizontal = 12.dp, vertical = 8.dp),
                    shape = RoundedCornerShape(14.dp),
                    containerColor = MaterialTheme.colorScheme.inverseSurface,
                    contentColor = MaterialTheme.colorScheme.inverseOnSurface,
                )
            }
        },
    ) {
        val scope = rememberCoroutineScope()
        val gson = remember { GsonBuilder().setPrettyPrinting().create() }

        PreferenceGroup(heading = stringResource(strings.backup)) {
            SettingsItem(
                label = stringResource(id = strings.backup),
                description = stringResource(id = strings.settings_backup_desc),
                icon = XyzIcons.Upload,
                tileContainerColor = MaterialTheme.colorScheme.primaryContainer,
                tileContentColor = MaterialTheme.colorScheme.onPrimaryContainer,
                showSwitch = false,
                default = false,
                endWidget = { com.xyzterm.settings.Chevron() },
                sideEffect = {
                    activity.fileManager.createNewFile(
                        "application/json",
                        "xyzterm-settings.json",
                    ) { fileObject ->
                        if (fileObject == null) return@createNewFile
                        scope.launch(Dispatchers.IO) {
                            try {
                                // Device-bound values (SAF grant, sealed passphrase, wake-lock state)
                                // are meaningless on another device, so they never leave this one.
                                val json =
                                    gson.toJson(
                                        Preference.getAll().filterKeys { it !in DEVICE_BOUND_SETTINGS },
                                    )
                                fileObject.getOutputStream(false).use { outputStream ->
                                    outputStream.write(json.toByteArray())
                                }
                                withContext(Dispatchers.Main) {
                                    snackbarHostState.showSnackbar(strings.export_successful.getString())
                                }
                            } catch (e: Exception) {
                                e.printStackTrace()
                                withContext(Dispatchers.Main) {
                                    snackbarHostState.showSnackbar(strings.export_failed.getString())
                                }
                            }
                        }
                    }
                },
            )
            SettingsItem(
                label = stringResource(id = strings.restore),
                description = stringResource(id = strings.settings_restore_desc),
                icon = XyzIcons.Download,
                showSwitch = false,
                default = false,
                endWidget = { com.xyzterm.settings.Chevron() },
                sideEffect = {
                    activity.fileManager.requestOpenFile("application/json") { uri ->
                        if (uri == null) return@requestOpenFile
                        scope.launch(Dispatchers.IO) {
                            // Snapshot current settings before any wipe so a failed
                            // restore can roll back instead of leaving them half-cleared.
                            val snapshot = Preference.getAll()
                            val oldLocale = Locale.forLanguageTag(Settings.current_lang)
                            var wiped = false
                            try {
                                val type = object : TypeToken<Map<String, Any>>() {}.type
                                val content = uri.toFileObject(true).readText()
                                val json: Map<String, Any> = gson.fromJson(content, type)

                                // Coerce and validate BEFORE wiping current settings:
                                // an unknown key or mismatched type must be skipped,
                                // never crash after clearData() (partial restore +
                                // lost settings).
                                val types = Preference.preferenceTypes + FeatureRegistry.toggleTypes()
                                val coerced = mutableMapOf<String, Any>()
                                json.forEach { (key, value) ->
                                    if (key in DEVICE_BOUND_SETTINGS) return@forEach
                                    if (value !is Number && value !is Boolean && value !is String) {
                                        return@forEach
                                    }

                                    val fixedValue =
                                        when (types[key]) {
                                            Float::class -> (value as Number).toFloat()
                                            Int::class -> (value as Number).toInt()
                                            Long::class -> (value as Number).toLong()
                                            Boolean::class -> value as? Boolean ?: return@forEach
                                            String::class -> value as? String ?: return@forEach
                                            else -> return@forEach
                                        }

                                    coerced[key] = fixedValue
                                }

                                // A JSON object without any known setting is
                                // not a settings backup: refuse it instead of
                                // wiping everything and reporting success.
                                require(coerced.isNotEmpty()) { "no known settings in the file" }

                                // Fresh snapshot: reading the file above takes time,
                                // and a session terminated meanwhile must not come
                                // back from an older one.
                                val beforeWipe = Preference.getAll()
                                Preference.clearData()
                                wiped = true
                                coerced.forEach { (key, value) -> Preference.put(key, value) }
                                // Device-bound values were never in the archive; keep this
                                // device's own ones instead of letting clearData() wipe them.
                                // Entries the settings schema doesn't know (saved sessions,
                                // update-check state) are not restorable from a backup, so
                                // clearing them would silently lose them: keep them too.
                                beforeWipe
                                    .filterKeys { it in DEVICE_BOUND_SETTINGS || it !in types }
                                    .forEach { (key, value) -> if (value != null) Preference.put(key, value) }
                                // Feature toggles are not CachedPreferences, so clearData()
                                // does not update them; without this they stay stale until
                                // the process restarts.
                                FeatureRegistry.syncToggles()
                                // The restored auto_backup/interval values must reach
                                // JobScheduler, not only SharedPreferences.
                                TerminalBackgroundWork.rescheduleAutoBackup?.invoke(activity.applicationContext)

                                withContext(Dispatchers.Main) {
                                    snackbarHostState.showSnackbar(strings.import_successful.getString())
                                }
                                // Theme, language and the exposed SAF home are runtime state too.
                                // NonCancellable: a language change may recreate the activity.
                                withContext(Dispatchers.Main + NonCancellable) {
                                    AppCompatDelegate.setDefaultNightMode(Settings.theme_mode)
                                    DocumentProvider.setDocumentProviderEnabled(
                                        activity.applicationContext,
                                        Settings.expose_home_dir,
                                    )
                                    setAppLanguage(Locale.forLanguageTag(Settings.current_lang), oldLocale)
                                }
                            } catch (e: Exception) {
                                e.printStackTrace()
                                // ponytail: roll back to the pre-restore snapshot only if the
                                // wipe actually started. A read/parse failure has nothing to
                                // undo, and re-clearing would flip the app to defaults and risk
                                // losing them if the process died before the async apply.
                                if (wiped) {
                                    Preference.clearData()
                                    snapshot.forEach { entry ->
                                        val v = entry.value
                                        if (v != null) Preference.put(entry.key, v)
                                    }
                                    FeatureRegistry.syncToggles()
                                    TerminalBackgroundWork.rescheduleAutoBackup?.invoke(activity.applicationContext)
                                    withContext(Dispatchers.Main + NonCancellable) {
                                        AppCompatDelegate.setDefaultNightMode(Settings.theme_mode)
                                        DocumentProvider.setDocumentProviderEnabled(
                                            activity.applicationContext,
                                            Settings.expose_home_dir,
                                        )
                                        setAppLanguage(Locale.forLanguageTag(Settings.current_lang), oldLocale)
                                    }
                                }
                                withContext(Dispatchers.Main) {
                                    snackbarHostState.showSnackbar(strings.import_failed.getString())
                                }
                            }
                        }
                    }
                },
            )
        }
    }
}
