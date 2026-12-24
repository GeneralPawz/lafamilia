package io.generalpawz.lafamilia.ui.health

import androidx.compose.foundation.Canvas
import androidx.compose.foundation.background
import androidx.compose.foundation.gestures.awaitEachGesture
import androidx.compose.foundation.gestures.awaitFirstDown
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.wrapContentWidth
import androidx.compose.foundation.selection.selectable
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.Path
import androidx.compose.ui.graphics.PathEffect
import androidx.compose.ui.graphics.StrokeCap
import androidx.compose.ui.graphics.StrokeJoin
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.layout.layout
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.dp
import io.generalpawz.lafamilia.ui.kit.Look
import io.generalpawz.lafamilia.ui.kit.Space
import kotlin.math.abs

/** One of the [Bars]: what stands below it, how much it is, and the amount in words. */
class Bar(val label: String, val amount: Int, val words: String)

/**
 * A few amounts beside each other, such as the days of a week. The [chosen]
 * one is written out above; a tap chooses another.
 */
@Composable
fun Bars(bars: List<Bar>, start: Int, modifier: Modifier = Modifier) {
    var chosen by remember(bars.size, start) { mutableIntStateOf(start) }
    val most = bars.maxOfOrNull { it.amount }?.coerceAtLeast(1) ?: return
    val at = (chosen.coerceIn(bars.indices) + 0.5f) / bars.size
    Column(modifier.fillMaxWidth()) {
        // Over its bar, but never cut: it may be wider than the bar's own space.
        Text(
            bars[chosen.coerceIn(bars.indices)].words, style = MaterialTheme.typography.labelMedium, color = Look.tones.ink, maxLines = 1,
            modifier = Modifier.clearAndSetSemantics {}.layout { measurable, limits ->
                val words = measurable.measure(limits.copy(minWidth = 0))
                layout(limits.maxWidth, words.height) { words.place((limits.maxWidth * at - words.width / 2f).toInt().coerceIn(0, limits.maxWidth - words.width), 0) }
            },
        )
        Row(Modifier.fillMaxWidth().height(116.dp), horizontalArrangement = Arrangement.spacedBy(2.dp)) {
            bars.forEachIndexed { index, bar ->
                val on = index == chosen
                Column(
                    Modifier
                        .weight(1f)
                        .fillMaxHeight()
                        .selectable(on, role = Role.Tab, onClick = { chosen = index })
                        .semantics(mergeDescendants = true) { contentDescription = "${bar.label}: ${bar.words}" },
                    horizontalAlignment = Alignment.CenterHorizontally,
                ) {
                    Box(Modifier.weight(1f).padding(top = Space.xs), contentAlignment = Alignment.BottomCenter) {
                        Box(
                            Modifier
                                .width(24.dp)
                                .fillMaxHeight(if (bar.amount == 0) 0f else (bar.amount / most.toFloat()).coerceAtLeast(0.05f))
                                .background(if (on) Look.tones.accent else Look.tones.accent.copy(alpha = 0.45f), RoundedCornerShape(topStart = 6.dp, topEnd = 6.dp)),
                        )
                    }
                    Box(Modifier.fillMaxWidth().height(1.dp).background(Look.tones.line))
                    Text(
                        bar.label, style = MaterialTheme.typography.labelMedium, color = if (on) Look.tones.ink else Look.tones.inkSoft, maxLines = 1, softWrap = false,
                        modifier = Modifier.padding(top = Space.xs).wrapContentWidth(unbounded = true),
                    )
                }
            }
        }
    }
}

/** One measurement of a [Curve]. */
class Point(val at: Long, val value: Float, val words: String)

/**
 * A measurement over time. A finger on it reads one point out; without one
 * the latest is named. [mark] draws a line across, such as where fever starts.
 */
@Composable
fun Curve(points: List<Point>, modifier: Modifier = Modifier, least: Float? = null, most: Float? = null, mark: Pair<Float, String>? = null, dots: Boolean = false) {
    if (points.isEmpty()) return
    var read by remember(points.size, points.last().at) { mutableStateOf<Int?>(null) }
    val shown = points[read?.coerceIn(points.indices) ?: points.lastIndex]
    val low = listOfNotNull(least, points.minOf { it.value }).min()
    val high = listOfNotNull(most, points.maxOf { it.value }).max()
    val room = ((high - low) * 0.12f).coerceAtLeast(0.1f)
    val (bottom, top) = low - room to high + room
    val first = points.first().at
    val span = (points.last().at - first).coerceAtLeast(1)
    val line = Look.tones.accent
    val quiet = Look.tones.line
    val soft = Look.tones.inkSoft
    val ground = Look.tones.surface
    Column(modifier.fillMaxWidth().semantics { contentDescription = shown.words }) {
        Text(shown.words, style = MaterialTheme.typography.titleSmall, color = Look.tones.ink)
        Box(Modifier.fillMaxWidth().height(128.dp).padding(top = Space.s)) {
            Canvas(
                Modifier.fillMaxWidth().fillMaxHeight().pointerInput(points) {
                    awaitEachGesture {
                        val down = awaitFirstDown()
                        fun nearest(x: Float) = points.indices.minBy { abs((points[it].at - first) / span.toFloat() * size.width - x) }
                        read = nearest(down.position.x)
                        do {
                            val event = awaitPointerEvent()
                            event.changes.firstOrNull()?.let { read = nearest(it.position.x) }
                        } while (event.changes.any { it.pressed })
                        read = null
                    }
                },
            ) {
                fun at(point: Point) = Offset(
                    if (points.size == 1) size.width / 2 else (point.at - first) / span.toFloat() * (size.width - 12.dp.toPx()) + 6.dp.toPx(),
                    size.height * (1 - (point.value - bottom) / (top - bottom)),
                )
                drawLine(quiet, Offset(0f, size.height), Offset(size.width, size.height), 1.dp.toPx())
                mark?.let { (value, _) ->
                    val y = size.height * (1 - (value - bottom) / (top - bottom))
                    drawLine(soft, Offset(0f, y), Offset(size.width, y), 1.dp.toPx(), pathEffect = PathEffect.dashPathEffect(floatArrayOf(4.dp.toPx(), 4.dp.toPx())))
                }
                val path = Path()
                points.forEachIndexed { index, point -> at(point).let { if (index == 0) path.moveTo(it.x, it.y) else path.lineTo(it.x, it.y) } }
                drawPath(path, line, style = Stroke(2.dp.toPx(), cap = StrokeCap.Round, join = StrokeJoin.Round))
                fun dot(point: Point, color: Color = line) {
                    drawCircle(ground, 6.dp.toPx(), at(point))
                    drawCircle(color, 4.dp.toPx(), at(point))
                }
                if (dots) points.forEach { dot(it) }
                if (read != null) at(shown).let { drawLine(soft, Offset(it.x, 0f), Offset(it.x, size.height), 1.dp.toPx()) }
                dot(shown)
            }
            if (mark != null) {
                // Under its line, where a fever leaves room.
                val down = 120.dp * (1 - (mark.first - bottom) / (top - bottom))
                Text(mark.second, style = MaterialTheme.typography.labelSmall, color = soft, modifier = Modifier.align(Alignment.TopStart).padding(top = down + 3.dp))
            }
        }
    }
}
