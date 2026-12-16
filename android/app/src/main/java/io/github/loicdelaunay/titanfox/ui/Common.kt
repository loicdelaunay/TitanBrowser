package io.github.loicdelaunay.titanfox.ui

import android.graphics.Bitmap
import androidx.annotation.DrawableRes
import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.LocalContentColor
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.remember
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.geometry.Rect
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import java.text.DateFormat
import java.util.Date
import kotlin.math.abs

/** Icône Material Symbols (les mêmes que sur ordinateur). */
@Composable
fun TfIcon(@DrawableRes id: Int, description: String?, modifier: Modifier = Modifier, tint: Color = LocalContentColor.current, size: Dp = 24.dp) {
    Icon(painterResource(id), description, modifier.size(size), tint = tint)
}

@Composable
fun TfIconButton(@DrawableRes id: Int, description: String, onClick: () -> Unit, modifier: Modifier = Modifier, enabled: Boolean = true, tint: Color = LocalContentColor.current) {
    IconButton(onClick = onClick, modifier = modifier, enabled = enabled) {
        TfIcon(id, description, tint = if (enabled) tint else tint.copy(alpha = 0.38f))
    }
}

/** Couleur stable d'un site (pastille quand il n'y a pas d'icône). */
fun hostColor(host: String): Color {
    val palette = listOf(0xFF6750A4, 0xFF0061A4, 0xFF006A60, 0xFF386A20, 0xFF8B5000, 0xFFBA1A1A, 0xFF984061, 0xFF5E5CE6)
    return Color(palette[abs(host.hashCode()) % palette.size])
}

/** Icône d'un site : son favicon, sinon sa première lettre sur une pastille colorée. */
@Composable
fun SiteIcon(favicon: Bitmap?, host: String, modifier: Modifier = Modifier, size: Dp = 20.dp) {
    if (favicon != null) {
        val image = remember(favicon) { favicon.asImageBitmap() }
        Image(image, null, modifier.size(size).clip(RoundedCornerShape(size / 5)))
    } else {
        val letter = host.removePrefix("www.").firstOrNull { it.isLetterOrDigit() }?.uppercaseChar()?.toString() ?: "•"
        Box(modifier.size(size).clip(CircleShape).background(hostColor(host)), contentAlignment = Alignment.Center) {
            Text(letter, color = Color.White, fontSize = (size.value * 0.5f).sp, fontWeight = FontWeight.SemiBold)
        }
    }
}

fun hostOf(url: String): String = runCatching { android.net.Uri.parse(url).host }.getOrNull()?.removePrefix("www.").orEmpty().ifEmpty { url }

/** « il y a 5 min », « hier »… */
fun ago(millis: Long, now: Long = System.currentTimeMillis()): String {
    val seconds = (now - millis) / 1000
    return when {
        seconds < 60 -> "à l'instant"
        seconds < 3600 -> "il y a ${seconds / 60} min"
        seconds < 86_400 -> "il y a ${seconds / 3600} h"
        seconds < 2 * 86_400 -> "hier"
        seconds < 30 * 86_400 -> "il y a ${seconds / 86_400} jours"
        else -> DateFormat.getDateInstance(DateFormat.MEDIUM).format(Date(millis))
    }
}

/** Taille lisible (octets). */
fun bytes(value: Long): String = when {
    value < 1024 -> "$value o"
    value < 1024 * 1024 -> "%.1f Ko".format(value / 1024.0)
    value < 1024L * 1024 * 1024 -> "%.1f Mo".format(value / 1024.0 / 1024.0)
    else -> "%.2f Go".format(value / 1024.0 / 1024.0 / 1024.0)
}

/** Position du téléphone pliable. */
data class Posture(
    /** À moitié ouvert, charnière horizontale (posé sur une table). */
    val tabletop: Boolean = false,
    /** À moitié ouvert, charnière verticale (tenu comme un livre). */
    val book: Boolean = false,
    /** Charnière, en pixels de la fenêtre. */
    val hinge: Rect? = null,
    /** Charnière verticale, à plat (déplié) ou à moitié ouverte. */
    val verticalFold: Boolean = book,
)

@Composable
fun SectionTitle(text: String, modifier: Modifier = Modifier) {
    Text(text, modifier, style = MaterialTheme.typography.titleSmall, color = MaterialTheme.colorScheme.primary)
}

/**
 * « Ouvrir avec une application » : Android propose les applications qui
 * savent ouvrir l'adresse ou le fichier (TitanFox exclu si `excludeSelf`).
 */
fun openWithApp(context: android.content.Context, intent: android.content.Intent, excludeSelf: Boolean = true) {
    val chooser = android.content.Intent.createChooser(intent, "Ouvrir avec")
        .addFlags(android.content.Intent.FLAG_ACTIVITY_NEW_TASK)
    if (excludeSelf) {
        chooser.putExtra(
            android.content.Intent.EXTRA_EXCLUDE_COMPONENTS,
            arrayOf(android.content.ComponentName(context, io.github.loicdelaunay.titanfox.MainActivity::class.java)),
        )
    }
    runCatching { context.startActivity(chooser) }
}

/** Adresse web à ouvrir avec une autre application. */
fun openUrlWithApp(context: android.content.Context, url: String) =
    openWithApp(context, android.content.Intent(android.content.Intent.ACTION_VIEW, android.net.Uri.parse(url)).addCategory(android.content.Intent.CATEGORY_BROWSABLE))
