package com.xyzterm.components

import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.tooling.preview.Preview
import com.xyzterm.activities.settings.DisclaimerScreen
import com.xyzterm.theme.XyzTheme

@Preview(name = "Setup card", showBackground = true)
@Composable
private fun SetupCardPreview() {
    XyzTheme(darkTheme = true, dynamicColor = false) {
        SetupCard {
            Text(text = "Flat tonal card")
            Text(text = "Material You, no gradients")
        }
    }
}

@Preview(name = "Progress line", showBackground = true)
@Composable
private fun SetupProgressLinePreview() {
    XyzTheme(darkTheme = true, dynamicColor = false) { SetupProgressLine(step = 2) }
}

@Preview(name = "Terms", showBackground = true)
@Composable
private fun DisclaimerScreenPreview() {
    XyzTheme(darkTheme = true, dynamicColor = false) { DisclaimerScreen(onAccept = {}, onDecline = {}) }
}
