package com.xyzterm.settings.about

import android.content.Intent
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.core.content.pm.PackageInfoCompat
import androidx.core.net.toUri
import coil3.compose.AsyncImage
import com.xyzterm.BuildConfig
import com.xyzterm.components.SettingsItem
import com.xyzterm.components.compose.m3.XyzIconTile
import com.xyzterm.components.compose.m3.pageTitle
import com.xyzterm.components.compose.preferences.base.PreferenceGroup
import com.xyzterm.components.compose.preferences.base.PreferenceLayout
import com.xyzterm.components.compose.preferences.base.PreferenceTemplate
import com.xyzterm.icons.XyzIcons
import com.xyzterm.resources.getString
import com.xyzterm.resources.strings
import com.xyzterm.settings.Preference
import com.xyzterm.utils.copyToClipboard
import com.xyzterm.utils.getPackageInfoCompat
import com.xyzterm.utils.okHttpClient
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext
import okhttp3.Request
import org.json.JSONObject

private const val STARS_KEY = "github_stars"
private const val STARS_TIME_KEY = "github_stars_fetched_at"
private const val STARS_TTL_MS = 24 * 60 * 60 * 1000L

@Composable
fun AboutScreen() {
    val context = LocalContext.current
    val pm = context.packageManager
    val appIcon = remember { runCatching { pm.getApplicationIcon(context.packageName) }.getOrNull() }
    val packageInfo = remember { pm.getPackageInfoCompat(context.packageName, 0) }
    val versionName = packageInfo.versionName
    val versionCode = PackageInfoCompat.getLongVersionCode(packageInfo)

    PreferenceLayout(label = stringResource(id = strings.about), backArrowVisible = true) {
        Column(
            horizontalAlignment = Alignment.CenterHorizontally,
            verticalArrangement = Arrangement.spacedBy(6.dp),
            modifier = Modifier.fillMaxWidth().padding(top = 4.dp, bottom = 10.dp),
        ) {
            Surface(
                shape = com.xyzterm.components.compose.utils.XyzShapes.heroShape(),
                color = MaterialTheme.colorScheme.primaryContainer,
                contentColor = MaterialTheme.colorScheme.onPrimaryContainer,
                modifier = Modifier.size(148.dp),
            ) {
                Box(contentAlignment = Alignment.Center) {
                    if (appIcon != null) {
                        AsyncImage(
                            model = appIcon,
                            contentDescription = null,
                            modifier = Modifier.size(92.dp),
                        )
                    } else {
                        Icon(
                            imageVector = XyzIcons.Terminal,
                            contentDescription = null,
                            modifier = Modifier.size(48.dp),
                        )
                    }
                }
            }

            Text(
                text = stringResource(strings.app_name),
                style = MaterialTheme.typography.pageTitle,
                modifier = Modifier.padding(top = 10.dp),
            )

            Surface(
                shape = com.xyzterm.components.compose.utils.XyzShapes.Pill,
                color = MaterialTheme.colorScheme.secondaryContainer,
                contentColor = MaterialTheme.colorScheme.onSecondaryContainer,
            ) {
                Box(
                    modifier = Modifier.padding(horizontal = 14.dp).height(28.dp),
                    contentAlignment = Alignment.Center,
                ) {
                    Text(
                        text = versionName.toString(),
                        style = MaterialTheme.typography.labelLarge,
                        fontWeight = FontWeight.ExtraBold,
                    )
                }
            }
        }

        PreferenceGroup(heading = stringResource(strings.developer)) {
            PreferenceTemplate(
                title = { Text(text = stringResource(strings.developer_name), maxLines = 1) },
                startWidget = {
                    XyzIconTile(
                        icon = com.xyzterm.icons.XyzIcons.Person,
                        size = 40.dp,
                        iconSize = 20.dp,
                        containerColor = MaterialTheme.colorScheme.primaryContainer,
                        contentColor = MaterialTheme.colorScheme.onPrimaryContainer,
                    )
                },
            )

            SettingsItem(
                label = stringResource(id = strings.github),
                description = "vxyzview/xyzterm",
                isEnabled = true,
                showSwitch = false,
                default = false,
                icon = com.xyzterm.icons.XyzIcons.Code,
                endWidget = {
                    Icon(
                        imageVector = com.xyzterm.icons.XyzIcons.OpenInNew,
                        contentDescription = null,
                        tint = MaterialTheme.colorScheme.onSurfaceVariant,
                        modifier = Modifier.size(22.dp),
                    )
                },
                sideEffect = {
                    val url = "https://github.com/vxyzview/xyzterm"
                    val intent = Intent(Intent.ACTION_VIEW).apply { data = url.toUri() }
                    context.startActivity(intent)
                },
            )
        }

        PreferenceGroup(heading = stringResource(strings.build_info)) {
            BuildInfoRow(
                label = stringResource(id = strings.version),
                value = versionName.toString(),
                onClick = { copyToClipboard(versionName.toString()) },
            )
            BuildInfoRow(
                label = stringResource(id = strings.version_code),
                value = versionCode.toString(),
                onClick = { copyToClipboard(versionCode.toString()) },
            )
            BuildInfoRow(
                label = stringResource(id = strings.git_commit),
                value = BuildConfig.GIT_SHORT_COMMIT_HASH,
                onClick = { copyToClipboard(BuildConfig.GIT_SHORT_COMMIT_HASH) },
            )
        }

        Text(
            text = stringResource(strings.tap_to_copy),
            style = MaterialTheme.typography.bodySmall.copy(fontSize = 12.5.sp, lineHeight = 18.sp),
            color = MaterialTheme.colorScheme.onSurfaceVariant,
            modifier = Modifier.padding(start = 28.dp, end = 28.dp, top = 8.dp),
        )

        PreferenceGroup(heading = stringResource(strings.community)) {
            val stars = remember { mutableStateOf(Preference.getString(STARS_KEY, strings.loading.getString())) }
            val loading = remember { mutableStateOf(true) }

            LaunchedEffect(Unit) {
                // Cached for a day: opening About shouldn't make a network call
                // every time, and the count isn't time-sensitive.
                val cached = Preference.getString(STARS_KEY, "")
                val fresh = System.currentTimeMillis() - Preference.getLong(STARS_TIME_KEY, 0L) < STARS_TTL_MS
                if (cached.isNotEmpty() && fresh) {
                    loading.value = false
                    return@LaunchedEffect
                }
                val client = okHttpClient
                val url = "https://api.github.com/repos/vxyzview/xyzterm"
                val request = Request.Builder().url(url).build()

                withContext(Dispatchers.IO) {
                    try {
                        client.newCall(request).execute().use { response ->
                            if (response.isSuccessful) {
                                val jsonBody = response.body.string()
                                val json = JSONObject(jsonBody)
                                val count = json.getInt("stargazers_count")
                                val value = count.toString()

                                Preference.setString(STARS_KEY, value)
                                Preference.setLong(STARS_TIME_KEY, System.currentTimeMillis())
                                withContext(Dispatchers.Main) {
                                    stars.value = value
                                    loading.value = false
                                }
                            } else {
                                withContext(Dispatchers.Main) {
                                    stars.value = strings.error.getString()
                                    loading.value = false
                                }
                            }
                        }
                    } catch (e: Exception) {
                        withContext(Dispatchers.Main) {
                            stars.value = e.message ?: strings.api_error.getString()
                            loading.value = false
                        }
                    }
                }
            }

            PreferenceTemplate(
                title = { Text(text = stringResource(strings.github_stars)) },
                description = {
                    Text(
                        text = stars.value,
                        fontFamily = FontFamily.Monospace,
                        style = MaterialTheme.typography.labelMedium,
                    )
                },
                startWidget = {
                    XyzIconTile(
                        icon = com.xyzterm.icons.XyzIcons.Star,
                        size = 40.dp,
                        iconSize = 20.dp,
                        containerColor = MaterialTheme.colorScheme.tertiaryContainer,
                        contentColor = MaterialTheme.colorScheme.onTertiaryContainer,
                    )
                },
                endWidget = {
                    if (loading.value) {
                        CircularProgressIndicator(modifier = Modifier.size(20.dp), strokeWidth = 2.dp)
                    }
                },
            )

            SettingsItem(
                label = stringResource(id = strings.github),
                description = stringResource(id = strings.github_desc),
                isEnabled = true,
                showSwitch = false,
                default = false,
                icon = com.xyzterm.icons.XyzIcons.Code,
                endWidget = {
                    Icon(
                        imageVector = com.xyzterm.icons.XyzIcons.OpenInNew,
                        contentDescription = null,
                        tint = MaterialTheme.colorScheme.onSurfaceVariant,
                        modifier = Modifier.size(22.dp),
                    )
                },
                sideEffect = {
                    val url = "https://github.com/vxyzview/xyzterm"
                    val intent = Intent(Intent.ACTION_VIEW).apply { data = url.toUri() }
                    context.startActivity(intent)
                },
            )
        }
    }
}

@Composable
private fun BuildInfoRow(
    label: String,
    value: String,
    onClick: () -> Unit,
) {
    PreferenceTemplate(
        modifier = Modifier.clickable(onClick = onClick),
        title = { Text(text = label) },
        description = {
            Text(
                text = value,
                style = MaterialTheme.typography.bodySmall.copy(fontSize = 12.sp, lineHeight = 18.sp),
            )
        },
        endWidget = {
            Icon(
                imageVector = com.xyzterm.icons.XyzIcons.Copy,
                contentDescription = null,
                tint = MaterialTheme.colorScheme.onSurfaceVariant,
                modifier = Modifier.size(20.dp),
            )
        },
    )
}
