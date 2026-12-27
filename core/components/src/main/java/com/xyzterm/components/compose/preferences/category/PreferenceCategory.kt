package com.xyzterm.components.compose.preferences.category

/*
 * Copyright 2021, Lawnchair.
 *
 * Licensed under the Apache License, Version 2.0 (the "License");
 * you may not use this file except in compliance with the License.
 * You may obtain a copy of the License at
 *
 *     http://www.apache.org/licenses/LICENSE-2.0
 *
 * Unless required by applicable law or agreed to in writing, software
 * distributed under the License is distributed on an "AS IS" BASIS,
 * WITHOUT WARRANTIES OR CONDITIONS OF ANY KIND, either express or implied.
 * See the License for the specific language governing permissions and
 * limitations under the License.
 */

import androidx.annotation.DrawableRes
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.size
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.role
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.dp
import com.xyzterm.components.compose.m3.XyzIconTile
import com.xyzterm.components.compose.preferences.base.PreferenceTemplate
import com.xyzterm.components.compose.utils.pressScale

/**
 * A tappable settings category row: 40 dp cookie icon tile, title/description and an optional trailing widget.
 *
 * [tileContainerColor] / [tileContentColor] let a screen pick a role accent (e.g. tertiary for Themes, error for
 * Support) while keeping the same tile.
 */
@Composable
fun PreferenceCategory(
    modifier: Modifier = Modifier,
    label: String,
    @DrawableRes iconResource: Int? = null,
    icon: ImageVector? = null,
    onNavigate: () -> Unit,
    isSelected: Boolean = false,
    description: String? = null,
    endWidget: (@Composable () -> Unit)? = null,
    startWidget: (@Composable () -> Unit)? = null,
    tileContainerColor: Color? =
        if (isSelected) {
            MaterialTheme.colorScheme.primaryContainer
        } else {
            MaterialTheme.colorScheme.secondaryContainer
        },
    tileContentColor: Color? =
        if (isSelected) {
            MaterialTheme.colorScheme.onPrimaryContainer
        } else {
            MaterialTheme.colorScheme.onSecondaryContainer
        },
    enabled: Boolean = true,
) {
    PreferenceTemplate(
        modifier =
            modifier
                .semantics { role = Role.Button }
                .clickable(enabled = enabled) { onNavigate() }
                .pressScale(
                    enabled = enabled,
                ),
        title = {
            Text(
                text = label,
                color = if (isSelected) MaterialTheme.colorScheme.primary else MaterialTheme.colorScheme.onSurface,
            )
        },
        description = {
            if (description != null) {
                Text(text = description)
            }
        },
        startWidget = {
            if (startWidget != null) {
                startWidget()
            } else if (iconResource != null && icon == null) {
                // Legacy drawable icons: kept for callers not yet migrated to the stroke set.
                androidx.compose.material3.Surface(
                    modifier = Modifier.size(40.dp),
                    shape = com.xyzterm.components.compose.utils.XyzShapes.cookieShape(),
                    color = tileContainerColor ?: MaterialTheme.colorScheme.secondaryContainer,
                    contentColor = tileContentColor ?: MaterialTheme.colorScheme.onSecondaryContainer,
                ) {
                    Box(contentAlignment = Alignment.Center) {
                        Icon(
                            painter = painterResource(id = iconResource),
                            contentDescription = null,
                            modifier = Modifier.size(20.dp),
                            tint = tileContentColor ?: MaterialTheme.colorScheme.onSecondaryContainer,
                        )
                    }
                }
            } else {
                XyzIconTile(
                    icon = icon ?: com.xyzterm.icons.XyzIcons.Terminal,
                    size = 40.dp,
                    iconSize = 20.dp,
                    containerColor = tileContainerColor ?: MaterialTheme.colorScheme.secondaryContainer,
                    contentColor = tileContentColor ?: MaterialTheme.colorScheme.onSecondaryContainer,
                )
            }
        },
        endWidget = { endWidget?.let { it() } },
        enabled = enabled,
    )
}
