@file:OptIn(
    androidx.compose.material3.ExperimentalMaterial3Api::class,
    androidx.compose.material3.ExperimentalMaterial3ExpressiveApi::class,
)

package com.xyzterm.settings.theme

import android.content.Context
import androidx.appcompat.app.AppCompatDelegate
import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.selection.selectable
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.filled.KeyboardArrowRight
import androidx.compose.material.icons.rounded.Check
import androidx.compose.material3.Button
import androidx.compose.material3.ColorScheme
import androidx.compose.material3.FilledTonalToggleButton
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.ModalBottomSheet
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.MutableState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.navigation.NavController
import com.xyzterm.DefaultScope
import com.xyzterm.components.SettingsItem
import com.xyzterm.components.XyzIconTile
import com.xyzterm.components.compose.preferences.base.PreferenceGroup
import com.xyzterm.components.compose.preferences.base.PreferenceLayout
import com.xyzterm.components.compose.preferences.base.PreferenceTemplate
import com.xyzterm.components.compose.utils.XyzShapes
import com.xyzterm.components.compose.utils.pressScale
import com.xyzterm.events.AppEvent
import com.xyzterm.events.Events
import com.xyzterm.resources.drawables
import com.xyzterm.resources.strings
import com.xyzterm.settings.Settings
import com.xyzterm.theme.DYNAMIC_THEME_ID
import com.xyzterm.theme.builtInThemes
import com.xyzterm.theme.currentTheme
import com.xyzterm.theme.lime
import com.xyzterm.utils.isDarkTheme
import kotlinx.coroutines.launch

@Composable
fun ThemeScreen(navController: NavController, modifier: Modifier = Modifier) {
    val showDayNightBottomSheet = remember { mutableStateOf(false) }
    val amoledState = remember(Settings.amoled) { mutableStateOf(Settings.amoled) }
    val darkTheme = isDarkTheme(LocalContext.current)
    val context = LocalContext.current

    PreferenceLayout(label = stringResource(strings.themes), modifier = modifier) {
        PreferenceGroup(heading = stringResource(strings.theme_settings)) {
            PreferenceTemplate(
                modifier = Modifier.clickable(role = Role.Button) { showDayNightBottomSheet.value = true }.pressScale(),
                startWidget = {
                    XyzIconTile(iconRes = drawables.palette, contentDescription = null)
                },
                title = { Text(stringResource(id = strings.theme_mode), fontWeight = FontWeight.Bold) },
                description = { Text(stringResource(id = strings.theme_mode_desc)) },
                endWidget = {
                    Row(verticalAlignment = Alignment.CenterVertically) {
                        Surface(
                            shape = XyzShapes.Pill,
                            color = MaterialTheme.colorScheme.secondaryContainer,
                            contentColor = MaterialTheme.colorScheme.onSecondaryContainer,
                        ) {
                            Text(
                                text = modeLabel(context, Settings.theme_mode),
                                style = MaterialTheme.typography.labelLarge,
                                modifier = Modifier.padding(horizontal = 12.dp, vertical = 6.dp),
                            )
                        }
                        Icon(
                            imageVector = Icons.AutoMirrored.Filled.KeyboardArrowRight,
                            contentDescription = null,
                            tint = MaterialTheme.colorScheme.onSurfaceVariant,
                            modifier = Modifier.padding(start = 6.dp, end = 12.dp).size(24.dp),
                        )
                    }
                },
            )

            SettingsItem(
                label = stringResource(id = strings.oled),
                description = stringResource(id = strings.oled_desc),
                default = Settings.amoled,
                state = amoledState,
                sideEffect = { Settings.amoled = it },
            )
        }

        PreferenceGroup(heading = stringResource(strings.themes)) {
            ThemeOptionRow(
                name = stringResource(id = strings.dynamic_colors),
                description = stringResource(id = strings.dynamic_colors_desc),
                previewColors = MaterialTheme.colorScheme,
                selected = Settings.theme == DYNAMIC_THEME_ID,
                onClick = {
                    val oldTheme = currentTheme.value
                    Settings.theme = DYNAMIC_THEME_ID
                    DefaultScope.launch { Events.publish(AppEvent.ThemeChanged(lime, oldTheme)) }
                },
            )

            builtInThemes.forEach { theme ->
                ThemeOptionRow(
                    name = theme.name,
                    description = null,
                    previewColors = if (darkTheme) theme.darkScheme else theme.lightScheme,
                    selected = Settings.theme == theme.id,
                    onClick = {
                        val oldTheme = currentTheme.value
                        Settings.theme = theme.id
                        DefaultScope.launch { Events.publish(AppEvent.ThemeChanged(theme, oldTheme)) }
                    },
                )
            }
        }

        if (showDayNightBottomSheet.value) {
            DayNightDialog(showBottomSheet = showDayNightBottomSheet, context = context)
        }
    }
}

/** One selectable theme: a miniature scheme preview, the name and a check mark when it is applied. */
@Composable
private fun ThemeOptionRow(
    name: String,
    description: String?,
    previewColors: ColorScheme,
    selected: Boolean,
    onClick: () -> Unit,
) {
    Surface(
        shape = XyzShapes.CardSmall,
        color = if (selected) MaterialTheme.colorScheme.primaryContainer else Color.Transparent,
        contentColor =
            if (selected) {
                MaterialTheme.colorScheme.onPrimaryContainer
            } else {
                MaterialTheme.colorScheme.onSurface
            },
        modifier =
            Modifier.fillMaxWidth()
                .padding(horizontal = 8.dp, vertical = 4.dp)
                .selectable(selected = selected, role = Role.RadioButton, onClick = onClick)
                .pressScale(),
    ) {
        Row(
            modifier = Modifier.fillMaxWidth().padding(horizontal = 12.dp, vertical = 10.dp),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(14.dp),
        ) {
            ThemePreview(colors = previewColors)
            Column(modifier = Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(2.dp)) {
                Text(text = name, style = MaterialTheme.typography.titleMedium, fontWeight = FontWeight.Bold)
                if (!description.isNullOrBlank()) {
                    Text(
                        text = description,
                        style = MaterialTheme.typography.bodyMedium,
                        color =
                            if (selected) {
                                MaterialTheme.colorScheme.onPrimaryContainer.copy(alpha = 0.78f)
                            } else {
                                MaterialTheme.colorScheme.onSurfaceVariant
                            },
                    )
                }
            }
            if (selected) {
                Surface(
                    shape = CircleShape,
                    color = MaterialTheme.colorScheme.primary,
                    contentColor = MaterialTheme.colorScheme.onPrimary,
                    modifier = Modifier.size(28.dp),
                ) {
                    Box(contentAlignment = Alignment.Center) {
                        Icon(
                            imageVector = Icons.Rounded.Check,
                            contentDescription = null,
                            modifier = Modifier.size(18.dp),
                        )
                    }
                }
            }
        }
    }
}

/** A compact preview of a theme's background, containers and three accent roles. */
@Composable
private fun ThemePreview(colors: ColorScheme, modifier: Modifier = Modifier) {
    Surface(
        modifier = modifier.size(width = 64.dp, height = 52.dp),
        shape = RoundedCornerShape(16.dp),
        color = colors.background,
        border = BorderStroke(1.dp, colors.outlineVariant.copy(alpha = 0.7f)),
    ) {
        Column(
            modifier = Modifier.fillMaxSize().padding(8.dp),
            verticalArrangement = Arrangement.spacedBy(6.dp),
        ) {
            Row(horizontalArrangement = Arrangement.spacedBy(4.dp)) {
                Box(Modifier.size(12.dp).clip(CircleShape).background(colors.primary))
                Box(Modifier.size(12.dp).clip(CircleShape).background(colors.secondary))
                Box(Modifier.size(12.dp).clip(CircleShape).background(colors.tertiary))
            }
            Box(
                modifier =
                    Modifier.fillMaxWidth()
                        .height(10.dp)
                        .clip(XyzShapes.Pill)
                        .background(colors.surfaceContainerHighest),
            )
        }
    }
}

private fun modeLabel(context: Context, mode: Int): String =
    context.getString(
        when (mode) {
            AppCompatDelegate.MODE_NIGHT_NO -> strings.light_mode
            AppCompatDelegate.MODE_NIGHT_YES -> strings.dark_mode
            else -> strings.auto_mode
        },
    )

@Composable
fun DayNightDialog(showBottomSheet: MutableState<Boolean>, context: Context) {
    var selectedMode by remember { mutableIntStateOf(Settings.theme_mode) }

    val modes =
        listOf(
            AppCompatDelegate.MODE_NIGHT_NO,
            AppCompatDelegate.MODE_NIGHT_YES,
            AppCompatDelegate.MODE_NIGHT_FOLLOW_SYSTEM,
        )
    val modeLabels = modes.map { mode ->
        context.getString(
            when (mode) {
                AppCompatDelegate.MODE_NIGHT_NO -> strings.light_mode
                AppCompatDelegate.MODE_NIGHT_YES -> strings.dark_mode
                else -> strings.auto_mode
            },
        )
    }

    fun applyMode(mode: Int) {
        selectedMode = mode
        Settings.theme_mode = mode
        AppCompatDelegate.setDefaultNightMode(mode)
        // Day/night flips the resolved scheme (and thus the notification accent) without changing the theme id.
        DefaultScope.launch {
            Events.publish(AppEvent.ThemeChanged(currentTheme.value, currentTheme.value))
        }
    }

    ModalBottomSheet(
        onDismissRequest = { showBottomSheet.value = false },
        shape = XyzShapes.Sheet,
        containerColor = MaterialTheme.colorScheme.surfaceContainerLow,
    ) {
        Column(
            modifier = Modifier.fillMaxWidth().padding(start = 24.dp, end = 24.dp, bottom = 32.dp),
            verticalArrangement = Arrangement.spacedBy(12.dp),
        ) {
            Text(
                text = stringResource(id = strings.theme_mode),
                style = MaterialTheme.typography.headlineSmall,
            )
            Text(
                text = stringResource(id = strings.theme_mode_desc),
                style = MaterialTheme.typography.bodyMedium,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
            )
            Spacer(modifier = Modifier.height(4.dp))
            Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                modes.forEachIndexed { index, mode ->
                    FilledTonalToggleButton(
                        checked = selectedMode == mode,
                        onCheckedChange = { applyMode(mode) },
                        modifier = Modifier.weight(1f),
                    ) {
                        Text(text = modeLabels[index], maxLines = 1)
                    }
                }
            }
            Spacer(modifier = Modifier.height(4.dp))
            Button(
                onClick = { showBottomSheet.value = false },
                modifier = Modifier.fillMaxWidth().height(52.dp),
            ) {
                Text(text = stringResource(strings.ok), style = MaterialTheme.typography.titleMedium)
            }
        }
    }
}
