package io.generalpawz.lafamilia.ui

import androidx.compose.foundation.isSystemInDarkTheme
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.darkColorScheme
import androidx.compose.material3.lightColorScheme
import androidx.compose.runtime.Composable
import androidx.compose.ui.graphics.Color

// A first palette around a warm brick red. The design tokens that Android
// and iPhone share replace it when the shell is built.
private val Light = lightColorScheme(
    primary = Color(0xFF9A4521),
    onPrimary = Color(0xFFFFFFFF),
    primaryContainer = Color(0xFFFFDBCD),
    onPrimaryContainer = Color(0xFF360F00),
    secondary = Color(0xFF765848),
    onSecondary = Color(0xFFFFFFFF),
    secondaryContainer = Color(0xFFFFDBCD),
    onSecondaryContainer = Color(0xFF2B160A),
    tertiary = Color(0xFF646031),
    onTertiary = Color(0xFFFFFFFF),
    tertiaryContainer = Color(0xFFEBE5AA),
    onTertiaryContainer = Color(0xFF1E1C00),
    background = Color(0xFFFFF8F6),
    onBackground = Color(0xFF231A16),
    surface = Color(0xFFFFF8F6),
    onSurface = Color(0xFF231A16),
    surfaceVariant = Color(0xFFF5DED5),
    onSurfaceVariant = Color(0xFF53433D),
    outline = Color(0xFF85736C),
)

private val Dark = darkColorScheme(
    primary = Color(0xFFFFB596),
    onPrimary = Color(0xFF571F00),
    primaryContainer = Color(0xFF7A2F0B),
    onPrimaryContainer = Color(0xFFFFDBCD),
    secondary = Color(0xFFE6BEAB),
    onSecondary = Color(0xFF432B1D),
    secondaryContainer = Color(0xFF5C4132),
    onSecondaryContainer = Color(0xFFFFDBCD),
    tertiary = Color(0xFFCEC891),
    onTertiary = Color(0xFF343208),
    tertiaryContainer = Color(0xFF4B481C),
    onTertiaryContainer = Color(0xFFEBE5AA),
    background = Color(0xFF1A110E),
    onBackground = Color(0xFFF1DFD8),
    surface = Color(0xFF1A110E),
    onSurface = Color(0xFFF1DFD8),
    surfaceVariant = Color(0xFF53433D),
    onSurfaceVariant = Color(0xFFD8C2B9),
    outline = Color(0xFFA08D85),
)

@Composable
fun LaFamiliaTheme(content: @Composable () -> Unit) {
    MaterialTheme(colorScheme = if (isSystemInDarkTheme()) Dark else Light, content = content)
}
