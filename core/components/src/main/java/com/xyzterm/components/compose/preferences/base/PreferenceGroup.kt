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

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.dp
import com.xyzterm.components.compose.m3.sectionHeading
import com.xyzterm.components.compose.utils.XyzShapes

/**
 * A section heading and a segmented list of rows.
 *
 * The list has a 12 dp side margin and a 2 dp gap between rows; it is clipped to 24 dp so the first and last rows get
 * outer 24 dp corners while the rows themselves keep 6 dp inner corners.
 */
@Composable
fun PreferenceGroup(
    modifier: Modifier = Modifier,
    heading: String? = null,
    description: String? = null,
    showDescription: Boolean = true,
    content: @Composable () -> Unit,
) {
    Column(modifier = modifier) {
        PreferenceGroupHeading(heading)
        Column(
            modifier = Modifier.fillMaxWidth().padding(horizontal = 12.dp).clip(XyzShapes.SegmentOuter),
            verticalArrangement = Arrangement.spacedBy(2.dp),
        ) {
            content()
        }
        PreferenceGroupDescription(description = description, showDescription = showDescription)
    }
}

@Composable
fun PreferenceGroupHeading(heading: String?, modifier: Modifier = Modifier) {
    if (heading != null) {
        Text(
            text = heading,
            style = MaterialTheme.typography.sectionHeading,
            color = MaterialTheme.colorScheme.primary,
            modifier =
                modifier.fillMaxWidth().padding(start = 28.dp, end = 28.dp, top = 18.dp, bottom = 8.dp).semantics {
                    this.heading()
                },
        )
    }
}

@Composable
fun PreferenceGroupDescription(
    modifier: Modifier = Modifier,
    description: String? = null,
    showDescription: Boolean = true,
) {
    description?.let {
        ExpandAndShrink(modifier = modifier, visible = showDescription) {
            Column(modifier = Modifier.padding(start = 28.dp, end = 28.dp, top = 8.dp)) {
                Text(
                    text = it,
                    style = MaterialTheme.typography.bodySmall,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                )
            }
        }
    }
}
