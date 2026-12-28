package com.xyzterm.crashhandler

import android.content.Context
import android.content.Intent
import android.os.Build
import android.os.Bundle
import android.os.Process
import androidx.activity.ComponentActivity
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.selection.SelectionContainer
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.filled.Close
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Scaffold
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.remember
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.core.content.pm.PackageInfoCompat
import com.xyzterm.BuildConfig
import com.xyzterm.components.compose.m3.XyzIconTile
import com.xyzterm.components.compose.m3.XyzPressableSurface
import com.xyzterm.components.compose.utils.XyzShapes
import com.xyzterm.crashhandler.CrashHandler.logErrorOrExit
import com.xyzterm.icons.XyzIcons
import com.xyzterm.resources.strings
import com.xyzterm.theme.XyzTheme
import com.xyzterm.utils.AppDialogHost
import com.xyzterm.utils.SourceCodeProvider
import com.xyzterm.utils.copyToClipboard
import com.xyzterm.utils.getPackageInfoCompat
import com.xyzterm.utils.openUrl
import com.xyzterm.utils.origin
import java.io.PrintWriter
import java.io.StringWriter
import java.net.URLEncoder
import java.nio.charset.StandardCharsets
import java.security.MessageDigest
import java.security.cert.CertificateFactory
import java.security.cert.X509Certificate
import java.text.SimpleDateFormat
import java.util.Date
import kotlin.system.exitProcess

class CrashActivity : ComponentActivity() {
    companion object {
        fun Context.isModified(): Boolean {
            val signatures =
                if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.P) {
                    packageManager
                        .getPackageInfoCompat(packageName, android.content.pm.PackageManager.GET_SIGNING_CERTIFICATES)
                        .signingInfo
                        ?.apkContentsSigners
                } else {
                    // The app itself requires API 29; older library consumers cannot verify signatures.
                    null
                }

            if (signatures == null) {
                return true
            }

            for (signature in signatures) {
                val cert =
                    CertificateFactory.getInstance("X.509").generateCertificate(signature.toByteArray().inputStream())
                        as X509Certificate
                val sha256 = MessageDigest.getInstance("SHA-256").digest(cert.encoded)
                val hex = sha256.joinToString(":") { "%02X".format(it) }

                if (hex.equals(assets.open("hash").bufferedReader().use { it.readText() }, ignoreCase = true)) {
                    return false
                }
            }
            return true
        }

        fun start(
            context: Context,
            extensionId: String,
            extensionName: String,
            extensionVersion: String,
            extensionAuthor: String,
            repository: String?,
            error: Throwable,
        ) {
            val intent =
                Intent(context, CrashActivity::class.java).apply {
                    flags = Intent.FLAG_ACTIVITY_NEW_TASK
                    putExtra("is_extension_crash", true)
                    putExtra("extension_id", extensionId)
                    putExtra("extension_name", extensionName)
                    putExtra("extension_version", extensionVersion)
                    putExtra("extension_author", extensionAuthor)
                    putExtra("repository", repository)
                    putExtra("thread", Thread.currentThread().name)
                    putExtra("force_crash", false)
                    putExtra("msg", error.message)

                    var cause = error.cause?.toString() ?: error.toString()
                    val prefix = "java.lang.Throwable:"
                    if (cause.startsWith(prefix)) {
                        cause = cause.removePrefix(prefix)
                    }
                    putExtra("error_cause", cause)

                    val stringWriter = StringWriter()
                    val printWriter = PrintWriter(stringWriter)
                    error.printStackTrace(printWriter)
                    putExtra("stacktrace", stringWriter.toString())
                }
            context.startActivity(intent)
        }
    }

    fun isMainThreadCrashed(): Boolean {
        return intent.getStringExtra("thread").toString().lowercase() == "main"
    }

    @OptIn(ExperimentalMaterial3Api::class)
    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)

        runCatching {
            enableEdgeToEdge()
            val crashText = buildCrashReport()

            setContent {
                val context = LocalContext.current

                XyzTheme {
                    AppDialogHost()

                    val showReport = remember { intent.getBooleanExtra("force_crash", false).not() }
                    val mainThreadCrashed = remember(intent) { isMainThreadCrashed() }

                    Scaffold(
                        topBar = {
                            CrashHeader(
                                onClose = {
                                    if (mainThreadCrashed) {
                                        try {
                                            // Close all activities
                                            finishAffinity()

                                            // Kill the app process
                                            Process.killProcess(Process.myPid())
                                            exitProcess(0)
                                        } catch (e: Exception) {}
                                    } else {
                                        onBackPressedDispatcher.onBackPressed()
                                    }
                                },
                            )
                        },
                    ) { paddingValues ->
                        Box(modifier = Modifier.fillMaxSize().padding(paddingValues)) {
                            Column(modifier = Modifier.fillMaxSize()) {
                                Column(
                                    modifier =
                                        Modifier.fillMaxWidth()
                                            .padding(start = 32.dp, end = 32.dp, top = 16.dp, bottom = 18.dp),
                                    horizontalAlignment = Alignment.CenterHorizontally,
                                    verticalArrangement = Arrangement.spacedBy(14.dp),
                                ) {
                                    XyzIconTile(
                                        icon = XyzIcons.Warning,
                                        size = 104.dp,
                                        iconSize = 48.dp,
                                        shape = XyzShapes.heroShape(),
                                        containerColor = MaterialTheme.colorScheme.errorContainer,
                                        contentColor = MaterialTheme.colorScheme.onErrorContainer,
                                    )
                                    Text(
                                        text = stringResource(strings.unexpected_crash),
                                        style =
                                            MaterialTheme.typography.headlineSmall.copy(
                                                fontSize = 26.sp,
                                                lineHeight = 32.sp,
                                            ),
                                        fontWeight = FontWeight.ExtraBold,
                                    )
                                }
                                Surface(
                                    modifier =
                                        Modifier.fillMaxWidth()
                                            .weight(1f)
                                            .padding(start = 12.dp, end = 12.dp, bottom = 108.dp),
                                    shape = RoundedCornerShape(28.dp),
                                    color = MaterialTheme.colorScheme.surfaceContainerLowest,
                                ) {
                                    SelectionContainer {
                                        Text(
                                            text = crashText,
                                            modifier =
                                                Modifier.fillMaxSize()
                                                    .padding(16.dp)
                                                    .verticalScroll(rememberScrollState()),
                                            fontFamily = FontFamily.Monospace,
                                            fontSize = 11.5.sp,
                                            lineHeight = 17.sp,
                                            color = MaterialTheme.colorScheme.onSurfaceVariant,
                                        )
                                    }
                                }
                            }

                            Surface(
                                modifier = Modifier.align(Alignment.BottomCenter).padding(bottom = 20.dp),
                                shape = RoundedCornerShape(40.dp),
                                color = MaterialTheme.colorScheme.primaryContainer,
                                contentColor = MaterialTheme.colorScheme.onPrimaryContainer,
                                shadowElevation = 8.dp,
                            ) {
                                Row(
                                    modifier = Modifier.padding(8.dp),
                                    horizontalArrangement = Arrangement.spacedBy(6.dp),
                                    verticalAlignment = Alignment.CenterVertically,
                                ) {
                                    XyzPressableSurface(
                                        onClick = {
                                            runCatching { copyToClipboard("crash_report", crashText, true) }
                                                .onFailure { logErrorOrExit(it) }
                                        },
                                        shape = XyzShapes.Pill,
                                        color = Color.Transparent,
                                        contentColor = MaterialTheme.colorScheme.onPrimaryContainer,
                                    ) {
                                        Row(
                                            modifier = Modifier.height(56.dp).padding(horizontal = 24.dp),
                                            verticalAlignment = Alignment.CenterVertically,
                                            horizontalArrangement = Arrangement.spacedBy(8.dp),
                                        ) {
                                            Icon(
                                                imageVector = XyzIcons.Copy,
                                                contentDescription = null,
                                                modifier = Modifier.size(21.dp),
                                            )
                                            Text(
                                                text = stringResource(strings.copy),
                                                style = MaterialTheme.typography.titleMedium.copy(fontSize = 17.sp),
                                                fontWeight = FontWeight.Bold,
                                            )
                                        }
                                    }

                                    if (showReport) {
                                        XyzPressableSurface(
                                            onClick = {
                                                runCatching { reportLogs(crashText, context) }
                                                    .onFailure { logErrorOrExit(it) }
                                            },
                                            shape = XyzShapes.Pill,
                                            color = MaterialTheme.colorScheme.primary,
                                            contentColor = MaterialTheme.colorScheme.onPrimary,
                                        ) {
                                            Row(
                                                modifier = Modifier.height(56.dp).padding(horizontal = 24.dp),
                                                verticalAlignment = Alignment.CenterVertically,
                                                horizontalArrangement = Arrangement.spacedBy(8.dp),
                                            ) {
                                                Icon(
                                                    imageVector = XyzIcons.Send,
                                                    contentDescription = null,
                                                    modifier = Modifier.size(21.dp),
                                                )
                                                Text(
                                                    text = stringResource(strings.report_issue),
                                                    style = MaterialTheme.typography.titleMedium.copy(fontSize = 17.sp),
                                                    fontWeight = FontWeight.Bold,
                                                )
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
            .onFailure {
                logErrorOrExit(it)
                it.printStackTrace()
                try {
                    finishAffinity()
                } catch (e: Exception) {}
                exitProcess(1)
            }
    }

    @Composable
    private fun CrashHeader(onClose: () -> Unit) {
        Row(
            modifier =
                Modifier.fillMaxWidth()
                    .statusBarsPadding()
                    .padding(start = 16.dp, end = 16.dp, top = 16.dp, bottom = 4.dp),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(12.dp),
        ) {
            XyzPressableSurface(
                onClick = onClose,
                modifier = Modifier.size(48.dp),
                shape = XyzShapes.Pill,
                color = MaterialTheme.colorScheme.surfaceContainerHigh,
                contentColor = MaterialTheme.colorScheme.onSurface,
            ) {
                Box(contentAlignment = Alignment.Center) {
                    Icon(
                        imageVector = XyzIcons.Close,
                        contentDescription = stringResource(strings.close),
                        modifier = Modifier.size(24.dp),
                    )
                }
            }
            Text(
                text = stringResource(strings.error),
                style = MaterialTheme.typography.titleLarge.copy(fontSize = 22.sp, lineHeight = 28.sp),
                fontWeight = FontWeight.ExtraBold,
            )
        }
    }

    private fun reportLogs(crashText: String, context: Context) {
        val repo = intent.getStringExtra("repository")
        val baseUrl =
            if (!repo.isNullOrEmpty()) {
                repo.removeSuffix("/")
            } else {
                "https://github.com/vxyzview/xyzterm"
            }
        if (SourceCodeProvider.fromUrl(baseUrl) != SourceCodeProvider.GitHub) {
            context.openUrl(baseUrl)
            return
        }

        val issueUrl =
            "$baseUrl/issues/new?title=Crash%20Report&body=" +
                URLEncoder.encode("``` \n$crashText\n ```", StandardCharsets.UTF_8.toString())
        context.openUrl(issueUrl)
    }

    private fun buildCrashReport(): String {
        val packageInfo = packageManager.getPackageInfoCompat(packageName, 0)
        val versionName = packageInfo.versionName
        val versionCode = PackageInfoCompat.getLongVersionCode(packageInfo)

        val runtime = Runtime.getRuntime()
        val usedMem = (runtime.totalMemory() - runtime.freeMemory()) / (1024 * 1024) // MB
        val maxMem = runtime.maxMemory() / (1024 * 1024)

        return buildString {
            val isExtension = intent.getBooleanExtra("is_extension_crash", false)
            if (isExtension) {
                append("Extension crashed").appendLine().appendLine()

                append("Extension ID: ").append(intent.getStringExtra("extension_id")).appendLine()
                append("Extension name: ").append(intent.getStringExtra("extension_name")).appendLine()
                append("Extension version: ").append(intent.getStringExtra("extension_version")).appendLine()
                append("Extension author: ").append(intent.getStringExtra("extension_author")).appendLine()
                appendLine()
            } else {
                append("Unexpected crash occurred").appendLine().appendLine()
            }

            append("Thread: ").append(intent.getStringExtra("thread")).appendLine()
            append("App version: ").append(versionName).appendLine()
            append("Version code: ").append(versionCode).appendLine()
            append("Modified: ").append(isModified()).appendLine()
            append("Commit hash: ").append(BuildConfig.GIT_COMMIT_HASH.take(8)).appendLine()
            append("Package name: ").append(application!!.packageName).appendLine()
            append("Commit date: ").append(BuildConfig.GIT_COMMIT_DATE).appendLine()
            append("Origin: ").append(origin()).appendLine()
            append("Unix Time: ").append(System.currentTimeMillis()).appendLine()
            append("Local time: ").append(SimpleDateFormat.getDateTimeInstance().format(Date())).appendLine()
            append("Android version: ").append(Build.VERSION.RELEASE).appendLine()
            append("SDK version: ").append(Build.VERSION.SDK_INT).appendLine()
            append("Brand: ").append(Build.BRAND).appendLine()
            append("Manufacturer: ").append(Build.MANUFACTURER).appendLine()
            append("Target SDK: ").append(application!!.applicationInfo.targetSdkVersion.toString()).appendLine()
            append("Model: ").append(Build.MODEL).appendLine()
            append("Used memory: ").append(usedMem).append("MB").appendLine()
            append("Max memory: ").append(maxMem).append("MB").appendLine()

            appendLine()

            append("Error message: ").append(intent.getStringExtra("msg")).appendLine()
            append("Error cause: ").append(intent.getStringExtra("error_cause")).appendLine()
            append("Error stacktrace: ").appendLine().append(intent.getStringExtra("stacktrace"))
        }
    }
}
