package io.generalpawz.lafamilia.ui

import android.content.Context
import android.provider.Settings
import android.view.accessibility.AccessibilityManager
import androidx.activity.compose.BackHandler
import androidx.compose.animation.AnimatedContent
import androidx.compose.animation.Crossfade
import androidx.compose.animation.core.Animatable
import androidx.compose.animation.core.FastOutSlowInEasing
import androidx.compose.animation.core.exponentialDecay
import androidx.compose.animation.core.spring
import androidx.compose.animation.core.tween
import androidx.compose.animation.core.withInfiniteAnimationFrameMillis
import androidx.compose.animation.fadeIn
import androidx.compose.animation.fadeOut
import androidx.compose.animation.togetherWith
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.combinedClickable
import androidx.compose.foundation.gestures.awaitEachGesture
import androidx.compose.foundation.gestures.awaitFirstDown
import androidx.compose.foundation.gestures.detectDragGestures
import androidx.compose.foundation.gestures.detectTapGestures
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.wrapContentSize
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.Close
import androidx.compose.material.icons.filled.GridView
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableFloatStateOf
import androidx.compose.runtime.mutableStateMapOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.setValue
import androidx.compose.runtime.snapshotFlow
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.shadow
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.lerp
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.GraphicsLayerScope
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.graphics.drawscope.rotate
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.hapticfeedback.HapticFeedbackType
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.input.pointer.util.VelocityTracker
import androidx.compose.ui.layout.onGloballyPositioned
import androidx.compose.ui.layout.positionInRoot
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.LocalHapticFeedback
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.onClick
import androidx.compose.ui.semantics.role
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.compose.ui.util.lerp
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
import kotlinx.coroutines.Job
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.distinctUntilChanged
import kotlinx.coroutines.flow.drop
import kotlinx.coroutines.launch

// The dial's measures where there is room for all of it. The modules stand on
// a circle of their own; once one is chosen they draw in, and its sections
// stand around them.
private val ORB = 60.dp
private val MARGIN = 16.dp
private val RING = 128.dp
private val INNER = 68.dp
private val OUTER = 140.dp
private val ICON = 54.dp
private const val SMALL = 0.63f
private val HUB = 68.dp
private val LABEL = 98.dp

/** From the pane's lower edge to the dial's middle, and the room the dial needs above that. */
private val BELOW = 284.dp
private val ABOVE = 268.dp

/** How far a finger may slip and still have touched, not turned. */
private val SLIP = 18.dp

/** How long a finger that slides over a module rests there before it opens. */
private const val REST_MS = 180L

internal fun moduleColor(module: NavModule) = Color(0xFF000000 or module.color.toLong())

/** Whether the menu opens as a page at once, for whom the dial is not the thing. Kept on this phone. */
object MenuChoice {
    private var known by mutableStateOf<Boolean?>(null)
    private fun store(context: Context) = context.getSharedPreferences("menu", Context.MODE_PRIVATE)

    fun asPage(context: Context): Boolean = known ?: store(context).getBoolean("page", false).also { known = it }

    fun set(context: Context, page: Boolean) {
        known = page
        store(context).edit().putBoolean("page", page).apply()
    }
}

/** The position nearest to [from] at which the ring has item [index] at the top. */
private fun nearest(index: Int, from: Float, count: Int): Float = (index + count * ((from - index) / count).roundToInt()).toFloat()

private fun on(center: Offset, radius: Float, degrees: Float): Offset {
    val angle = Math.toRadians(degrees.toDouble())
    return center + Offset(cos(angle).toFloat(), sin(angle).toFloat()) * radius
}

/**
 * On which side of its icon a name stands: -1 above, 1 below. Names of the
 * upper icons stand above, so that they never lie between the rings. While a
 * turning icon changes sides its name is gone for a moment (0).
 */
private fun side(degrees: Float): Float = ((sin(Math.toRadians(degrees.toDouble())).toFloat() + 0.41f) / 0.07f).coerceIn(-1f, 1f)

/**
 * The menu: an orb in the corner that opens a dial with every module on it by
 * name. Touching one draws the modules in to a ring that can be turned, and
 * its sections open around it. The same menu is also a page: the icons fly
 * from the dial to their places on it.
 *
 * [current] is the section on screen, whose module the orb shows. [onVeil]
 * tells whether the menu hides what is behind it.
 */
@Composable
fun Radial(modules: List<NavModule>, current: String?, onOpen: (String) -> Unit, modifier: Modifier = Modifier, onVeil: (Boolean) -> Unit = {}) {
    if (modules.isEmpty()) return
    val context = LocalContext.current
    val density = LocalDensity.current
    val haptics = LocalHapticFeedback.current
    val scope = rememberCoroutineScope()
    val go by rememberUpdatedState(onOpen)
    val here = modules.indexOfFirst { current in it.sections }.takeIf { it >= 0 }
    val step = 360f / modules.size

    var isOpen by remember { mutableStateOf(false) }
    /** The module whose sections are shown; `null`: only the modules. */
    var chosen by remember { mutableStateOf<Int?>(null) }
    var asPage by remember { mutableStateOf(false) }
    /** Under a finger that came sliding from the orb. */
    var under by remember { mutableStateOf<Int?>(null) }

    val open = remember { Animatable(0f) }
    val inner = remember { Animatable(0f) }
    val page = remember { Animatable(0f) }
    val bloom = remember { Animatable(0f) }
    /** Which module is at the top of the ring. */
    val turn = remember { Animatable(0f) }
    /** Whether the sections follow the ring: when a hand turns it, not on the way to a module that was touched. */
    var following by remember { mutableStateOf(false) }
    /** Where the page has each module's icon. */
    val landing = remember { mutableStateMapOf<Int, Offset>() }
    var origin by remember { mutableStateOf(Offset.Zero) }
    var pressed by remember { mutableStateOf(Offset.Zero) }

    fun close() {
        isOpen = false
        scope.launch { open.animateTo(0f, tween(200)) }
    }

    fun toPage() {
        asPage = true
        scope.launch { page.animateTo(1f, tween(460, easing = FastOutSlowInEasing)) }
    }

    fun toDial() {
        scope.launch {
            page.animateTo(0f, tween(400, easing = FastOutSlowInEasing))
            asPage = false
        }
    }

    fun pick(index: Int) {
        following = false
        chosen = index
        scope.launch { turn.animateTo(nearest(index, turn.value, modules.size), spring(0.85f, 300f)) }
        scope.launch { inner.animateTo(1f, spring(0.8f, 380f)) }
    }

    fun back() {
        chosen = null
        scope.launch { inner.animateTo(0f, spring(0.8f, 380f)) }
    }

    /** Opens the menu, as the dial or [whole] as the page. */
    fun start(whole: Boolean) {
        isOpen = true
        chosen = null
        following = false
        asPage = whole
        landing.clear()
        scope.launch {
            // What the last time left behind goes before anything is seen.
            inner.snapTo(0f)
            page.snapTo(0f)
            turn.snapTo((here ?: 0).toFloat())
            launch { open.animateTo(1f, spring(0.78f, 320f)) }
            if (whole) page.animateTo(1f, tween(460, easing = FastOutSlowInEasing))
        }
    }

    LaunchedEffect(isOpen) { onVeil(isOpen) }
    BackHandler(enabled = isOpen) {
        when {
            asPage && !MenuChoice.asPage(context) -> toDial()
            !asPage && chosen != null -> back()
            else -> close()
        }
    }

    LaunchedEffect(chosen) {
        if (chosen != null) {
            bloom.snapTo(0f)
            bloom.animateTo(1f, spring(0.72f, 360f))
        }
    }
    // A tick in the hand for every module that passes the top; turned by hand, its sections come with it.
    LaunchedEffect(modules) {
        snapshotFlow { turn.value.roundToInt().mod(modules.size) }.distinctUntilChanged().drop(1).collect { top ->
            if (!isOpen) return@collect
            haptics.performHapticFeedback(HapticFeedbackType.TextHandleMove)
            if (following && chosen != null) chosen = top
        }
    }

    BoxWithConstraints(modifier.fillMaxSize().onGloballyPositioned { origin = it.positionInRoot() }) {
        val room = minOf(maxWidth / 360.dp, maxHeight / (BELOW + ABOVE))
        // On its side a phone has no room for the dial.
        val cramped = room < 0.8f
        val scale = room.coerceIn(0.5f, 1f)
        fun px(size: Dp) = with(density) { size.toPx() } * scale
        val corner = with(density) { Offset(constraints.maxWidth - (MARGIN + ORB / 2).toPx(), constraints.maxHeight - (MARGIN + ORB / 2).toPx()) }
        // In the middle of a phone; on a tablet near the hand that opened it.
        val center = Offset(if (maxWidth > 560.dp) constraints.maxWidth - px(230.dp) else constraints.maxWidth / 2f, constraints.maxHeight - px(BELOW))

        fun toggle(page: Boolean = false) {
            val reader = context.getSystemService(AccessibilityManager::class.java)?.isTouchExplorationEnabled == true
            if (isOpen) return close()
            start(whole = page || cramped || reader || MenuChoice.asPage(context))
        }

        fun angleOf(module: Int, at: Float) = -90f + (module - at) * step
        fun angleOf(section: Int, count: Int) = -90f + section * 360f / count

        /** What is at a place: an icon or its name. Asked of where things will stand, not of where they are flying. */
        fun near(at: Offset, spot: Offset, degrees: Float, reach: Dp, named: Boolean): Boolean {
            if ((at - spot).getDistance() < px(reach)) return true
            val away = at - spot - Offset(0f, side(degrees) * px(ICON / 2 + 20.dp))
            return named && abs(away.x) < px(LABEL / 2 - 4.dp) && abs(away.y) < px(22.dp)
        }

        fun sectionAt(at: Offset): String? {
            val sections = chosen?.let { modules[it].sections } ?: return null
            return sections.indices.filter { angleOf(it, sections.size).let { a -> near(at, on(center, px(OUTER), a), a, 34.dp, true) } }
                .minByOrNull { (on(center, px(OUTER), angleOf(it, sections.size)) - at).getDistance() }?.let { sections[it] }
        }

        fun moduleAt(at: Offset): Int? {
            val alone = chosen == null
            val radius = px(if (alone) RING else INNER)
            return modules.indices.filter { angleOf(it, turn.targetValue).let { a -> near(at, on(center, radius, a), a, if (alone) 34.dp else 25.dp, alone) } }
                .minByOrNull { (on(center, radius, angleOf(it, turn.targetValue)) - at).getDistance() }
        }

        fun visit(section: String) {
            close()
            go(section)
        }

        fun touched(at: Offset) {
            val away = (at - center).getDistance()
            val section = sectionAt(at)
            val module = moduleAt(at)
            when {
                section != null -> visit(section)
                module != null -> pick(module)
                away < px(HUB / 2) -> if (chosen != null) back() else toPage()
                // A near miss closes nothing.
                away < px(OUTER + ICON) -> Unit
                chosen != null -> back()
                else -> close()
            }
        }

        if (open.value > 0f) {
            val ground = Look.tones.wash
            val glow = modules.map(::moduleColor)
            val tint = chosen?.let { moduleColor(modules[it]) } ?: glow.first()
            Canvas(
                Modifier
                    .fillMaxSize()
                    .pointerInput(modules, center) { detectTapGestures { if (isOpen && !asPage) touched(it) } }
                    // Where the finger came down: a drag begins to be told of only some way further on.
                    .pointerInput(Unit) { awaitEachGesture { pressed = awaitFirstDown(requireUnconsumed = false).position } }
                    .pointerInput(modules, center) {
                        // A drag turns the ring; letting go lets it run on and settle on a module.
                        val tracker = VelocityTracker()
                        var began = center
                        var finger = center
                        var turning = false
                        fun settle(perSecond: Float) = scope.launch {
                            turn.animateDecay(perSecond, exponentialDecay(frictionMultiplier = 2.5f))
                            turn.animateTo(turn.value.roundToInt().toFloat(), spring())
                        }
                        detectDragGestures(
                            onDragStart = {
                                began = pressed
                                turning = false
                                tracker.resetTracking()
                            },
                            onDrag = { change, drag ->
                                val now = change.position
                                tracker.addPosition(change.uptimeMillis, now)
                                change.consume()
                                if (!turning && (now - began).getDistance() < SLIP.toPx()) return@detectDragGestures
                                // The way to here was part of the turn: what a slip allows for is not taken off it.
                                val before = if (turning) now - drag else began
                                turning = true
                                following = true
                                finger = now
                                var turned = Math.toDegrees((atan2(now.y - center.y, now.x - center.x) - atan2(before.y - center.y, before.x - center.x)).toDouble()).toFloat()
                                if (turned > 180f) turned -= 360f
                                if (turned < -180f) turned += 360f
                                scope.launch { turn.snapTo(turn.value - turned / step) }
                            },
                            onDragCancel = { settle(0f) },
                            onDragEnd = end@{
                                if (!turning) return@end touched(began)
                                val speed = tracker.calculateVelocity()
                                // Only the part of the fling along the ring counts.
                                val arm = finger - center
                                val reach = arm.getDistance().coerceAtLeast(px(INNER))
                                val along = (-speed.x * arm.y + speed.y * arm.x) / reach
                                settle(-Math.toDegrees((along / reach).toDouble()).toFloat() / step)
                            },
                        )
                    },
            ) {
                // The ground spreads from the orb over everything behind it.
                val whole = hypot(size.width, size.height)
                drawCircle(ground, radius = whole * open.value.coerceIn(0f, 1f), center = corner)
                val shown = (open.value * (1f - page.value)).coerceIn(0f, 1f)
                // A soft light in the colours of the modules, and in the colour of the one that is open.
                rotate(-90f - turn.value * step - step / 2, center) {
                    drawCircle(
                        Brush.sweepGradient(glow + glow.first(), center), radius = lerp(px(RING), px(INNER), inner.value), center = center,
                        alpha = 0.16f * shown, style = Stroke(lerp(px(84.dp), px(46.dp), inner.value)),
                    )
                }
                if (inner.value > 0f) {
                    drawCircle(
                        Brush.radialGradient(0.45f to tint.copy(alpha = 0.22f), 0.8f to tint.copy(alpha = 0.10f), 1f to Color.Transparent, center = center, radius = px(OUTER + 64.dp)),
                        radius = px(OUTER + 64.dp), center = center, alpha = shown * inner.value.coerceIn(0f, 1f),
                    )
                    drawCircle(tint.copy(alpha = 0.35f), radius = px(OUTER) * bloom.value, center = center, alpha = shown * inner.value.coerceIn(0f, 1f), style = Stroke(1.5.dp.toPx()))
                }
            }

            /** Shows a thing with its middle at a place that is asked for while drawing. */
            fun Modifier.at(show: GraphicsLayerScope.() -> Offset) = graphicsLayer {
                val spot = show()
                translationX = spot.x - size.width / 2
                translationY = spot.y - size.height / 2
            }

            // What the dial is about, over it.
            AnimatedContent(
                chosen, transitionSpec = { fadeIn(tween(180)) togetherWith fadeOut(tween(120)) }, label = "title",
                modifier = Modifier.width(300.dp).at {
                    alpha = (open.value * (1f - page.value * 2)).coerceIn(0f, 1f)
                    Offset(center.x, center.y - px(ABOVE - 26.dp))
                },
            ) { module ->
                Text(
                    if (module == null) stringResource(R.string.shell_menu_where) else navLabel(context, modules[module].id),
                    style = MaterialTheme.typography.headlineMedium, textAlign = TextAlign.Center, color = Look.tones.ink, modifier = Modifier.width(300.dp),
                )
            }

            // The middle: to the page, and back from the sections.
            val middle = stringResource(if (chosen == null) R.string.shell_menu_page else R.string.shell_menu_back)
            Box(
                (if (asPage) Modifier.clearAndSetSemantics {} else Modifier.semantics {
                    contentDescription = middle
                    role = Role.Button
                    onClick { if (chosen == null) toPage() else back(); true }
                }).size(HUB).at {
                    alpha = (open.value * (1f - page.value * 2)).coerceIn(0f, 1f)
                    scaleX = scale * lerp(1f, 0.86f, inner.value) * open.value.coerceAtLeast(0f)
                    scaleY = scaleX
                    center
                }.clip(CircleShape).background(chosen?.let { moduleColor(modules[it]) } ?: Look.tones.surface),
                contentAlignment = Alignment.Center,
            ) {
                Crossfade(chosen, label = "hub") { module ->
                    Box(Modifier.fillMaxSize(), contentAlignment = Alignment.Center) {
                        if (module == null) {
                            Canvas(Modifier.fillMaxSize()) { moduleRing(glow, 3.5.dp.toPx(), inset = 3.dp.toPx()) }
                            Icon(Icons.Filled.GridView, contentDescription = null, tint = Look.tones.ink, modifier = Modifier.size(26.dp))
                        } else {
                            Icon(navIcon(modules[module].id), contentDescription = null, tint = Color.White, modifier = Modifier.size(32.dp))
                        }
                    }
                }
            }

            chosen?.let { module ->
                val sections = modules[module].sections
                sections.forEachIndexed { index, section ->
                    val degrees = angleOf(index, sections.size)
                    DialItem(
                        navIcon(section), navLabel(context, section), moduleColor(modules[module]), marked = section == current, live = !asPage, onClick = { visit(section) }, named = { bloom.value },
                        side = { side(degrees) },
                        modifier = Modifier.at {
                            // One after the other, out of the ring.
                            val out = (bloom.value * 1.5f - 0.5f * index / sections.size).coerceIn(0f, 1.1f)
                            alpha = (out * open.value * (1f - page.value * 2.5f)).coerceIn(0f, 1f)
                            scaleX = scale * lerp(0.4f, 1f, out)
                            scaleY = scaleX
                            on(center, lerp(px(INNER), px(OUTER), out), degrees)
                        },
                    )
                }
            }

            if (asPage) {
                Box(Modifier.fillMaxSize().graphicsLayer {
                    alpha = ((page.value - 0.45f) / 0.55f).coerceIn(0f, 1f) * open.value.coerceIn(0f, 1f)
                    translationY = (1f - page.value) * 48.dp.toPx()
                }) {
                    AllPlaces(modules, current, landed = { page.value >= 1f && open.value >= 1f }, onPlace = { index, spot -> landing[index] = spot - origin }, onOpen = ::visit, onDial = if (cramped) null else ::toDial)
                }
            }

            modules.forEachIndexed { index, module ->
                val label = navLabel(context, module.id)
                DialItem(
                    navIcon(module.id), label, moduleColor(module), marked = if (chosen == null) index == here else index == chosen, live = !asPage, onClick = { pick(index) },
                    // Drawn in, the ring has icons only: the middle and the title say which one is open.
                    named = { (1f - inner.value * 2f) * (1f - page.value * 3f) },
                    side = { side(angleOf(index, turn.value)) },
                    modifier = Modifier.at {
                        val dial = on(center, lerp(px(RING), px(INNER), inner.value), angleOf(index, turn.value))
                        val end = landing[index]
                        val way = if (end == null) 0f else page.value
                        // On the page its own icons take over once these have landed.
                        alpha = if (page.value >= 1f && open.value >= 1f) 0f else open.value.coerceIn(0f, 1f)
                        val large = scale * lerp(1f, SMALL, inner.value) * (if (under == index) 1.18f else 1f)
                        scaleX = lerp(large, LANDED / ICON, way) * lerp(0.4f, 1f, open.value)
                        scaleY = scaleX
                        lerp(corner, if (end == null) dial else lerp(dial, end, way), open.value)
                    },
                )
            }

            // The other way to show the same menu. The page has the way back beside its title.
            Row(
                Modifier
                    .align(Alignment.BottomStart).padding(start = MARGIN, bottom = MARGIN + (ORB - 48.dp) / 2)
                    .graphicsLayer { alpha = (open.value * (1f - page.value * 2)).coerceIn(0f, 1f) }
                    .then(if (asPage) Modifier.clearAndSetSemantics {} else Modifier)
                    .height(48.dp).shadow(4.dp, CircleShape).background(Look.tones.surface, CircleShape).clip(CircleShape)
                    .clickable(enabled = isOpen && !asPage, role = Role.Button, onClick = ::toPage)
                    .padding(horizontal = 18.dp),
                verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(10.dp),
            ) {
                Icon(Icons.Filled.GridView, contentDescription = null, tint = Look.tones.ink, modifier = Modifier.size(20.dp))
                Text(stringResource(R.string.shell_menu_page), style = MaterialTheme.typography.labelLarge, color = Look.tones.ink)
            }
        }

        Orb(
            icon = if (isOpen) Icons.Filled.Close else navIcon(here?.let { modules[it].id } ?: ""),
            color = if (isOpen) Look.of(null).ink else here?.let { moduleColor(modules[it]) } ?: Look.of(null).ink,
            ring = if (here == null && !isOpen) modules.map(::moduleColor) else emptyList(),
            light = here != null && !isOpen,
            resting = !isOpen,
            description = stringResource(if (isOpen) R.string.shell_menu_close else R.string.shell_menu),
            onClick = { toggle() },
            onLongClick = {
                haptics.performHapticFeedback(HapticFeedbackType.LongPress)
                if (!isOpen) toggle(page = true) else if (!asPage) toPage()
            },
            // In one go: from the orb over a module, whose sections open while the finger rests on it, to a section.
            modifier = Modifier.align(Alignment.BottomEnd).padding(MARGIN).pointerInput(modules, center) {
                var finger = corner
                var rest: Job? = null
                detectDragGestures(
                    onDragStart = {
                        finger = corner + it - Offset(size.width / 2f, size.height / 2f)
                        if (!isOpen) toggle()
                    },
                    onDrag = { change, drag ->
                        change.consume()
                        finger += drag
                        val module = if (asPage || sectionAt(finger) != null) null else moduleAt(finger)
                        if (module != under) {
                            under = module
                            rest?.cancel()
                            if (module != null && module != chosen) {
                                rest = scope.launch {
                                    delay(REST_MS)
                                    haptics.performHapticFeedback(HapticFeedbackType.TextHandleMove)
                                    pick(module)
                                }
                            }
                        }
                    },
                    onDragCancel = {
                        rest?.cancel()
                        under = null
                    },
                    onDragEnd = {
                        rest?.cancel()
                        under = null
                        if (!asPage) sectionAt(finger)?.let(::visit) ?: moduleAt(finger)?.let(::pick)
                    },
                )
            },
        )
    }
}

/** An icon of the dial with its name. Its place comes from [modifier], [named] and [side], read while drawing: a turning ring composes nothing anew. */
@Composable
private fun DialItem(icon: ImageVector, name: String, color: Color, marked: Boolean, live: Boolean, onClick: () -> Unit, named: () -> Float, side: () -> Float, modifier: Modifier) {
    Box(
        // While the page is shown, only the page is read out.
        modifier.size(ICON).then(if (!live) Modifier.clearAndSetSemantics {} else Modifier.semantics(mergeDescendants = true) {
            role = Role.Button
            onClick { onClick(); true }
        }),
        contentAlignment = Alignment.Center,
    ) {
        Box(
            Modifier.fillMaxSize().shadow(3.dp, CircleShape).clip(CircleShape).background(color).then(if (marked) Modifier.border(3.dp, Look.tones.ink, CircleShape) else Modifier),
            contentAlignment = Alignment.Center,
        ) { Icon(icon, contentDescription = null, tint = Color.White, modifier = Modifier.size(26.dp)) }
        // Large type has its limit here, where names stand around a ring. The page has none.
        val grown = LocalDensity.current.fontScale
        val style = MaterialTheme.typography.labelMedium
        val share = minOf(grown, 1.2f) / grown
        Text(
            name, style = style.copy(fontSize = style.fontSize * share, lineHeight = style.lineHeight * share), color = Look.tones.ink, textAlign = TextAlign.Center, maxLines = 2, overflow = TextOverflow.Ellipsis,
            modifier = Modifier.wrapContentSize(unbounded = true).width(LABEL).graphicsLayer {
                val where = side()
                translationY = where * (ICON.toPx() / 2 + 5.dp.toPx() + size.height / 2)
                alpha = (named() * abs(where)).coerceIn(0f, 1f)
            },
        )
    }
}

/** How long the resting orb takes for a breath, and how long it holds still before the next. */
private const val BREATH = 2800L
private const val REST = 3500L

@Composable
private fun Orb(
    icon: ImageVector,
    color: Color,
    ring: List<Color>,
    light: Boolean,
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
            Crossfade(icon, label = "orb") { Icon(it, contentDescription = null, tint = if (light) Color.White else Look.of(null).wash) }
        }
    }
}
