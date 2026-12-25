package io.generalpawz.lafamilia.ui.kit

import androidx.compose.foundation.isSystemInDarkTheme
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.LocalContentColor
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Shapes
import androidx.compose.material3.Typography
import androidx.compose.material3.darkColorScheme
import androidx.compose.material3.lightColorScheme
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.ReadOnlyComposable
import androidx.compose.runtime.remember
import androidx.compose.runtime.staticCompositionLocalOf
import androidx.compose.ui.text.ExperimentalTextApi
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.Font
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontVariation
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.em
import androidx.compose.ui.unit.sp
import io.generalpawz.lafamilia.R

@OptIn(ExperimentalTextApi::class)
private fun text(weight: Int) = Font(
    R.font.figtree,
    FontWeight(weight),
    variationSettings = FontVariation.Settings(FontVariation.weight(weight)),
)

@OptIn(ExperimentalTextApi::class)
private fun title(weight: Int) = Font(
    R.font.bricolage_grotesque,
    FontWeight(weight),
    variationSettings = FontVariation.Settings(
        FontVariation.weight(weight),
        FontVariation.width(92f),
        FontVariation.Setting("opsz", 32f),
    ),
)

private val Text = FontFamily(text(400), text(500), text(600), text(700))

/** The face of titles, numbers that matter, and nothing else. */
val TitleFace = FontFamily(title(600), title(700))

private fun face(size: Int, line: Int, weight: Int, family: FontFamily = Text, tight: Double = 0.0) =
    TextStyle(fontFamily = family, fontWeight = FontWeight(weight), fontSize = size.sp, lineHeight = line.sp, letterSpacing = tight.em)

private val Type = Typography(
    displayLarge = face(52, 54, 700, TitleFace, -0.02),
    displayMedium = face(42, 46, 700, TitleFace, -0.02),
    displaySmall = face(36, 40, 700, TitleFace, -0.015),
    headlineLarge = face(34, 38, 700, TitleFace, -0.015),
    headlineMedium = face(28, 32, 700, TitleFace, -0.01),
    headlineSmall = face(23, 28, 600, TitleFace, -0.005),
    titleLarge = face(20, 26, 600, TitleFace),
    titleMedium = face(16, 22, 600),
    titleSmall = face(14, 20, 600),
    bodyLarge = face(16, 23, 400),
    bodyMedium = face(14, 20, 400),
    bodySmall = face(13, 18, 400),
    labelLarge = face(15, 20, 600),
    labelMedium = face(13, 16, 600),
    labelSmall = face(11, 14, 600),
)

private val Forms = Shapes(
    extraSmall = RoundedCornerShape(Radius.inner),
    small = RoundedCornerShape(Radius.badge),
    medium = RoundedCornerShape(Radius.field),
    large = RoundedCornerShape(Radius.card),
    extraLarge = RoundedCornerShape(Radius.sheet),
)

/** How a screen shows that something is fine, wants attention, or is wrong. */
data class States(val good: StateTones, val warn: StateTones, val alarm: StateTones)

private val LocalTones = staticCompositionLocalOf<Tones> { error("no theme") }
private val LocalStates = staticCompositionLocalOf<States> { error("no theme") }
private val LocalDark = staticCompositionLocalOf { false }

/** The household's members in a fixed order, which gives each a colour of their own. */
val LocalPeople = staticCompositionLocalOf<List<String>> { emptyList() }

object Look {
    /** The tones of the module whose screen this is. */
    val tones: Tones
        @Composable @ReadOnlyComposable get() = LocalTones.current
    val states: States
        @Composable @ReadOnlyComposable get() = LocalStates.current
    val dark: Boolean
        @Composable @ReadOnlyComposable get() = LocalDark.current

    /** The tones of any module, for what belongs to it on another's screen. */
    @Composable
    @ReadOnlyComposable
    fun of(module: String?): Tones {
        val all = if (LocalDark.current) DarkTones else LightTones
        return all[module] ?: all.getValue("neutral")
    }
}

/**
 * The look of a screen of [module] (`null`: of none, such as Today).
 * Material's own parts take their colours from the same tones. [own] are
 * a screen's own, for the one that must not glare (the quiet attack screen).
 */
@Composable
fun LaFamiliaTheme(module: String? = null, dark: Boolean = isSystemInDarkTheme(), own: Tones? = null, content: @Composable () -> Unit) {
    val all = if (dark) DarkTones else LightTones
    val tones = own ?: all[module] ?: all.getValue("neutral")
    val states = if (dark) States(DarkGood, DarkWarn, DarkAlarm) else States(LightGood, LightWarn, LightAlarm)
    val scheme = remember(tones) {
        (if (dark) darkColorScheme() else lightColorScheme()).copy(
            primary = tones.accent,
            onPrimary = tones.onAccent,
            primaryContainer = tones.soft,
            onPrimaryContainer = tones.onSoft,
            secondary = tones.accent,
            onSecondary = tones.onAccent,
            secondaryContainer = tones.soft,
            onSecondaryContainer = tones.onSoft,
            tertiary = states.warn.text,
            onTertiary = tones.onAccent,
            tertiaryContainer = states.warn.soft,
            onTertiaryContainer = states.warn.text,
            error = states.alarm.text,
            onError = tones.onAccent,
            errorContainer = states.alarm.soft,
            onErrorContainer = states.alarm.text,
            background = tones.wash,
            onBackground = tones.ink,
            surface = tones.wash,
            onSurface = tones.ink,
            surfaceVariant = tones.raised,
            onSurfaceVariant = tones.inkSoft,
            surfaceTint = tones.accent,
            surfaceBright = tones.surface,
            surfaceDim = tones.raised,
            surfaceContainerLowest = tones.surface,
            surfaceContainerLow = tones.surface,
            surfaceContainer = tones.surface,
            surfaceContainerHigh = tones.raised,
            surfaceContainerHighest = tones.raised,
            inverseSurface = tones.ink,
            inverseOnSurface = tones.wash,
            inversePrimary = tones.soft,
            outline = tones.inkSoft,
            outlineVariant = tones.line,
        )
    }
    CompositionLocalProvider(LocalTones provides tones, LocalStates provides states, LocalDark provides dark) {
        MaterialTheme(colorScheme = scheme, shapes = Forms, typography = Type) {
            CompositionLocalProvider(LocalContentColor provides tones.ink, content = content)
        }
    }
}
