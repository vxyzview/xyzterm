package com.xyzterm.components

import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.padding
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.role
import androidx.compose.ui.semantics.selected
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.dp
import com.xyzterm.components.compose.m3.XyzButton
import com.xyzterm.components.compose.m3.XyzDialog
import com.xyzterm.components.compose.m3.XyzRadio
import com.xyzterm.components.compose.m3.XyzTextButton
import com.xyzterm.components.compose.preferences.base.PreferenceTemplate
import com.xyzterm.components.compose.utils.XyzShapes
import com.xyzterm.resources.getString
import com.xyzterm.resources.strings

/** A Preference that shows a list of options in a dialog when clicked. */
@Composable
fun <T> PreferenceList(
    label: String,
    description: String?,
    items: List<Pair<T, String>>, // T to String Resource ID
    selectedItem: T,
    onItemSelected: (T) -> Unit,
    modifier: Modifier = Modifier,
    enabled: Boolean = true,
) {
    var showDialog by remember { mutableStateOf(false) }

    SettingsItem(
        modifier = modifier,
        label = label,
        description = description,
        showSwitch = false,
        default = false,
        sideEffect = { showDialog = true },
        isEnabled = enabled,
    )

    if (showDialog) {
        var tempSelectedItem by remember { mutableStateOf(selectedItem) }

        XyzDialog(
            onDismissRequest = { showDialog = false },
            title = label,
            content = {
                items.forEachIndexed { index, (item, string) ->
                    val selected = tempSelectedItem == item
                    PreferenceTemplate(
                        modifier =
                            Modifier.clickable { tempSelectedItem = item }
                                .semantics {
                                    role = Role.RadioButton
                                    this.selected = selected
                                },
                        shape = XyzShapes.segmentedItem(index, items.size),
                        containerColor =
                            if (selected) {
                                MaterialTheme.colorScheme.primaryContainer
                            } else {
                                MaterialTheme.colorScheme.surfaceContainer
                            },
                        title = {
                            Text(
                                text = string,
                                color =
                                    if (selected) {
                                        MaterialTheme.colorScheme.onPrimaryContainer
                                    } else {
                                        MaterialTheme.colorScheme.onSurface
                                    },
                            )
                        },
                        startWidget = { XyzRadio(selected = selected) },
                        verticalPadding = 12.dp,
                    )
                }
            },
            buttons = {
                XyzTextButton(
                    text = strings.cancel.getString(),
                    onClick = { showDialog = false },
                )
                XyzButton(
                    text = strings.apply.getString(),
                    onClick = {
                        showDialog = false
                        onItemSelected(tempSelectedItem)
                    },
                    modifier = Modifier.padding(start = 8.dp),
                )
            },
        )
    }
}
