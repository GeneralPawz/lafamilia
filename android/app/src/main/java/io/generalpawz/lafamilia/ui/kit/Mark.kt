package io.generalpawz.lafamilia.ui.kit

import androidx.compose.foundation.Canvas
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.size
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.Home
import androidx.compose.material3.Icon
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.StrokeCap
import androidx.compose.ui.graphics.drawscope.DrawScope
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp

/** The modules' colours as a ring of [colors], the app's own mark. */
fun DrawScope.moduleRing(colors: List<Color>, width: Float, inset: Float = 0f, alpha: Float = 1f) {
    if (colors.isEmpty()) return
    val step = 360f / colors.size
    val gap = 9f
    val edge = inset + width / 2
    colors.forEachIndexed { index, color ->
        drawArc(
            color,
            startAngle = -90f + index * step + gap,
            sweepAngle = step - 2 * gap,
            useCenter = false,
            topLeft = Offset(edge, edge),
            size = Size(size.width - 2 * edge, size.height - 2 * edge),
            alpha = alpha,
            style = Stroke(width, cap = StrokeCap.Round),
        )
    }
}

/** A house within the ring of everything the app is for. */
@Composable
fun Mark(colors: List<Color>, modifier: Modifier = Modifier, size: Dp = 96.dp) {
    Box(modifier.size(size), contentAlignment = Alignment.Center) {
        Canvas(Modifier.matchParentSize()) { moduleRing(colors, this.size.width * 0.085f) }
        Icon(Icons.Filled.Home, contentDescription = null, tint = Look.tones.ink, modifier = Modifier.size(size * 0.46f))
    }
}
