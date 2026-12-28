@file:OptIn(androidx.compose.material3.ExperimentalMaterial3ExpressiveApi::class)

package com.xyzterm.settings.theme

import androidx.appcompat.app.AppCompatDelegate
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.luminance
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.role
import androidx.compose.ui.semantics.selected
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.navigation.NavController
import com.xyzterm.DefaultScope
import com.xyzterm.components.SettingsItem
import com.xyzterm.components.compose.m3.XyzPressableSurface
import com.xyzterm.components.compose.m3.XyzSegmentedButtons
import com.xyzterm.components.compose.m3.rowDescription
import com.xyzterm.components.compose.m3.rowTitle
import com.xyzterm.components.compose.preferences.base.PreferenceGroup
import com.xyzterm.components.compose.preferences.base.PreferenceLayout
import com.xyzterm.components.compose.utils.XyzShapes
import com.xyzterm.events.AppEvent
import com.xyzterm.events.Events
import com.xyzterm.icons.XyzIcons
import com.xyzterm.resources.strings
import com.xyzterm.settings.Settings
import com.xyzterm.theme.DYNAMIC_THEME_ID
import com.xyzterm.theme.ThemeHolder
import com.xyzterm.theme.builtInThemes
import com.xyzterm.theme.currentTheme
import com.xyzterm.theme.lime
import kotlinx.coroutines.launch

private enum class ThemeModeOption {
    Light,
    Dark,
    Auto,
}

@Composable
fun ThemeScreen(@Suppress("UNUSED_PARAMETER") navController: NavController, modifier: Modifier = Modifier) {
    val amoledState = remember(Settings.amoled) { mutableStateOf(Settings.amoled) }
    val darkTheme = MaterialTheme.colorScheme.background.luminance() < 0.5f
    val isDynamic = Settings.theme == DYNAMIC_THEME_ID
    val selectedThemeId = Settings.theme

    fun setThemeMode(mode: Int) {
        Settings.theme_mode = mode
        AppCompatDelegate.setDefaultNightMode(mode)
        DefaultScope.launch { Events.publish(AppEvent.ThemeChanged(currentTheme.value, currentTheme.value)) }
    }

    val selectedMode =
        when (Settings.theme_mode) {
            AppCompatDelegate.MODE_NIGHT_NO -> ThemeModeOption.Light
            AppCompatDelegate.MODE_NIGHT_YES -> ThemeModeOption.Dark
            else -> ThemeModeOption.Auto
        }

    PreferenceLayout(label = stringResource(id = strings.themes), backArrowVisible = true) {
        PreferenceGroup(heading = stringResource(strings.theme_mode)) {
            Column(
                modifier =
                    Modifier.fillMaxWidth()
                        .clip(XyzShapes.ListItem)
                        .background(MaterialTheme.colorScheme.surfaceContainer)
                        .padding(16.dp),
                verticalArrangement = Arrangement.spacedBy(12.dp),
            ) {
                Column {
                    Text(text = stringResource(strings.theme_mode), style = MaterialTheme.typography.rowTitle)
                    Text(
                        text = stringResource(strings.theme_mode_desc),
                        style = MaterialTheme.typography.rowDescription,
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                    )
                }
                XyzSegmentedButtons(
                    options = ThemeModeOption.entries,
                    selected = selectedMode,
                    onSelect = { option ->
                        setThemeMode(
                            when (option) {
                                ThemeModeOption.Light -> AppCompatDelegate.MODE_NIGHT_NO
                                ThemeModeOption.Dark -> AppCompatDelegate.MODE_NIGHT_YES
                                ThemeModeOption.Auto -> AppCompatDelegate.MODE_NIGHT_FOLLOW_SYSTEM
                            },
                        )
                    },
                    label = { option ->
                        when (option) {
                            ThemeModeOption.Light -> stringResource(strings.light_mode)
                            ThemeModeOption.Dark -> stringResource(strings.dark_mode)
                            ThemeModeOption.Auto -> stringResource(strings.auto_mode)
                        }
                    },
                )
            }

            SettingsItem(
                label = stringResource(id = strings.oled),
                description = stringResource(id = strings.oled_desc),
                default = amoledState.value,
                state = amoledState,
                sideEffect = { Settings.amoled = it },
            )
        }

        PreferenceGroup(heading = stringResource(strings.themes)) {
            XyzPressableSurface(
                onClick = {
                    val oldTheme = currentTheme.value
                    Settings.theme = DYNAMIC_THEME_ID
                    DefaultScope.launch { Events.publish(AppEvent.ThemeChanged(lime, oldTheme)) }
                },
                modifier =
                    Modifier.fillMaxWidth().semantics {
                        role = Role.Button
                        selected = isDynamic
                    },
                shape = XyzShapes.ListItem,
                pressedShape = RoundedCornerShape(12.dp),
                color = MaterialTheme.colorScheme.surfaceContainer,
            ) {
                Row(
                    modifier = Modifier.fillMaxWidth().padding(horizontal = 16.dp, vertical = 14.dp),
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(16.dp),
                ) {
                    com.xyzterm.components.compose.m3.XyzIconTile(
                        icon = XyzIcons.Palette,
                        size = 48.dp,
                        iconSize = 24.dp,
                        containerColor = MaterialTheme.colorScheme.tertiaryContainer,
                        contentColor = MaterialTheme.colorScheme.onTertiaryContainer,
                    )
                    Column(modifier = Modifier.weight(1f)) {
                        Text(text = stringResource(strings.dynamic_colors), style = MaterialTheme.typography.rowTitle)
                        Text(
                            text = stringResource(strings.dynamic_colors_desc),
                            style = MaterialTheme.typography.rowDescription,
                            color = MaterialTheme.colorScheme.onSurfaceVariant,
                        )
                    }
                    Box(
                        modifier =
                            Modifier.size(20.dp)
                                .border(2.dp, MaterialTheme.colorScheme.outline, CircleShape)
                                .padding(3.dp),
                        contentAlignment = Alignment.Center,
                    ) {
                        if (isDynamic) {
                            Box(
                                modifier =
                                    Modifier.size(10.dp).background(MaterialTheme.colorScheme.primary, CircleShape),
                            )
                        }
                    }
                }
            }

            Column(
                modifier = Modifier.fillMaxWidth().padding(top = 8.dp),
                verticalArrangement = Arrangement.spacedBy(8.dp),
            ) {
                builtInThemes.chunked(2).forEach { rowThemes ->
                    Row(
                        modifier = Modifier.fillMaxWidth(),
                        horizontalArrangement = Arrangement.spacedBy(8.dp),
                    ) {
                        rowThemes.forEach { theme ->
                            ThemeGridCard(
                                theme = theme,
                                selected = selectedThemeId == theme.id,
                                darkTheme = darkTheme,
                                modifier = Modifier.weight(1f),
                                onClick = {
                                    val oldTheme = currentTheme.value
                                    Settings.theme = theme.id
                                    DefaultScope.launch { Events.publish(AppEvent.ThemeChanged(theme, oldTheme)) }
                                },
                            )
                        }
                        if (rowThemes.size == 1) {
                            Spacer(modifier = Modifier.weight(1f))
                        }
                    }
                }
            }
        }
    }
}

@Composable
private fun ThemeGridCard(
    theme: ThemeHolder,
    selected: Boolean,
    darkTheme: Boolean,
    modifier: Modifier = Modifier,
    onClick: () -> Unit,
) {
    val scheme = if (darkTheme) theme.darkScheme else theme.lightScheme
    val radius = if (selected) 36.dp else 20.dp
    val shape = androidx.compose.foundation.shape.RoundedCornerShape(radius)
    XyzPressableSurface(
        onClick = onClick,
        modifier =
            modifier.semantics {
                role = Role.Button
                this.selected = selected
            },
        shape = shape,
        pressedShape = RoundedCornerShape(if (selected) 24.dp else 12.dp),
        color = MaterialTheme.colorScheme.surfaceContainer,
        border =
            if (selected) {
                androidx.compose.foundation.BorderStroke(3.dp, MaterialTheme.colorScheme.primary)
            } else {
                null
            },
    ) {
        Column(modifier = Modifier.fillMaxWidth().padding(start = 8.dp, end = 8.dp, top = 8.dp, bottom = 12.dp)) {
            Box(
                modifier =
                    Modifier.fillMaxWidth()
                        .height(76.dp)
                        .clip(
                            androidx.compose.foundation.shape.RoundedCornerShape(if (selected) 26.dp else 10.dp),
                        )
                        .background(scheme.surface),
            ) {
                Box(modifier = Modifier.padding(start = 14.dp, top = 14.dp)) {
                    Surface(
                        modifier = Modifier.size(46.dp),
                        shape = XyzShapes.cookieShape(),
                        color = scheme.primary,
                    ) {}
                }
                Box(
                    modifier =
                        Modifier.padding(start = 66.dp, top = 28.dp)
                            .size(34.dp)
                            .background(scheme.secondary, androidx.compose.foundation.shape.RoundedCornerShape(12.dp)),
                )
                Box(
                    modifier =
                        Modifier.padding(start = 108.dp, top = 16.dp)
                            .size(30.dp)
                            .background(scheme.tertiary, CircleShape),
                )
                if (selected) {
                    Surface(
                        modifier = Modifier.align(Alignment.TopEnd).padding(top = 10.dp, end = 10.dp).size(28.dp),
                        shape = CircleShape,
                        color = MaterialTheme.colorScheme.primary,
                        contentColor = MaterialTheme.colorScheme.onPrimary,
                    ) {
                        Box(contentAlignment = Alignment.Center) {
                            Icon(
                                imageVector = XyzIcons.Check,
                                contentDescription = null,
                                modifier = Modifier.size(18.dp),
                            )
                        }
                    }
                }
            }
            Spacer(modifier = Modifier.height(10.dp))
            Text(
                text = theme.name,
                style = MaterialTheme.typography.bodyLarge.copy(fontSize = 15.sp),
                fontWeight = if (selected) FontWeight.ExtraBold else FontWeight.SemiBold,
                color = MaterialTheme.colorScheme.onSurface,
                modifier = Modifier.padding(horizontal = 6.dp),
            )
        }
    }
}

/** Kept for callers that still open the day/night sheet. */
@Composable
fun ThemeSwatches(colors: androidx.compose.material3.ColorScheme) {
    Row(
        modifier = Modifier.padding(horizontal = 16.dp),
        horizontalArrangement = Arrangement.spacedBy(6.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        listOf(colors.primary, colors.secondary, colors.tertiary).forEach { color ->
            Box(
                modifier =
                    Modifier.size(14.dp)
                        .background(color, CircleShape)
                        .border(1.dp, MaterialTheme.colorScheme.outlineVariant, CircleShape),
            )
        }
    }
}
