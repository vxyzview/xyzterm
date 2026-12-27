package com.xyzterm.components.compose.m3

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.material3.MaterialTheme
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.unit.dp

/** The board's 20 dp radio indicator: 2 dp ring plus a 10 dp inner dot when selected. */
@Composable
fun XyzRadio(selected: Boolean, modifier: Modifier = Modifier, enabled: Boolean = true) {
    val primary = MaterialTheme.colorScheme.primary
    val inactive = MaterialTheme.colorScheme.outline
    Box(
        modifier =
            modifier
                .size(20.dp)
                .border(2.dp, if (selected) primary else inactive, CircleShape)
                .then(if (enabled) Modifier else Modifier.alpha(0.38f)),
        contentAlignment = Alignment.Center,
    ) {
        if (selected) {
            Box(modifier = Modifier.size(10.dp).background(primary, CircleShape))
        }
    }
}
