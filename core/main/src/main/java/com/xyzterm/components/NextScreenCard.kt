package com.xyzterm.components

import androidx.annotation.DrawableRes
import androidx.compose.foundation.ExperimentalFoundationApi
import androidx.compose.foundation.combinedClickable
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.size
import androidx.compose.material3.Icon
import androidx.compose.material3.LocalContentColor
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Surface
import androidx.compose.material3.ripple
import androidx.compose.runtime.Composable
import androidx.compose.runtime.remember
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.unit.dp
import androidx.navigation.NavController
import com.xyzterm.activities.settings.SettingsRoutes
import com.xyzterm.components.compose.m3.XyzIconTile
import com.xyzterm.components.compose.preferences.base.PreferenceTemplate
import com.xyzterm.components.compose.utils.XyzShapes
import com.xyzterm.components.compose.utils.pressScale
import com.xyzterm.icons.XyzIcons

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
    startIconTint: Color = LocalContentColor.current,
    tileContainerColor: Color? = null,
    tileContentColor: Color? = null,
) {
    NextScreenCard(
        modifier = modifier,
        label = label,
        description = description,
        isEnabled = isEnabled,
        icon = icon,
        iconRes = iconRes,
        startIconTint = startIconTint,
        tileContainerColor = tileContainerColor,
        tileContentColor = tileContentColor,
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
    startIconTint: Color = LocalContentColor.current,
    tileContainerColor: Color? = null,
    tileContentColor: Color? = null,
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
        title = { androidx.compose.material3.Text(text = label) },
        description = { description?.let { androidx.compose.material3.Text(text = it) } },
        enabled = isEnabled,
        endWidget = {
            Icon(
                imageVector = XyzIcons.ChevronRight,
                contentDescription = null,
                tint = MaterialTheme.colorScheme.onSurfaceVariant,
                modifier = Modifier.size(22.dp),
            )
        },
        startWidget =
            when {
                icon != null -> {
                    {
                        XyzIconTile(
                            icon = icon,
                            containerColor = tileContainerColor ?: MaterialTheme.colorScheme.secondaryContainer,
                            contentColor = tileContentColor ?: MaterialTheme.colorScheme.onSecondaryContainer,
                        )
                    }
                }
                iconRes != null -> {
                    {
                        Surface(
                            modifier = Modifier.size(40.dp),
                            shape = XyzShapes.cookieShape(),
                            color = tileContainerColor ?: MaterialTheme.colorScheme.secondaryContainer,
                            contentColor = tileContentColor ?: MaterialTheme.colorScheme.onSecondaryContainer,
                        ) {
                            Box(contentAlignment = androidx.compose.ui.Alignment.Center) {
                                Icon(
                                    painter = painterResource(id = iconRes),
                                    contentDescription = null,
                                    tint = tileContentColor ?: MaterialTheme.colorScheme.onSecondaryContainer,
                                    modifier = Modifier.size(20.dp),
                                )
                            }
                        }
                    }
                }
                else -> null
            },
    )
}
