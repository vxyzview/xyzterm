@file:OptIn(androidx.compose.material3.ExperimentalMaterial3ExpressiveApi::class)

package com.xyzterm.settings.language

import android.content.Context
import android.content.Intent
import androidx.appcompat.app.AppCompatDelegate
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.selection.selectable
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.Add
import androidx.compose.material.icons.outlined.Warning
import androidx.compose.material3.ExtendedFloatingActionButton
import androidx.compose.material3.Icon
import androidx.compose.material3.LoadingIndicator
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.RadioButton
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalConfiguration
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.unit.dp
import androidx.core.net.toUri
import androidx.core.os.LocaleListCompat
import com.google.gson.Gson
import com.google.gson.reflect.TypeToken
import com.xyzterm.DefaultScope
import com.xyzterm.components.InfoBlock
import com.xyzterm.components.compose.preferences.base.PreferenceGroup
import com.xyzterm.components.compose.preferences.base.PreferenceLayout
import com.xyzterm.components.compose.preferences.base.PreferenceTemplate
import com.xyzterm.components.compose.utils.pressScale
import com.xyzterm.events.AppEvent
import com.xyzterm.events.Events
import com.xyzterm.resources.strings
import com.xyzterm.settings.Settings
import com.xyzterm.utils.application
import java.util.Locale
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext

// Data class to hold locale with its availability status
data class LocaleInfo(val locale: Locale, val isInstalled: Boolean, val displayName: String)

@Composable
fun LanguageScreen(modifier: Modifier = Modifier) {
    val context = LocalContext.current

    // Single state for processed locale data
    val localeInfoList = remember { mutableStateOf<List<LocaleInfo>?>(null) }
    val currentLocale = LocalConfiguration.current.locales[0]

    // Load and process locales once
    LaunchedEffect(Unit) {
        withContext(Dispatchers.IO) {
            val supportedLocales = readSupportedLocales(context)
            val installedTags = application?.resources?.assets?.locales?.toSet() ?: emptySet()

            // Process all data at once
            val processed = supportedLocales.map { locale ->
                val tag = locale.toLanguageTag()
                LocaleInfo(
                    locale = locale,
                    isInstalled = installedTags.contains(tag),
                    displayName = "${locale.getDisplayLanguage(locale)} ($tag)",
                )
            }
            localeInfoList.value = processed
        }
    }

    PreferenceLayout(
        label = stringResource(strings.lang),
        backArrowVisible = true,
        modifier = modifier,
        fab = {
            ExtendedFloatingActionButton(
                onClick = {
                    context.startActivity(Intent(Intent.ACTION_VIEW, "https://github.com/vxyzview/xyzterm".toUri()))
                },
                text = { Text(stringResource(strings.translate)) },
                icon = { Icon(imageVector = Icons.Default.Add, contentDescription = null) },
            )
        },
    ) {
        InfoBlock(
            icon = { Icon(imageVector = Icons.Outlined.Warning, contentDescription = null) },
            text = stringResource(strings.change_lang_warn),
            warning = true,
        )

        PreferenceGroup(heading = stringResource(strings.lang)) {
            val locales = localeInfoList.value
            val selectedLocaleInfo =
                remember(currentLocale, locales) {
                    locales?.let { list ->
                        // Exact match (e.g. "en-US")
                        list.find { it.locale.toLanguageTag() == currentLocale.toLanguageTag() }
                            // Fallback to language match (e.g. "en")
                            ?: list.find { it.locale.language == currentLocale.language }
                    }
                }

            if (locales != null) {
                locales.forEach { localeInfo ->
                    val selected = selectedLocaleInfo == localeInfo
                    PreferenceTemplate(
                        modifier =
                            Modifier.selectable(
                                    selected = selected,
                                    enabled = localeInfo.isInstalled,
                                    role = Role.RadioButton,
                                    onClick = { setAppLanguage(localeInfo.locale, currentLocale) },
                                )
                                .pressScale(enabled = localeInfo.isInstalled),
                        startWidget = {
                            RadioButton(
                                selected = selected,
                                enabled = localeInfo.isInstalled,
                                onClick = null,
                            )
                        },
                        title = { Text(text = localeInfo.displayName) },
                        enabled = localeInfo.isInstalled,
                    )
                }
            } else {
                Row(
                    modifier = Modifier.fillMaxWidth().padding(horizontal = 20.dp, vertical = 20.dp),
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(14.dp),
                ) {
                    LoadingIndicator(modifier = Modifier.size(32.dp))
                    Text(
                        text = stringResource(strings.loading),
                        style = MaterialTheme.typography.bodyLarge,
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                    )
                }
            }
        }

        Spacer(modifier = Modifier.height(72.dp))
    }
}

// Extract function outside composable to avoid recreation
private suspend fun readSupportedLocales(context: Context): List<Locale> =
    withContext(Dispatchers.IO) {
        runCatching {
            context.assets.open("supported_locales.json").use { stream ->
                val json = stream.bufferedReader().use { it.readText() }
                val localeStrings: List<String> = Gson().fromJson(json, object : TypeToken<List<String>>() {}.type)
                localeStrings.map { Locale.forLanguageTag(it) }
            }
        }
            .getOrElse { emptyList() }
    }

fun setAppLanguage(locale: Locale, oldLocale: Locale) {
    val appLocale = LocaleListCompat.create(locale)
    AppCompatDelegate.setApplicationLocales(appLocale)
    Settings.current_lang = locale.toLanguageTag()

    DefaultScope.launch { Events.publish(AppEvent.LanguageChanged(locale, oldLocale)) }
}
