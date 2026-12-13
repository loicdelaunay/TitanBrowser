package io.github.loicdelaunay.titanfox.theme

import android.os.Build
import androidx.compose.foundation.isSystemInDarkTheme
import androidx.compose.material3.ColorScheme
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.darkColorScheme
import androidx.compose.material3.dynamicDarkColorScheme
import androidx.compose.material3.dynamicLightColorScheme
import androidx.compose.material3.lightColorScheme
import androidx.compose.runtime.Composable
import androidx.compose.runtime.remember
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.compositeOver
import androidx.compose.ui.graphics.luminance
import androidx.compose.ui.platform.LocalContext
import io.github.loicdelaunay.titanfox.AppSettings

/** Violet de base de TitanFox (le même que sur ordinateur). */
const val BASELINE_SEED = 0x6750A4

/** Part de la couleur du site mêlée au cadre, thème sombre puis clair (style « teinte unie »). */
private const val FRAME_TINT_DARK = 0.16f
private const val FRAME_TINT_LIGHT = 0.12f

/** Teinte des onglets de fond colorés. */
private const val TAB_TINT_INACTIVE = 0.15f

private val paletteCache = HashMap<String, ColorScheme>()

/**
 * Palette Material 3 calculée par le cœur Rust, exactement comme sur
 * ordinateur ; à défaut (bibliothèque absente), la palette de base de Compose.
 */
fun titanFoxScheme(seed: Int, dark: Boolean, style: String, contrast: String): ColorScheme {
    val key = "$seed/$dark/$style/$contrast"
    paletteCache[key]?.let { return it }
    val scheme = runCatching {
        val p = uniffi.titanfox_core_ffi.palette(seed.toUInt(), dark, style, contrast)
        fun c(v: UInt) = Color(v.toInt())
        if (dark) {
            darkColorScheme(
                primary = c(p.primary), onPrimary = c(p.onPrimary),
                primaryContainer = c(p.primaryContainer), onPrimaryContainer = c(p.onPrimaryContainer),
                inversePrimary = c(p.inversePrimary),
                secondary = c(p.secondary), onSecondary = c(p.onSecondary),
                secondaryContainer = c(p.secondaryContainer), onSecondaryContainer = c(p.onSecondaryContainer),
                tertiary = c(p.tertiary), onTertiary = c(p.onTertiary),
                tertiaryContainer = c(p.tertiaryContainer), onTertiaryContainer = c(p.onTertiaryContainer),
                background = c(p.background), onBackground = c(p.onBackground),
                surface = c(p.surface), onSurface = c(p.onSurface),
                surfaceVariant = c(p.surfaceVariant), onSurfaceVariant = c(p.onSurfaceVariant),
                surfaceTint = c(p.surfaceTint),
                inverseSurface = c(p.inverseSurface), inverseOnSurface = c(p.inverseOnSurface),
                error = c(p.error), onError = c(p.onError),
                errorContainer = c(p.errorContainer), onErrorContainer = c(p.onErrorContainer),
                outline = c(p.outline), outlineVariant = c(p.outlineVariant), scrim = c(p.scrim),
                surfaceBright = c(p.surfaceBright), surfaceDim = c(p.surfaceDim),
                surfaceContainer = c(p.surfaceContainer), surfaceContainerHigh = c(p.surfaceContainerHigh),
                surfaceContainerHighest = c(p.surfaceContainerHighest), surfaceContainerLow = c(p.surfaceContainerLow),
                surfaceContainerLowest = c(p.surfaceContainerLowest),
            )
        } else {
            lightColorScheme(
                primary = c(p.primary), onPrimary = c(p.onPrimary),
                primaryContainer = c(p.primaryContainer), onPrimaryContainer = c(p.onPrimaryContainer),
                inversePrimary = c(p.inversePrimary),
                secondary = c(p.secondary), onSecondary = c(p.onSecondary),
                secondaryContainer = c(p.secondaryContainer), onSecondaryContainer = c(p.onSecondaryContainer),
                tertiary = c(p.tertiary), onTertiary = c(p.onTertiary),
                tertiaryContainer = c(p.tertiaryContainer), onTertiaryContainer = c(p.onTertiaryContainer),
                background = c(p.background), onBackground = c(p.onBackground),
                surface = c(p.surface), onSurface = c(p.onSurface),
                surfaceVariant = c(p.surfaceVariant), onSurfaceVariant = c(p.onSurfaceVariant),
                surfaceTint = c(p.surfaceTint),
                inverseSurface = c(p.inverseSurface), inverseOnSurface = c(p.inverseOnSurface),
                error = c(p.error), onError = c(p.onError),
                errorContainer = c(p.errorContainer), onErrorContainer = c(p.onErrorContainer),
                outline = c(p.outline), outlineVariant = c(p.outlineVariant), scrim = c(p.scrim),
                surfaceBright = c(p.surfaceBright), surfaceDim = c(p.surfaceDim),
                surfaceContainer = c(p.surfaceContainer), surfaceContainerHigh = c(p.surfaceContainerHigh),
                surfaceContainerHighest = c(p.surfaceContainerHighest), surfaceContainerLow = c(p.surfaceContainerLow),
                surfaceContainerLowest = c(p.surfaceContainerLowest),
            )
        }
    }.getOrElse { if (dark) darkColorScheme() else lightColorScheme() }
    paletteCache[key] = scheme
    return scheme
}

@Composable
fun isDark(settings: AppSettings): Boolean = when (settings.themeMode) {
    "dark" -> true
    "light" -> false
    else -> isSystemInDarkTheme()
}

@Composable
fun TitanFoxTheme(settings: AppSettings, content: @Composable () -> Unit) {
    val dark = isDark(settings)
    val context = LocalContext.current
    val scheme = remember(settings.seed, settings.style, settings.contrast, dark) {
        val seed = settings.seed
        if (seed == null && Build.VERSION.SDK_INT >= Build.VERSION_CODES.S && !isRobolectric()) {
            if (dark) dynamicDarkColorScheme(context) else dynamicLightColorScheme(context)
        } else {
            titanFoxScheme(seed ?: BASELINE_SEED, dark, settings.style, settings.contrast)
        }
    }
    MaterialTheme(colorScheme = scheme, content = content)
}

private fun isRobolectric(): Boolean = Build.FINGERPRINT == "robolectric"

/** Couleur d'une page (couleur de thème du site), à mêler au cadre. */
fun siteColor(argb: Int?): Color? = argb?.let { Color(it or 0xFF000000.toInt()) }

/** Fond du cadre (barre d'outils, onglet actif) teinté par la couleur du site. */
fun tintedFrame(base: Color, site: Color?, dark: Boolean): Color =
    if (site == null) base else site.copy(alpha = if (dark) FRAME_TINT_DARK else FRAME_TINT_LIGHT).compositeOver(base)

/** Fond d'un onglet de fond coloré. */
fun tintedTab(base: Color, site: Color?): Color =
    if (site == null) base else site.copy(alpha = TAB_TINT_INACTIVE).compositeOver(base)

/** Couleur lisible (noir ou blanc) sur un fond donné. */
fun contentOn(background: Color): Color = if (background.luminance() > 0.5f) Color(0xFF1D1B20) else Color(0xFFF4EFF4)
