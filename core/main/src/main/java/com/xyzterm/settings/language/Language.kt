package com.xyzterm.settings.language

import android.content.Context
import android.content.Intent
import androidx.appcompat.app.AppCompatDelegate
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Surface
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
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.core.net.toUri
import androidx.core.os.LocaleListCompat
import com.google.gson.Gson
import com.google.gson.reflect.TypeToken
import com.xyzterm.DefaultScope
import com.xyzterm.components.InfoBlock
import com.xyzterm.components.compose.m3.XyzRadio
import com.xyzterm.components.compose.preferences.base.PreferenceGroup
import com.xyzterm.components.compose.preferences.base.PreferenceLayout
import com.xyzterm.components.compose.preferences.base.PreferenceTemplate
import com.xyzterm.events.AppEvent
import com.xyzterm.events.Events
import com.xyzterm.icons.XyzIcons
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
fun LanguageScreen(@Suppress("UNUSED_PARAMETER") modifier: Modifier = Modifier) {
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
                LocaleInfo(
                    locale = locale,
                    isInstalled = installedTags.contains(locale.toLanguageTag()),
                    displayName = locale.getDisplayLanguage(locale).replaceFirstChar { it.uppercase() },
                )
            }
            localeInfoList.value = processed
        }
    }

    PreferenceLayout(
        label = stringResource(strings.lang),
        backArrowVisible = true,
        bottomBar = {
            Box(
                modifier =
                    Modifier.fillMaxWidth().navigationBarsPadding().padding(start = 16.dp, end = 16.dp, bottom = 24.dp),
                contentAlignment = Alignment.CenterEnd,
            ) {
                Surface(
                    onClick = {
                        context.startActivity(Intent(Intent.ACTION_VIEW, "https://github.com/vxyzview/xyzterm".toUri()))
                    },
                    shape = RoundedCornerShape(20.dp),
                    color = MaterialTheme.colorScheme.primaryContainer,
                    contentColor = MaterialTheme.colorScheme.onPrimaryContainer,
                    modifier = Modifier.height(56.dp),
                ) {
                    Row(
                        modifier = Modifier.padding(horizontal = 20.dp),
                        verticalAlignment = Alignment.CenterVertically,
                        horizontalArrangement = Arrangement.spacedBy(10.dp),
                    ) {
                        Icon(
                            imageVector = XyzIcons.Translate,
                            contentDescription = null,
                            modifier = Modifier.size(24.dp),
                        )
                        Text(
                            text = stringResource(strings.translate),
                            style = MaterialTheme.typography.titleMedium.copy(fontSize = 16.sp),
                            fontWeight = FontWeight.ExtraBold,
                        )
                    }
                }
            }
        },
    ) {
        InfoBlock(
            text = stringResource(strings.change_lang_warn),
            warning = true,
            horizontalMargin = 12.dp,
        )

        PreferenceGroup(modifier = Modifier.padding(top = 16.dp)) {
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
                        modifier = Modifier,
                        containerColor =
                            if (selected) {
                                MaterialTheme.colorScheme.primaryContainer
                            } else {
                                MaterialTheme.colorScheme.surfaceContainer
                            },
                        title = {
                            Text(
                                text = localeInfo.displayName,
                                color =
                                    if (selected) {
                                        MaterialTheme.colorScheme.onPrimaryContainer
                                    } else {
                                        MaterialTheme.colorScheme.onSurface
                                    },
                            )
                        },
                        startWidget = {
                            XyzRadio(selected = selected, enabled = localeInfo.isInstalled)
                        },
                        enabled = localeInfo.isInstalled,
                    )
                }
            } else {
                PreferenceTemplate(
                    title = { Text(text = stringResource(strings.loading)) },
                    enabled = false,
                )
            }
        }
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
