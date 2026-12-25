package io.generalpawz.lafamilia.ui

import android.provider.Settings
import android.view.accessibility.AccessibilityManager
import androidx.activity.compose.BackHandler
import androidx.compose.animation.core.Animatable
import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.animation.core.exponentialDecay
import androidx.compose.animation.core.spring
import androidx.compose.animation.core.tween
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.ExperimentalFoundationApi
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.combinedClickable
import androidx.compose.foundation.gestures.detectDragGestures
import androidx.compose.foundation.gestures.detectTapGestures
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.ModalBottomSheet
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.mutableFloatStateOf
import androidx.compose.animation.core.withInfiniteAnimationFrameMillis
import androidx.compose.runtime.derivedStateOf
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.runtime.snapshotFlow
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.draw.shadow
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Rect
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.StrokeCap
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.hapticfeedback.HapticFeedbackType
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.input.pointer.util.VelocityTracker
import androidx.compose.ui.layout.Layout
import androidx.compose.ui.layout.layout
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.LocalHapticFeedback
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.Constraints
import androidx.compose.ui.unit.dp
import io.generalpawz.lafamilia.R
import io.generalpawz.lafamilia.core.NavModule
import io.generalpawz.lafamilia.ui.kit.Look
import io.generalpawz.lafamilia.ui.kit.moduleRing
import kotlin.math.PI
import kotlin.math.abs
import kotlin.math.atan2
import kotlin.math.cos
import kotlin.math.hypot
import kotlin.math.roundToInt
import kotlin.math.sin
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.distinctUntilChanged
import kotlinx.coroutines.flow.drop
import kotlinx.coroutines.launch

// The radial sits in the bottom-right corner, so a quarter of each wheel is
// on screen: from straight left (180°) to straight up (270°), with screen
// angles growing clockwise. The item in the middle of that quarter is the
// one a wheel is "at".
private const val MIDDLE = 225f
private const val HALF_ARC = 45f
private const val STEP_MODULES = 30f
private const val STEP_SECTIONS = 18f

private val ORB = 60.dp
private val MARGIN = 16.dp
private val ITEM = 44.dp
private val RADIUS_MODULES = 108.dp
private val RADIUS_SECTIONS = 192.dp
private val BAND = 58.dp

/** How far a finger may slip and still have touched, not turned. */
private val SLIP = 18.dp

private fun rect(x: Int, y: Int, width: Int, height: Int) = Rect(Offset(x.toFloat(), y.toFloat()), Size(width.toFloat(), height.toFloat()))

/** One section of the outer wheel, which runs through all modules in turn. */
private data class Section(val id: String, val module: Int)

/** How far item `index` is from the wheel's position, the short way round. */
private fun distance(index: Int, position: Float, count: Int): Float {
    val d = (index - position).mod(count.toFloat())
    return if (d > count / 2f) d - count else d
}

/** The position nearest to `from` at which the wheel is at item `index`. */
private fun nearest(index: Int, from: Float, count: Int): Float =
    (index + count * ((from - index) / count).roundToInt()).toFloat()

private fun moduleColor(module: NavModule) = Color(0xFF000000 or module.color.toLong())

/**
 * The menu: an orb in the corner that opens a wheel of modules and, around
 * it, a wheel of their sections.
 *
 * [current] is the section on screen, whose module the orb shows.
 */
@OptIn(ExperimentalFoundationApi::class, ExperimentalMaterial3Api::class)
@Composable
fun Radial(modules: List<NavModule>, current: String?, onOpen: (String) -> Unit, modifier: Modifier = Modifier) {
    if (modules.isEmpty()) return
    val context = LocalContext.current
    val density = LocalDensity.current
    val haptics = LocalHapticFeedback.current
    val scope = rememberCoroutineScope()

    val sections = remember(modules) {
        modules.flatMapIndexed { index, module -> module.sections.map { Section(it, index) } }
    }
    val firstOf = remember(modules) { modules.runningFold(0) { sum, module -> sum + module.sections.size } }
    val currentModule = sections.firstOrNull { it.id == current }?.module

    // 0: closed, 1: the modules, 2: the modules and the sections.
    var level by rememberSaveable { mutableIntStateOf(0) }
    var labels by rememberSaveable { mutableStateOf(false) }
    var asList by remember { mutableStateOf(false) }
    val modulesAt = remember { Animatable(0f) }
    val sectionsAt = remember { Animatable(0f) }

    fun close() {
        level = 0
        labels = false
    }

    BackHandler(enabled = level > 0) { if (level == 2) level = 1 else close() }

    // A tick in the hand for every item that passes the middle.
    LaunchedEffect(Unit) {
        snapshotFlow { modulesAt.value.roundToInt() to sectionsAt.value.roundToInt() }
            .distinctUntilChanged()
            .drop(1)
            .collect { if (level > 0) haptics.performHapticFeedback(HapticFeedbackType.TextHandleMove) }
    }
    // The inner wheel follows the outer one, so that the module that owns
    // the section in the middle stays in the middle too.
    LaunchedEffect(sections) {
        snapshotFlow { sections[sectionsAt.value.roundToInt().mod(sections.size)].module }
            .distinctUntilChanged()
            .collect { owner ->
                if (level == 2) modulesAt.animateTo(nearest(owner, modulesAt.value, modules.size), spring())
            }
    }

    /** Opens the sections at a module, on its middle section. */
    fun openModule(index: Int) {
        val shown = level == 2
        level = 2
        scope.launch { modulesAt.animateTo(nearest(index, modulesAt.value, modules.size), spring()) }
        val owner = sections[sectionsAt.value.roundToInt().mod(sections.size)].module
        if (shown && owner == index) return
        val middle = nearest(firstOf[index] + (modules[index].sections.size - 1) / 2, sectionsAt.value, sections.size)
        // A ring that only now appears stands still at once: a finger that
        // knows its way must not meet an icon that is passing by.
        scope.launch { if (shown) sectionsAt.animateTo(middle, spring()) else sectionsAt.snapTo(middle) }
    }

    fun toggle() {
        val manager = context.getSystemService(AccessibilityManager::class.java)
        when {
            // With a screen reader the same menu is a plain list.
            manager?.isTouchExplorationEnabled == true -> asList = true
            level > 0 -> close()
            else -> {
                level = 1
                currentModule?.let { module -> scope.launch { modulesAt.snapTo(module.toFloat()) } }
            }
        }
    }

    val open by animateFloatAsState(if (level > 0) 1f else 0f, tween(180), label = "open")
    val outer by animateFloatAsState(if (level > 1) 1f else 0f, tween(180), label = "outer")

    BoxWithConstraints(modifier.fillMaxSize()) {
        val center = with(density) {
            Offset(
                constraints.maxWidth - (MARGIN + ORB / 2).toPx(),
                constraints.maxHeight - (MARGIN + ORB / 2).toPx(),
            )
        }
        val item = with(density) { ITEM.toPx() }
        val radiusModules = with(density) { RADIUS_MODULES.toPx() }
        val radiusSections = with(density) { RADIUS_SECTIONS.toPx() }

        fun place(radius: Float, step: Float, d: Float): Offset {
            val angle = Math.toRadians((MIDDLE + d * step).toDouble())
            return Offset(center.x + radius * cos(angle).toFloat(), center.y + radius * sin(angle).toFloat())
        }

        /** How visible an item is at `d` steps from the middle: it fades at the ends of the quarter. */
        fun fade(d: Float, step: Float): Float = ((HALF_ARC + step * 0.6f - abs(d * step)) / (step * 0.5f)).coerceIn(0f, 1f)

        // Where the names stand, as they were last placed: they look like something to touch, so they are.
        val names = remember { HashMap<Int, Rect>() }

        /** A touch on the open menu: a name or an icon opens, beside the rings a level closes. */
        fun touched(at: Offset) {
            val onOuter = level == 2

            /** The visible item of a ring within [reach] of the touch. */
            fun hit(count: Int, position: Float, radius: Float, step: Float, reach: Float): Int? = (0 until count)
                .filter { fade(distance(it, position, count), step) > 0.1f }
                .map { it to (place(radius, step, distance(it, position, count)) - at).getDistance() }
                .minByOrNull { it.second }?.takeIf { it.second < reach }?.first
            fun section(reach: Float) = if (onOuter) hit(sections.size, sectionsAt.value, radiusSections, STEP_SECTIONS, reach) else null
            fun module(reach: Float) = hit(modules.size, modulesAt.value, radiusModules, STEP_MODULES, reach)
            // An icon lies over a name where they meet; near an icon, a name comes first.
            val onIcon = section(item / 2) != null || module(item / 2) != null
            names.entries.firstOrNull { (_, place) -> !onIcon && place.contains(at) }?.let { (index, _) ->
                if (onOuter) {
                    close()
                    onOpen(sections[index].id)
                } else {
                    openModule(index)
                }
                return
            }
            val section = section(item * 0.8f)
            val module = module(item * 0.8f)
            val band = with(density) { BAND.toPx() } / 2
            val away = (at - center).getDistance()
            when {
                section != null -> {
                    close()
                    onOpen(sections[section].id)
                }
                module != null -> openModule(module)
                // On a ring, between its icons: a near miss closes nothing.
                abs(away - radiusModules) < band || onOuter && abs(away - radiusSections) < band -> Unit
                onOuter -> level = 1
                else -> close()
            }
        }

        if (open > 0f) {
            // Everything behind the open menu steps back, and a touch there closes a level.
            Box(
                Modifier
                    .fillMaxSize()
                    .graphicsLayer { alpha = open }
                    .background(Color.Black.copy(alpha = 0.5f))
                    .pointerInput(level, modules, center) { detectTapGestures(onTap = ::touched) }
                    .pointerInput(level, modules, center) {
                        // A drag along a wheel turns it; letting go lets it
                        // run on and settle on an item. A finger that only
                        // slipped has not turned anything: it was a touch.
                        var wheel = modulesAt
                        var count = modules.size
                        var step = STEP_MODULES
                        var isSections = false
                        val tracker = VelocityTracker()
                        var finger = center
                        var began = center
                        var turning = false
                        detectDragGestures(
                            onDragStart = { start ->
                                began = start
                                turning = false
                                isSections = level == 2 &&
                                    hypot(start.x - center.x, start.y - center.y) > (radiusModules + radiusSections) / 2
                                wheel = if (isSections) sectionsAt else modulesAt
                                count = if (isSections) sections.size else modules.size
                                step = if (isSections) STEP_SECTIONS else STEP_MODULES
                                tracker.resetTracking()
                            },
                            onDrag = { change, drag ->
                                val now = change.position
                                tracker.addPosition(change.uptimeMillis, now)
                                change.consume()
                                if (!turning && (now - began).getDistance() < SLIP.toPx()) return@detectDragGestures
                                turning = true
                                val before = now - drag
                                val from = atan2(before.y - center.y, before.x - center.x)
                                val to = atan2(now.y - center.y, now.x - center.x)
                                var turned = Math.toDegrees((to - from).toDouble()).toFloat()
                                if (turned > 180f) turned -= 360f
                                if (turned < -180f) turned += 360f
                                finger = now
                                scope.launch { wheel.snapTo(wheel.value - turned / step) }
                            },
                            // Taken away by the system, such as for a notification: the wheel must not stop between two items.
                            onDragCancel = {
                                val last = wheel
                                scope.launch { last.animateTo(last.value.roundToInt().toFloat(), spring()) }
                            },
                            onDragEnd = end@{
                                if (!turning) return@end touched(began)
                                val velocity = tracker.calculateVelocity()
                                val last = wheel
                                val (n, s, outerWheel) = Triple(count, step, isSections)
                                scope.launch {
                                    // Only the part of the fling along the wheel counts.
                                    val arm = finger - center
                                    val reach = arm.getDistance().coerceAtLeast(radiusModules / 2)
                                    val along = (-velocity.x * arm.y + velocity.y * arm.x) / reach
                                    val perSecond = -Math.toDegrees((along / reach).toDouble()).toFloat() / s
                                    last.animateDecay(perSecond, exponentialDecay(frictionMultiplier = 2.5f))
                                    last.animateTo(last.value.roundToInt().toFloat(), spring())
                                    if (!outerWheel && level == 2) openModule(last.value.roundToInt().mod(n))
                                }
                            },
                        )
                    },
            )

            // The wheels' tracks; the outer one tinted in each module's colour.
            val track = if (Look.dark) Look.tones.line else Look.tones.surface
            Canvas(Modifier.fillMaxSize().graphicsLayer { alpha = open }) {
                val band = BAND.toPx()
                fun arc(radius: Float, color: Color, start: Float, sweep: Float) = drawArc(
                    color = color,
                    startAngle = start,
                    sweepAngle = sweep,
                    useCenter = false,
                    topLeft = Offset(center.x - radius, center.y - radius),
                    size = Size(radius * 2, radius * 2),
                    style = Stroke(band),
                )
                arc(radiusModules, track, 170f, 110f)
                if (outer > 0f) {
                    arc(radiusSections, track.copy(alpha = outer), 170f, 110f)
                    for (index in sections.indices) {
                        val d = distance(index, sectionsAt.value, sections.size)
                        if (abs(d * STEP_SECTIONS) > HALF_ARC + STEP_SECTIONS) continue
                        val from = (MIDDLE + (d - 0.5f) * STEP_SECTIONS).coerceIn(170f, 280f)
                        val to = (MIDDLE + (d + 0.5f) * STEP_SECTIONS).coerceIn(170f, 280f)
                        arc(radiusSections, moduleColor(modules[sections[index].module]).copy(alpha = 0.30f * outer), from, to - from)
                    }
                }
            }

            if (!labels) {
                // Without the names, the item in the middle still says what it is.
                val onOuter = level == 2
                val middle by remember(onOuter) {
                    derivedStateOf {
                        if (onOuter) sectionsAt.value.roundToInt().mod(sections.size) else modulesAt.value.roundToInt().mod(modules.size)
                    }
                }
                val id = if (onOuter) sections[middle].id else modules[middle].id
                val module = modules[if (onOuter) sections[middle].module else middle]
                val icon = if (onOuter) place(radiusSections, STEP_SECTIONS, 0f) else place(radiusModules, STEP_MODULES, 0f)
                Text(
                    navLabel(context, id),
                    style = MaterialTheme.typography.titleMedium,
                    color = Color.White,
                    modifier = Modifier
                        .layout { measurable, constraints ->
                            val gap = BAND.toPx() / 2 + 10.dp.toPx()
                            // A long name wraps before it would reach the icons.
                            val room = (icon.x - gap - 8.dp.toPx()).roundToInt().coerceAtLeast(72.dp.roundToPx())
                            val placeable = measurable.measure(Constraints(maxWidth = room))
                            layout(constraints.maxWidth, constraints.maxHeight) {
                                val x = (icon.x - gap - placeable.width).roundToInt().coerceAtLeast(0)
                                val y = (icon.y - gap * 0.7f - placeable.height / 2f).roundToInt()
                                names.clear()
                                names[middle] = rect(x, y, placeable.width, placeable.height)
                                placeable.place(x, y)
                            }
                        }
                        .graphicsLayer { alpha = open }
                        .background(moduleColor(module), RoundedCornerShape(18.dp))
                        .padding(horizontal = 14.dp, vertical = 7.dp),
                )
            }
            if (labels) {
                // The names of the outermost wheel's items. Each sits to the
                // left of its own icon and moves with it. Where the icons
                // crowd, at the top of the quarter, names move up into the
                // free space, and a short line ties each to its icon's rim.
                val onOuter = level == 2
                val radius = if (onOuter) radiusSections else radiusModules
                val step = if (onOuter) STEP_SECTIONS else STEP_MODULES
                val reach = (HALF_ARC / step).toInt()
                val at by remember(onOuter) {
                    derivedStateOf { (if (onOuter) sectionsAt.value else modulesAt.value).roundToInt() }
                }
                val count = if (onOuter) sections.size else modules.size
                // From the top of the quarter down to its left end.
                val shown = (reach downTo -reach).map { (at + it).mod(count) }
                fun iconOf(index: Int) =
                    place(radius, step, distance(index, if (onOuter) sectionsAt.value else modulesAt.value, count))
                fun moduleOf(index: Int) = if (onOuter) sections[index].module else index
                val beside = with(density) { 14.dp.toPx() }
                val edge = with(density) { 12.dp.toPx() }
                val apart = with(density) { 6.dp.toPx() }
                val narrowest = with(density) { 72.dp.roundToPx() }
                // Where each name ended up, for the lines: x and y of the middle of its right side.
                val ends = remember { FloatArray(32) }
                Layout(
                    content = {
                        for (index in shown) {
                            val id = if (onOuter) sections[index].id else modules[index].id
                            // No Surface: that keeps every touch to itself, and [touched] is to get it.
                            Box(
                                Modifier
                                    .shadow(3.dp, RoundedCornerShape(12.dp))
                                    .background(Look.tones.surface, RoundedCornerShape(12.dp))
                                    .border(2.dp, moduleColor(modules[moduleOf(index)]), RoundedCornerShape(12.dp)),
                            ) {
                                Text(
                                    navLabel(context, id),
                                    color = Look.tones.ink,
                                    style = MaterialTheme.typography.labelLarge,
                                    maxLines = 2,
                                    modifier = Modifier.padding(horizontal = 10.dp, vertical = 5.dp),
                                )
                            }
                        }
                    },
                    modifier = Modifier.fillMaxSize().drawBehind {
                        shown.forEachIndexed { slot, index ->
                            val icon = iconOf(index)
                            val from = Offset(ends[2 * slot], ends[2 * slot + 1])
                            val way = icon - from
                            val length = way.getDistance()
                            val rim = item / 2 + 3.dp.toPx()
                            if (length > rim) {
                                drawLine(
                                    color = moduleColor(modules[moduleOf(index)]),
                                    start = from,
                                    end = from + way * ((length - rim) / length),
                                    strokeWidth = 2.dp.toPx(),
                                    cap = StrokeCap.Round,
                                )
                            }
                        }
                    },
                ) { measurables, constraints ->
                    val icons = shown.map(::iconOf)
                    // A name may be as wide as the room to the left of its icon, and wraps if that is not enough.
                    val placeables = measurables.mapIndexed { slot, measurable ->
                        val room = (icons[slot].x - item / 2 - beside - edge).roundToInt()
                        measurable.measure(Constraints(maxWidth = room.coerceAtLeast(narrowest)))
                    }
                    layout(constraints.maxWidth, constraints.maxHeight) {
                        // From the bottom up: each name at its icon's height, or above the name below it.
                        var ceiling = Float.MAX_VALUE
                        names.clear()
                        for (slot in placeables.indices.reversed()) {
                            val placeable = placeables[slot]
                            val right = (icons[slot].x - item / 2 - beside).coerceAtLeast(edge + placeable.width)
                            val middle = minOf(icons[slot].y, ceiling - apart - placeable.height / 2f)
                            ends[2 * slot] = right
                            ends[2 * slot + 1] = middle
                            val x = (right - placeable.width).roundToInt()
                            val y = (middle - placeable.height / 2f).roundToInt()
                            names[shown[slot]] = rect(x, y, placeable.width, placeable.height)
                            placeable.place(x, y)
                            ceiling = middle - placeable.height / 2f
                        }
                    }
                }
            }

            modules.forEachIndexed { index, module ->
                val owner by remember(index) {
                    derivedStateOf { level == 2 && sections[sectionsAt.value.roundToInt().mod(sections.size)].module == index }
                }
                WheelItem(navIcon(module.id), moduleColor(module), ringed = owner) {
                    val d = distance(index, modulesAt.value, modules.size)
                    val at = place(radiusModules, STEP_MODULES, d)
                    translationX = at.x - item / 2
                    translationY = at.y - item / 2
                    alpha = open * fade(d, STEP_MODULES)
                    scaleX = 1f + 0.12f * (1f - abs(d).coerceAtMost(1f))
                    scaleY = scaleX
                }
            }
            if (outer > 0f) {
                sections.forEachIndexed { index, section ->
                    WheelItem(navIcon(section.id), moduleColor(modules[section.module]), ringed = section.id == current) {
                        val d = distance(index, sectionsAt.value, sections.size)
                        val at = place(radiusSections, STEP_SECTIONS, d)
                        translationX = at.x - item / 2
                        translationY = at.y - item / 2
                        alpha = outer * fade(d, STEP_SECTIONS)
                    }
                }
            }

        }

        Orb(
            icon = navIcon(currentModule?.let { modules[it].id } ?: ""),
            color = currentModule?.let { moduleColor(modules[it]) } ?: Look.of(null).ink,
            ring = if (currentModule == null) modules.map(::moduleColor) else emptyList(),
            resting = level == 0,
            description = stringResource(if (level > 0) R.string.shell_menu_close else R.string.shell_menu),
            onClick = ::toggle,
            onLongClick = {
                // A long press explains the icons, opening the menu if need be.
                if (level == 0) toggle()
                labels = level > 0 && !labels
                haptics.performHapticFeedback(HapticFeedbackType.LongPress)
            },
            modifier = Modifier.align(Alignment.BottomEnd).padding(MARGIN),
        )
    }

    if (asList) {
        ModalBottomSheet(onDismissRequest = { asList = false }) {
            LazyColumn {
                for (module in modules) {
                    item(key = module.id) {
                        Text(
                            navLabel(context, module.id),
                            style = MaterialTheme.typography.titleMedium,
                            color = MaterialTheme.colorScheme.onSurfaceVariant,
                            modifier = Modifier.padding(horizontal = 24.dp, vertical = 8.dp),
                        )
                    }
                    for (section in module.sections) {
                        item(key = section) {
                            Row(
                                verticalAlignment = Alignment.CenterVertically,
                                modifier = Modifier
                                    .fillMaxWidth()
                                    .clickable(role = Role.Button) {
                                        asList = false
                                        onOpen(section)
                                    }
                                    .padding(horizontal = 24.dp, vertical = 12.dp),
                            ) {
                                Icon(navIcon(section), contentDescription = null, tint = moduleColor(module))
                                Text(navLabel(context, section), Modifier.padding(start = 16.dp))
                            }
                        }
                    }
                }
            }
        }
    }
}

/** An icon on a wheel. Its place comes from [layer], which is read while drawing, so a turning wheel composes nothing anew. */
@Composable
private fun WheelItem(
    icon: androidx.compose.ui.graphics.vector.ImageVector,
    color: Color,
    ringed: Boolean,
    layer: androidx.compose.ui.graphics.GraphicsLayerScope.() -> Unit,
) {
    Box(
        contentAlignment = Alignment.Center,
        modifier = Modifier
            .graphicsLayer(layer)
            .size(ITEM)
            .clip(CircleShape)
            .background(color)
            .then(if (ringed) Modifier.border(3.dp, Color.White, CircleShape) else Modifier)
            // The wheels are for the hand and the eye; a screen reader gets the list.
            .clearAndSetSemantics {},
    ) {
        Icon(icon, contentDescription = null, tint = Color.White)
    }
}

@OptIn(ExperimentalFoundationApi::class)
/** How long the resting orb takes for a breath, and how long it holds still before the next. */
private const val BREATH = 2800L
private const val REST = 3500L

@Composable
private fun Orb(
    icon: androidx.compose.ui.graphics.vector.ImageVector,
    color: Color,
    ring: List<Color>,
    resting: Boolean,
    description: String,
    onClick: () -> Unit,
    onLongClick: () -> Unit,
    modifier: Modifier = Modifier,
) {
    val context = LocalContext.current
    // People who have switched animations off get an orb that holds still.
    val moves = remember {
        Settings.Global.getFloat(context.contentResolver, Settings.Global.ANIMATOR_DURATION_SCALE, 1f) > 0f
    }
    // One breath, then a rest in which nothing is drawn: a pulse without a
    // pause would redraw the screen at its full rate for as long as it is on.
    // It is read where it is drawn, so a breath recomposes nothing either.
    val pulse = remember { mutableFloatStateOf(0f) }
    LaunchedEffect(resting && moves) {
        pulse.floatValue = 0f
        while (resting && moves) {
            val start = withInfiniteAnimationFrameMillis { it }
            do {
                val time = withInfiniteAnimationFrameMillis { it } - start
                pulse.floatValue = (1f - cos(2f * PI.toFloat() * (time.toFloat() / BREATH).coerceAtMost(1f))) / 2f
            } while (time < BREATH)
            delay(REST)
        }
    }
    Box(modifier.size(ORB), contentAlignment = Alignment.Center) {
        // The halo that breathes around the resting orb.
        Box(
            Modifier
                .fillMaxSize()
                .graphicsLayer {
                    scaleX = 1f + 0.35f * pulse.floatValue
                    scaleY = scaleX
                    alpha = 0.35f * (1f - pulse.floatValue)
                }
                .background(color, CircleShape),
        )
        Box(
            contentAlignment = Alignment.Center,
            modifier = Modifier
                .fillMaxSize()
                .graphicsLayer {
                    scaleX = 1f + 0.04f * pulse.floatValue
                    scaleY = scaleX
                }
                .shadow(8.dp, CircleShape)
                .clip(CircleShape)
                .background(color)
                .semantics { contentDescription = description }
                .combinedClickable(role = Role.Button, onClick = onClick, onLongClick = onLongClick),
        ) {
            // On screens of no module the orb wears the colours of all of them.
            if (ring.isNotEmpty()) Canvas(Modifier.fillMaxSize()) { moduleRing(ring, 3.5.dp.toPx(), inset = 4.dp.toPx()) }
            Icon(icon, contentDescription = null, tint = if (ring.isEmpty()) Color.White else Look.of(null).wash)
        }
    }
}
