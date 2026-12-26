package com.xyzterm.components

import androidx.annotation.DrawableRes
import androidx.compose.foundation.ExperimentalFoundationApi
import androidx.compose.foundation.combinedClickable
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.rounded.KeyboardArrowRight
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.ripple
import androidx.compose.runtime.Composable
import androidx.compose.runtime.remember
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.navigation.NavController
import com.xyzterm.activities.settings.SettingsRoutes
import com.xyzterm.components.compose.preferences.base.PreferenceTemplate
import com.xyzterm.components.compose.utils.XyzShapes
import com.xyzterm.components.compose.utils.pressScale

@OptIn(ExperimentalFoundationApi::class)
@Composable
fun NextScreenCard(
    modifier: Modifier = Modifier,
    navController: NavController,
    label: String,
    description: String? = null,
    route: SettingsRoutes,
    isEnabled: Boolean = true,
    icon: ImageVector? = null,
    @DrawableRes iconRes: Int? = null,
    startIconTint: Color = Color.Unspecified,
) {
    NextScreenCard(
        modifier = modifier,
        label = label,
        description = description,
        isEnabled = isEnabled,
        icon = icon,
        iconRes = iconRes,
        startIconTint = startIconTint,
        onClick = {
            // Unregistered route must never crash.
            try {
                navController.navigate(route.route) {
                    // Rapid taps must not stack duplicate destinations; single-top
                    // keeps the back stack clean so a popped screen can't linger as a
                    // ghost layer over the previous one.
                    launchSingleTop = true
                }
            } catch (e: Exception) {}
        },
    )
}

@OptIn(ExperimentalFoundationApi::class)
@Composable
fun NextScreenCard(
    modifier: Modifier = Modifier,
    label: String,
    description: String? = null,
    onClick: () -> Unit,
    isEnabled: Boolean = true,
    icon: ImageVector? = null,
    @DrawableRes iconRes: Int? = null,
    startIconTint: Color = Color.Unspecified,
) {
    PreferenceTemplate(
        modifier =
            modifier
                .combinedClickable(
                    enabled = isEnabled,
                    indication = ripple(),
                    interactionSource = remember { MutableInteractionSource() },
                    onClick = onClick,
                )
                .pressScale(enabled = isEnabled),
        contentModifier = Modifier.fillMaxHeight(),
        horizontalPadding = 20.dp,
        verticalPadding = 14.dp,
        title = { Text(fontWeight = FontWeight.Bold, text = label) },
        description = { description?.let { Text(text = it) } },
        enabled = isEnabled,
        endWidget = {
            Icon(
                modifier = Modifier.padding(start = 8.dp),
                imageVector = Icons.AutoMirrored.Rounded.KeyboardArrowRight,
                contentDescription = null,
                tint = MaterialTheme.colorScheme.onSurfaceVariant,
            )
        },
        startWidget = {
            if (icon != null || iconRes != null) {
                val tint =
                    if (startIconTint == Color.Unspecified) MaterialTheme.colorScheme.onSecondaryContainer
                    else startIconTint
                Surface(
                    modifier = Modifier.size(44.dp),
                    shape = XyzShapes.cookieShape(),
                    color = MaterialTheme.colorScheme.secondaryContainer,
                ) {
                    Box(contentAlignment = Alignment.Center) {
                        if (icon != null) {
                            Icon(
                                modifier = Modifier.size(22.dp),
                                imageVector = icon,
                                tint = tint,
                                contentDescription = null,
                            )
                        } else if (iconRes != null) {
                            Icon(
                                painter = painterResource(id = iconRes),
                                contentDescription = null,
                                modifier = Modifier.size(22.dp),
                                tint = tint,
                            )
                        }
                    }
                }
            }
        },
    )
}
