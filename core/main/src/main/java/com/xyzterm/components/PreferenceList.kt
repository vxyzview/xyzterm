package com.xyzterm.components

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Button
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.RadioButton
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.role
import androidx.compose.ui.semantics.selected
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.dp
import com.xyzterm.components.compose.utils.XyzShapes
import com.xyzterm.components.compose.utils.cardBorder
import com.xyzterm.components.compose.utils.pressScale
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
    val selectedLabel = items.firstOrNull { it.first == selectedItem }?.second

    SettingsItem(
        modifier = modifier,
        label = label,
        description = description,
        showSwitch = false,
        default = false,
        sideEffect = { showDialog = true },
        isEnabled = enabled,
        endWidget = {
            selectedLabel?.let {
                Surface(
                    shape = XyzShapes.Pill,
                    color = MaterialTheme.colorScheme.secondaryContainer,
                    contentColor = MaterialTheme.colorScheme.onSecondaryContainer,
                ) {
                    Text(
                        text = it,
                        style = MaterialTheme.typography.labelLarge,
                        modifier = Modifier.padding(horizontal = 12.dp, vertical = 6.dp),
                        maxLines = 1,
                    )
                }
            }
        },
    )

    if (showDialog) {
        var tempSelectedItem by remember { mutableStateOf(selectedItem) }

        AlertDialog(
            onDismissRequest = { showDialog = false },
            shape = XyzShapes.Dialog,
            containerColor = MaterialTheme.colorScheme.surfaceContainerHigh,
            title = {
                Text(
                    text = label,
                    style = MaterialTheme.typography.headlineSmall,
                )
            },
            text = {
                Column(verticalArrangement = Arrangement.spacedBy(6.dp)) {
                    items.forEach { (item, string) ->
                        val isSelected = tempSelectedItem == item
                        Surface(
                            onClick = { tempSelectedItem = item },
                            modifier =
                                Modifier.fillMaxWidth()
                                    .semantics {
                                        role = Role.RadioButton
                                        selected = isSelected
                                    }
                                    .pressScale(),
                            shape = XyzShapes.CardSmall,
                            color =
                                if (isSelected) {
                                    MaterialTheme.colorScheme.primaryContainer
                                } else {
                                    MaterialTheme.colorScheme.surfaceContainer
                                },
                            contentColor =
                                if (isSelected) {
                                    MaterialTheme.colorScheme.onPrimaryContainer
                                } else {
                                    MaterialTheme.colorScheme.onSurface
                                },
                            border = if (isSelected) null else cardBorder(),
                        ) {
                            Row(
                                modifier = Modifier.fillMaxWidth().padding(horizontal = 12.dp, vertical = 6.dp),
                                verticalAlignment = Alignment.CenterVertically,
                                horizontalArrangement = Arrangement.spacedBy(8.dp),
                            ) {
                                RadioButton(selected = isSelected, onClick = null)
                                Text(
                                    text = string,
                                    style = MaterialTheme.typography.titleSmall,
                                    modifier = Modifier.weight(1f),
                                )
                            }
                        }
                    }
                }
            },
            confirmButton = {
                Button(
                    onClick = {
                        showDialog = false
                        onItemSelected(tempSelectedItem)
                    },
                ) {
                    Text(text = strings.apply.getString())
                }
            },
            dismissButton = {
                TextButton(onClick = { showDialog = false }) { Text(text = strings.cancel.getString()) }
            },
        )
    }
}
