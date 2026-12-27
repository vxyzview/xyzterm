package com.xyzterm.components.compose.preferences.base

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

import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.requiredWidth
import androidx.compose.material3.LocalContentColor
import androidx.compose.material3.LocalTextStyle
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Surface
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.graphics.Shape
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import com.xyzterm.components.compose.m3.rowDescription
import com.xyzterm.components.compose.m3.rowTitle
import com.xyzterm.components.compose.utils.XyzShapes
import com.xyzterm.components.compose.utils.addIf
import com.xyzterm.components.compose.utils.cardBorder

/**
 * A template used to create most preference-related components in the Preference UI.
 *
 * Rows are 64 dp tall (14 dp vertical padding), 16 dp horizontal padding, with a 16 dp gap between the leading tile,
 * the text block and the trailing widget. The default [shape] is the 6 dp inner corner of a segmented list; the
 * enclosing [PreferenceGroup] clips the outer 24 dp corners.
 */
@Composable
fun PreferenceTemplate(
    title: @Composable () -> Unit,
    modifier: Modifier = Modifier,
    containerModifier: Modifier = Modifier,
    contentModifier: Modifier = Modifier,
    enabled: Boolean = true,
    applyPaddings: Boolean = true,
    horizontalPadding: Dp = 16.dp,
    verticalPadding: Dp = 14.dp,
    verticalAlignment: Alignment.Vertical = Alignment.CenterVertically,
    carded: Boolean = true,
    shape: Shape = XyzShapes.ListItem,
    containerColor: androidx.compose.ui.graphics.Color = MaterialTheme.colorScheme.surfaceContainer,
    description: @Composable () -> Unit = {},
    startWidget: (@Composable () -> Unit)? = null,
    endWidget: (@Composable () -> Unit)? = null,
) {
    val row: @Composable () -> Unit = {
        Row(
            verticalAlignment = verticalAlignment,
            modifier =
                modifier
                    .heightIn(min = if (carded) 64.dp else 0.dp)
                    .semantics(mergeDescendants = true) {}
                    .fillMaxWidth()
                    .addIf(applyPaddings) { padding(horizontal = horizontalPadding, vertical = verticalPadding) },
        ) {
            startWidget?.let {
                startWidget()
                if (applyPaddings) {
                    Spacer(modifier = Modifier.requiredWidth(16.dp))
                }
            }
            Row(
                modifier = contentModifier.weight(1f).addIf(!enabled) { alpha(0.38f) },
                verticalAlignment = verticalAlignment,
            ) {
                Column(Modifier.weight(1f)) {
                    CompositionLocalProvider(
                        LocalContentColor provides MaterialTheme.colorScheme.onSurface,
                        LocalTextStyle provides MaterialTheme.typography.rowTitle,
                    ) {
                        title()
                    }
                    CompositionLocalProvider(
                        LocalContentColor provides MaterialTheme.colorScheme.onSurfaceVariant,
                        LocalTextStyle provides MaterialTheme.typography.rowDescription,
                    ) {
                        description()
                    }
                }
            }
            endWidget?.let {
                if (applyPaddings) {
                    Spacer(modifier = Modifier.requiredWidth(12.dp))
                }
                endWidget()
            }
        }
    }

    if (carded) {
        Surface(
            modifier = containerModifier.fillMaxWidth(),
            shape = shape,
            color = containerColor,
            border = cardBorder(),
        ) {
            row()
        }
    } else {
        Column { row() }
    }
}
