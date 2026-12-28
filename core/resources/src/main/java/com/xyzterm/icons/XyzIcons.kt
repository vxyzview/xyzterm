package com.xyzterm.icons

import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.graphics.StrokeCap
import androidx.compose.ui.graphics.StrokeJoin
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.graphics.vector.PathParser
import androidx.compose.ui.unit.dp

/**
 * The xyzterm icon set, transcribed from the Material 3 Expressive design boards.
 *
 * Every icon is a 24 dp viewport, 2.2 dp round-capped stroke (the boards render the stroke icons at stroke-width 2.2
 * unless noted), matching the outline style used across the app. Tint them with [androidx.compose.material3.Icon].
 */
private fun strokeIcon(
    name: String,
    content: ImageVector.Builder.() -> Unit,
): ImageVector =
    ImageVector.Builder(
            name = name,
            defaultWidth = 24.dp,
            defaultHeight = 24.dp,
            viewportWidth = 24f,
            viewportHeight = 24f,
        )
        .apply {
            content()
        }
        .build()

private fun ImageVector.Builder.stroke(pathData: String, strokeWidth: Float = 2.2f) {
    addPath(
        pathData = PathParser().parsePathString(pathData).toNodes(),
        fill = null,
        stroke = SolidColor(Color.Black),
        strokeLineWidth = strokeWidth,
        strokeLineCap = StrokeCap.Round,
        strokeLineJoin = StrokeJoin.Round,
    )
}

private fun ImageVector.Builder.fill(pathData: String) {
    addPath(
        pathData = PathParser().parsePathString(pathData).toNodes(),
        fill = SolidColor(Color.Black),
        stroke = null,
    )
}

object XyzIcons {
    val ArrowBack: ImageVector by lazy {
        strokeIcon("ArrowBack") {
            stroke("M19 12H5M11 18l-6-6 6-6", 2.2f)
        }
    }

    val Person: ImageVector by lazy {
        strokeIcon("Person") {
            stroke("M8 8a4 4 0 1 0 8 0a4 4 0 1 0 -8 0", 2.2f)
            stroke("M4 21a8 8 0 0 1 16 0", 2.2f)
        }
    }

    val Code: ImageVector by lazy {
        strokeIcon("Code") {
            stroke("m8 7-5 5 5 5M16 7l5 5-5 5M14 5l-4 14", 2.2f)
        }
    }

    val OpenInNew: ImageVector by lazy {
        strokeIcon("OpenInNew") {
            stroke("M14 4h6v6M20 4l-9 9M19 14v5a1 1 0 0 1-1 1H5a1 1 0 0 1-1-1V6a1 1 0 0 1 1-1h5", 2.2f)
        }
    }

    val Copy: ImageVector by lazy {
        strokeIcon("Copy") {
            stroke("M11 9h7a2 2 0 0 1 2 2v7a2 2 0 0 1 -2 2h-7a2 2 0 0 1 -2 -2v-7a2 2 0 0 1 2 -2z", 2.2f)
            stroke("M5 15V6a2 2 0 0 1 2-2h8", 2.2f)
        }
    }

    val Star: ImageVector by lazy {
        strokeIcon("Star") {
            stroke("m12 3 2.8 5.8 6.2.9-4.5 4.4 1.1 6.2L12 17.4 6.4 20.3l1.1-6.2L3 9.7l6.2-.9z", 2.2f)
        }
    }

    val Menu: ImageVector by lazy {
        strokeIcon("Menu") {
            stroke("M4 7h16M4 12h16M4 17h10", 2.2f)
        }
    }

    val Add: ImageVector by lazy {
        strokeIcon("Add") {
            stroke("M12 5v14M5 12h14", 2.8f)
        }
    }

    val MoreVert: ImageVector by lazy {
        strokeIcon("MoreVert") {
            fill("M10 5a2 2 0 1 0 4 0a2 2 0 1 0 -4 0")
            fill("M10 12a2 2 0 1 0 4 0a2 2 0 1 0 -4 0")
            fill("M10 19a2 2 0 1 0 4 0a2 2 0 1 0 -4 0")
        }
    }

    val Bolt: ImageVector by lazy {
        strokeIcon("Bolt") {
            stroke("M13 2 4 14h7l-1 8 10-12h-7z", 2.2f)
        }
    }

    val ArrowUp: ImageVector by lazy {
        strokeIcon("ArrowUp") {
            stroke("M12 19V5M6 11l6-6 6 6", 2.8f)
        }
    }

    val ArrowLeft: ImageVector by lazy {
        strokeIcon("ArrowLeft") {
            stroke("M19 12H5M11 6l-6 6 6 6", 2.8f)
        }
    }

    val ArrowDown: ImageVector by lazy {
        strokeIcon("ArrowDown") {
            stroke("M12 5v14M6 13l6 6 6-6", 2.8f)
        }
    }

    val ArrowRight: ImageVector by lazy {
        strokeIcon("ArrowRight") {
            stroke("M5 12h14M13 6l6 6-6 6", 2.8f)
        }
    }

    val Search: ImageVector by lazy {
        strokeIcon("Search") {
            stroke("M4 11a7 7 0 1 0 14 0a7 7 0 1 0 -14 0", 2.2f)
            stroke("m20 20-4-4", 2.2f)
        }
    }

    val Clipboard: ImageVector by lazy {
        strokeIcon("Clipboard") {
            stroke("M8 4h8a3 3 0 0 1 3 3v11a3 3 0 0 1 -3 3h-8a3 3 0 0 1 -3 -3v-11a3 3 0 0 1 3 -3z", 2.2f)
            stroke("M9 4a3 3 0 0 1 6 0M9 12h6M9 16h4", 2.2f)
        }
    }

    val Refresh: ImageVector by lazy {
        strokeIcon("Refresh") {
            stroke("M4 12a8 8 0 1 0 2.3-5.6L4 9M4 4v5h5", 2.2f)
        }
    }

    val Keyboard: ImageVector by lazy {
        strokeIcon("Keyboard") {
            stroke("M5 6h14a3 3 0 0 1 3 3v6a3 3 0 0 1 -3 3h-14a3 3 0 0 1 -3 -3v-6a3 3 0 0 1 3 -3z", 2.2f)
            stroke("M6 10h.01M10 10h.01M14 10h.01M18 10h.01M8 14h8", 2.2f)
        }
    }

    val Archive: ImageVector by lazy {
        strokeIcon("Archive") {
            stroke("M5 4h14a2 2 0 0 1 2 2v1a2 2 0 0 1 -2 2h-14a2 2 0 0 1 -2 -2v-1a2 2 0 0 1 2 -2z", 2.2f)
            stroke("M5 9v9a2 2 0 0 0 2 2h10a2 2 0 0 0 2-2V9M10 13h4", 2.2f)
        }
    }

    val ChevronRight: ImageVector by lazy {
        strokeIcon("ChevronRight") {
            stroke("m9 6 6 6-6 6", 2.2f)
        }
    }

    val Sun: ImageVector by lazy {
        strokeIcon("Sun") {
            stroke("M8.8 12a3.2 3.2 0 1 0 6.4 0a3.2 3.2 0 1 0 -6.4 0", 2.2f)
            stroke("M12 2v3M12 19v3M4.9 4.9 7 7M17 17l2.1 2.1M2 12h3M19 12h3M4.9 19.1 7 17M17 7l2.1-2.1", 2.2f)
        }
    }

    val Font: ImageVector by lazy {
        strokeIcon("Font") {
            stroke("M3 19 9 5l6 14M5 14h8M15 19v-6a3 3 0 0 1 6 0v6M15 16h6", 2.2f)
        }
    }

    val Check: ImageVector by lazy {
        strokeIcon("Check") {
            stroke("m5 12 5 5 9-10", 3.0f)
        }
    }

    val Phone: ImageVector by lazy {
        strokeIcon("Phone") {
            stroke("M9 2h6a3 3 0 0 1 3 3v14a3 3 0 0 1 -3 3h-6a3 3 0 0 1 -3 -3v-14a3 3 0 0 1 3 -3z", 2.2f)
            stroke("M11 18h2", 2.2f)
        }
    }

    val Lock: ImageVector by lazy {
        strokeIcon("Lock") {
            stroke("M8 10h8a3 3 0 0 1 3 3v5a3 3 0 0 1 -3 3h-8a3 3 0 0 1 -3 -3v-5a3 3 0 0 1 3 -3z", 2.2f)
            stroke("M8 10V7a4 4 0 0 1 8 0v3", 2.2f)
        }
    }

    val Eye: ImageVector by lazy {
        strokeIcon("Eye") {
            stroke("M2 12s4-7 10-7 10 7 10 7-4 7-10 7S2 12 2 12z", 2.2f)
            stroke("M9 12a3 3 0 1 0 6 0a3 3 0 1 0 -6 0", 2.2f)
        }
    }

    val Power: ImageVector by lazy {
        strokeIcon("Power") {
            stroke("M12 3v9M7 6a8 8 0 1 0 10 0", 2.2f)
        }
    }

    val History: ImageVector by lazy {
        strokeIcon("History") {
            stroke("M4 12a8 8 0 1 0 2.3-5.6L4 9M4 4v5h5M12 8v4l3 2", 2.2f)
        }
    }

    val Trash: ImageVector by lazy {
        strokeIcon("Trash") {
            stroke("M4 7h16M9 7V4h6v3M6 7l1 13h10l1-13M10 11v5M14 11v5", 2.2f)
        }
    }

    val Upload: ImageVector by lazy {
        strokeIcon("Upload") {
            stroke("M12 16V5M7 9l5-5 5 5M5 20h14", 2.2f)
        }
    }

    val Download: ImageVector by lazy {
        strokeIcon("Download") {
            stroke("M12 4v11M7 11l5 5 5-5M5 20h14", 2.2f)
        }
    }

    val Clock: ImageVector by lazy {
        strokeIcon("Clock") {
            stroke("M3 12a9 9 0 1 0 18 0a9 9 0 1 0 -18 0", 2.2f)
            stroke("M12 7v5l3 2", 2.2f)
        }
    }

    val Folder: ImageVector by lazy {
        strokeIcon("Folder") {
            stroke("M3 7a2 2 0 0 1 2-2h4l2 3h8a2 2 0 0 1 2 2v7a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2z", 2.2f)
        }
    }

    val Warning: ImageVector by lazy {
        strokeIcon("Warning") {
            stroke("M12 4 2 20h20zM12 10v4M12 17h.01", 2.2f)
        }
    }

    val Close: ImageVector by lazy {
        strokeIcon("Close") {
            stroke("M6 6l12 12M18 6 6 18", 2.2f)
        }
    }

    val Send: ImageVector by lazy {
        strokeIcon("Send") {
            stroke("M4 12 21 4l-6 17-3-7z", 2.2f)
        }
    }

    val Shield: ImageVector by lazy {
        strokeIcon("Shield") {
            stroke("M12 3 4 6v6c0 5 4 8 8 9 4-1 8-4 8-9V6z", 2.2f)
        }
    }

    val Fullscreen: ImageVector by lazy {
        strokeIcon("Fullscreen") {
            stroke("M4 9V4h5M20 9V4h-5M4 15v5h5M20 15v5h-5", 2.2f)
        }
    }

    val Brightness: ImageVector by lazy {
        strokeIcon("Brightness") {
            stroke("M8 12a4 4 0 1 0 8 0a4 4 0 1 0 -8 0", 2.2f)
            stroke("M12 2v2M12 20v2M4 12H2M22 12h-2M5 5l1.5 1.5M17.5 17.5 19 19M5 19l1.5-1.5M17.5 6.5 19 5", 2.2f)
        }
    }

    /**
     * Settings cog.
     * Used for the drawer settings button and the Settings action instead of the brightness icon.
     */
    val Settings: ImageVector by lazy {
        strokeIcon("Settings") {
            stroke(
                "M19.4 15a1.65 1.65 0 0 0 .33 1.82l.06.06a2 2 0 0 1 0 2.83 2 2 0 0 1-2.83 0l-.06-.06a1.65 1.65 0 0 0-1.82-.33 1.65 1.65 0 0 0-1 1.51V21a2 2 0 0 1-2 2 2 2 0 0 1-2-2v-.09A1.65 1.65 0 0 0 9 19.4a1.65 1.65 0 0 0-1.82.33l-.06.06a2 2 0 0 1-2.83 0 2 2 0 0 1 0-2.83l.06-.06a1.65 1.65 0 0 0 .33-1.82 1.65 1.65 0 0 0-1.51-1H3a2 2 0 0 1-2-2 2 2 0 0 1 2-2h.09A1.65 1.65 0 0 0 4.6 9a1.65 1.65 0 0 0-.33-1.82l-.06-.06a2 2 0 0 1 0-2.83 2 2 0 0 1 2.83 0l.06.06a1.65 1.65 0 0 0 1.82.33H9a1.65 1.65 0 0 0 1-1.51V3a2 2 0 0 1 2-2 2 2 0 0 1 2 2v.09a1.65 1.65 0 0 0 1 1.51 1.65 1.65 0 0 0 1.82-.33l.06-.06a2 2 0 0 1 2.83 0 2 2 0 0 1 0 2.83l-.06.06a1.65 1.65 0 0 0-.33 1.82V9a1.65 1.65 0 0 0 1.51 1H21a2 2 0 0 1 2 2 2 2 0 0 1-2 2h-.09a1.65 1.65 0 0 0-1.51 1z",
                2.2f,
            )
            stroke("M15 12a3 3 0 1 1-6 0a3 3 0 1 1 6 0", 2.2f)
        }
    }

    val Terminal: ImageVector by lazy {
        strokeIcon("Terminal") {
            stroke("m5 7 5 5-5 5M12 18h7", 2.2f)
        }
    }

    val List: ImageVector by lazy {
        strokeIcon("List") {
            stroke("M9 6h11M9 12h11M9 18h11M4 6h.01M4 12h.01M4 18h.01", 2.2f)
        }
    }

    val Edit: ImageVector by lazy {
        strokeIcon("Edit") {
            stroke("M4 20h4L19 9l-4-4L4 16zM13.5 6.5l4 4", 2.2f)
        }
    }

    val StopSquare: ImageVector by lazy {
        strokeIcon("StopSquare") {
            stroke("M9 6h6a3 3 0 0 1 3 3v6a3 3 0 0 1 -3 3h-6a3 3 0 0 1 -3 -3v-6a3 3 0 0 1 3 -3z", 2.2f)
        }
    }

    val Logout: ImageVector by lazy {
        strokeIcon("Logout") {
            stroke("M14 4H6a2 2 0 0 0-2 2v12a2 2 0 0 0 2 2h8M10 12h10M16 8l4 4-4 4", 2.2f)
        }
    }

    val Restore: ImageVector by lazy {
        strokeIcon("Restore") {
            stroke("M19 12a7 7 0 1 1-2-4.9M19 4v4h-4", 2.2f)
        }
    }

    val Info: ImageVector by lazy {
        strokeIcon("Info") {
            stroke("M3 12a9 9 0 1 0 18 0a9 9 0 1 0 -18 0", 2.2f)
            stroke("M12 11v5M12 8h.01", 2.2f)
        }
    }

    val Rss: ImageVector by lazy {
        strokeIcon("Rss") {
            stroke("M2 9a15 15 0 0 1 20 0M5 13a10 10 0 0 1 14 0M8.5 16.5a5 5 0 0 1 7 0M12 20h.01", 2.4f)
        }
    }

    val File: ImageVector by lazy {
        strokeIcon("File") {
            stroke("M9 3h6v3h2v15H7V6h2z", 2.4f)
        }
    }

    val Sync: ImageVector by lazy {
        strokeIcon("Sync") {
            stroke("M20 11a8 8 0 0 0-14.7-3M4 4v4h4M4 13a8 8 0 0 0 14.7 3M20 20v-4h-4", 2.2f)
        }
    }

    val Play: ImageVector by lazy {
        strokeIcon("Play") {
            fill("M8 5v14l11-7z")
        }
    }

    val Flash: ImageVector by lazy {
        strokeIcon("Flash") {
            stroke("M7 7l10 10-5 4V3l5 4L7 17", 2.2f)
        }
    }

    val Torch: ImageVector by lazy {
        strokeIcon("Torch") {
            stroke("M7 3h10v3l-2 3v12H9V9L7 6V3zM9 6h6M12 12v3", 2.2f)
        }
    }

    val DoNotDisturb: ImageVector by lazy {
        strokeIcon("DoNotDisturb") {
            stroke("M12 3a9 9 0 1 0 0 18a9 9 0 0 0 0-18zM8 12h8", 2.2f)
        }
    }

    val Palette: ImageVector by lazy {
        strokeIcon("Palette") {
            stroke("M12 3a9 9 0 1 0 0 18c1.5 0 2-1 2-2 0-1.5-1-2 .5-3.5S21 15 21 11c0-4.5-4-8-9-8z", 2.2f)
            fill("M6.1 11a1.4 1.4 0 1 0 2.8 0a1.4 1.4 0 1 0 -2.8 0")
            fill("M9.6 7.5a1.4 1.4 0 1 0 2.8 0a1.4 1.4 0 1 0 -2.8 0")
            fill("M14.1 8.5a1.4 1.4 0 1 0 2.8 0a1.4 1.4 0 1 0 -2.8 0")
        }
    }

    val Wrench: ImageVector by lazy {
        strokeIcon("Wrench") {
            stroke("M14.5 6.5a4 4 0 0 0-5.3 5.2L4 17l3 3 5.3-5.2a4 4 0 0 0 5.2-5.3l-2.6 2.6-2.4-2.4z", 2.2f)
        }
    }

    val Heart: ImageVector by lazy {
        strokeIcon("Heart") {
            stroke("M12 20s-8-4.6-8-10.5A4.5 4.5 0 0 1 12 7a4.5 4.5 0 0 1 8 2.5C20 15.4 12 20 12 20z", 2.2f)
        }
    }

    val Globe: ImageVector by lazy {
        strokeIcon("Globe") {
            stroke("M3 12a9 9 0 1 0 18 0a9 9 0 1 0 -18 0", 2.2f)
            stroke("M3 12h18M12 3c3 3 3 15 0 18M12 3c-3 3-3 15 0 18", 2.2f)
        }
    }

    val Translate: ImageVector by lazy {
        strokeIcon("Translate") {
            stroke("M4 5h9M8.5 3v2M11 5c-1 5-4 8-7 9M6 9c1 2 3 4 5 5M12 21l4.5-10L21 21M14 17h5", 2.2f)
        }
    }

    val Storage: ImageVector by lazy {
        strokeIcon("Storage") {
            stroke("M5 13h14a2 2 0 0 1 2 2v3a2 2 0 0 1 -2 2h-14a2 2 0 0 1 -2 -2v-3a2 2 0 0 1 2 -2z", 2.4f)
            stroke("M5 13 7 4h10l2 9M7 16.5h.01", 2.4f)
        }
    }

    val Bell: ImageVector by lazy {
        strokeIcon("Bell") {
            stroke("M6 16V11a6 6 0 0 1 12 0v5l2 2H4zM10 21h4", 2.2f)
        }
    }

    val Cpu: ImageVector by lazy {
        strokeIcon("Cpu") {
            stroke("M8 6h8a2 2 0 0 1 2 2v8a2 2 0 0 1 -2 2h-8a2 2 0 0 1 -2 -2v-8a2 2 0 0 1 2 -2z", 2.2f)
            stroke("M9 2v4M15 2v4M9 18v4M15 18v4M2 9h4M2 15h4M18 9h4M18 15h4", 2.2f)
        }
    }

    val ChevronDown: ImageVector by lazy {
        strokeIcon("ChevronDown") {
            stroke("m6 9 6 6 6-6", 3.0f)
        }
    }

    val Server: ImageVector by lazy {
        strokeIcon("Server") {
            stroke("M5 4h14a2 2 0 0 1 2 2v3a2 2 0 0 1 -2 2h-14a2 2 0 0 1 -2 -2v-3a2 2 0 0 1 2 -2z", 2.2f)
            stroke("M5 13h14a2 2 0 0 1 2 2v3a2 2 0 0 1 -2 2h-14a2 2 0 0 1 -2 -2v-3a2 2 0 0 1 2 -2z", 2.2f)
            stroke("M7 7.5h.01M7 16.5h.01", 2.2f)
        }
    }

    val Coffee: ImageVector by lazy {
        strokeIcon("Coffee") {
            stroke("M4 9h13v5a5 5 0 0 1-5 5H9a5 5 0 0 1-5-5zM17 10h1a3 3 0 0 1 0 6h-1M8 3v3M12 3v3", 2.0f)
        }
    }

    val Activity: ImageVector by lazy {
        strokeIcon("Activity") {
            stroke("M3 12h4l2-5 4 10 2-5h6", 2.2f)
        }
    }

    val Link: ImageVector by lazy {
        strokeIcon("Link") {
            stroke("M9 15l6-6M10 7l2-2a4 4 0 0 1 6 6l-2 2M14 17l-2 2a4 4 0 0 1-6-6l2-2", 2.2f)
        }
    }

    val ChevronUp: ImageVector by lazy {
        strokeIcon("ChevronUp") {
            stroke("m6 15 6-6 6 6", 2.2f)
        }
    }

    val Gamepad: ImageVector by lazy {
        strokeIcon("Gamepad") {
            stroke(
                "M7 7h10a5 5 0 0 1 5 5l-1 6a2 2 0 0 1-3.6.8L15.5 16h-7l-1.9 2.8A2 2 0 0 1 3 18l-1-6a5 5 0 0 1 5-5zM7 10v4M5 12h4M16 11h.01M18 13h.01",
                2.2f,
            )
        }
    }

    val Cube: ImageVector by lazy {
        strokeIcon("Cube") {
            stroke("M12 3 4 7v10l8 4 8-4V7zM4 7l8 4 8-4M12 11v10", 2.2f)
        }
    }

    val Share: ImageVector by lazy {
        strokeIcon("Share") {
            stroke("M15 5a3 3 0 1 0 6 0a3 3 0 1 0 -6 0", 2.2f)
            stroke("M3 12a3 3 0 1 0 6 0a3 3 0 1 0 -6 0", 2.2f)
            stroke("M15 19a3 3 0 1 0 6 0a3 3 0 1 0 -6 0", 2.2f)
            stroke("m8.6 10.5 6.8-4M8.6 13.5l6.8 4", 2.2f)
        }
    }
}
