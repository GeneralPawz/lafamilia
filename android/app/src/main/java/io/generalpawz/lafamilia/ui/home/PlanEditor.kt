package io.generalpawz.lafamilia.ui.home

import androidx.compose.foundation.Canvas
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.gestures.awaitEachGesture
import androidx.compose.foundation.gestures.awaitFirstDown
import androidx.compose.foundation.gestures.calculateCentroid
import androidx.compose.foundation.gestures.calculatePan
import androidx.compose.foundation.gestures.calculateZoom
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.offset
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.filled.RotateRight
import androidx.compose.material.icons.filled.Add
import androidx.compose.material.icons.filled.Chair
import androidx.compose.material.icons.filled.ControlPoint
import androidx.compose.material.icons.filled.DeleteOutline
import androidx.compose.material.icons.filled.DoorFront
import androidx.compose.material.icons.filled.Inventory2
import androidx.compose.material.icons.filled.Remove
import androidx.compose.material.icons.filled.Tune
import androidx.compose.material.icons.filled.ViewInAr
import androidx.compose.material.icons.filled.Window
import androidx.compose.material.icons.filled.ZoomOutMap
import androidx.compose.material.icons.outlined.MeetingRoom
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableFloatStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.geometry.CornerRadius
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Rect
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.Path
import androidx.compose.ui.graphics.StrokeCap
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.graphics.drawscope.rotate
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.input.pointer.positionChange
import androidx.compose.ui.layout.onSizeChanged
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.onClick
import androidx.compose.ui.semantics.role
import androidx.compose.ui.semantics.selected
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.drawText
import androidx.compose.ui.text.rememberTextMeasurer
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.IntOffset
import androidx.compose.ui.unit.IntSize
import androidx.compose.ui.unit.dp
import io.generalpawz.lafamilia.R
import io.generalpawz.lafamilia.core.FurnitureInfo
import io.generalpawz.lafamilia.core.HomePlan
import io.generalpawz.lafamilia.core.OpeningInfo
import io.generalpawz.lafamilia.core.OpeningSpot
import io.generalpawz.lafamilia.core.OpeningType
import io.generalpawz.lafamilia.core.PlanHit
import io.generalpawz.lafamilia.core.PlanPoint
import io.generalpawz.lafamilia.core.RoomInfo
import io.generalpawz.lafamilia.core.furnitureShapes
import io.generalpawz.lafamilia.core.planDragCorner
import io.generalpawz.lafamilia.core.planDragRoom
import io.generalpawz.lafamilia.core.planDragWall
import io.generalpawz.lafamilia.core.planHit
import io.generalpawz.lafamilia.core.planOpeningSpot
import io.generalpawz.lafamilia.ui.Scope
import io.generalpawz.lafamilia.ui.kit.Empty
import io.generalpawz.lafamilia.ui.kit.Field
import io.generalpawz.lafamilia.ui.kit.Look
import io.generalpawz.lafamilia.ui.kit.Radius
import io.generalpawz.lafamilia.ui.kit.RoundButton
import io.generalpawz.lafamilia.ui.kit.Sheet
import io.generalpawz.lafamilia.ui.kit.SideButton
import io.generalpawz.lafamilia.ui.kit.Space
import io.generalpawz.lafamilia.ui.stock.shapeIcon
import kotlin.math.abs
import kotlin.math.hypot
import kotlin.math.max
import kotlin.math.min
import kotlin.math.roundToInt

/** What is selected on the plan. Every selection lies in a room. */
private sealed interface Selection {
    val room: String

    data class Whole(override val room: String) : Selection
    data class Corner(override val room: String, val corner: Int) : Selection
    data class Wall(override val room: String, val wall: Int, val at: Int) : Selection
    data class Opening(override val room: String, val id: String) : Selection
    data class Thing(override val room: String, val id: String) : Selection
}

/** What a finger is moving, and what letting go will write. */
private sealed interface Drag {
    data class Corner(val room: String, val corner: Int) : Drag
    data class Wall(val room: String, val wall: Int) : Drag
    data class Whole(val room: String) : Drag
    data class Opening(val room: String, val opening: OpeningInfo) : Drag
    data class Thing(val thing: FurnitureInfo) : Drag
}

/** The least that a finger is given to take hold of on the plan. */
private val HANDLE = 48.dp

private val DOOR = Color(0xFFA1887F)
private val WINDOW = Color(0xFF42A5F5)

private fun HomePlan.room(id: String?): RoomInfo? = rooms.firstOrNull { it.id == id }

private fun HomePlan.with(room: RoomInfo): HomePlan = copy(rooms = rooms.map { if (it.id == room.id) room else it })

/**
 * The plan of one storey, to look at and to change: tap selects, a drag
 * moves what is selected, anything else moves the plan itself.
 *
 * The screen decides nothing about the plan: what a touch hits and where a
 * drag ends come from the core, and so does every change.
 */
@OptIn(ExperimentalLayoutApi::class)
@Composable
fun PlanEditor(scope: Scope, plan: HomePlan, modifier: Modifier = Modifier) {
    val model = scope.model
    val canEdit = scope.canEdit
    val nav = scope.nav
    val level = nav.level
    var selection by remember { mutableStateOf<Selection?>(null) }
    // The plan as a drag in progress would leave it, and whether it may stay so.
    var draft by remember { mutableStateOf<HomePlan?>(null) }
    var draftValid by remember { mutableStateOf(true) }
    // Pixels per centimetre, and where the plan's zero is on the screen.
    var scale by remember { mutableFloatStateOf(0f) }
    var offset by remember { mutableStateOf(Offset.Zero) }
    var size by remember { mutableStateOf(IntSize.Zero) }
    var picking by remember { mutableStateOf(false) }
    var editing by remember { mutableStateOf(false) }

    val density = LocalDensity.current
    val current by rememberUpdatedState(plan)
    val shown = draft ?: plan
    val selectedRoom = shown.room(selection?.room)?.takeIf { it.level == level }
    if (selection != null && selectedRoom == null && draft == null) selection = null
    // A room that was just made is chosen, ready to be pulled into shape.
    LaunchedEffect(nav.made, plan) {
        nav.made?.takeIf { made -> plan.rooms.any { it.id == made } }?.let {
            selection = Selection.Whole(it)
            nav.made = null
        }
    }

    fun fit() {
        if (size.width == 0) return
        val points = current.rooms.filter { it.level == level }.flatMap { it.outline }
        if (points.isEmpty()) {
            scale = size.width / 800f
            offset = Offset(size.width / 2f, size.height / 2f)
            return
        }
        val (left, right) = points.minOf { it.x } to points.maxOf { it.x }
        val (top, bottom) = points.minOf { it.y } to points.maxOf { it.y }
        // Room above for the controls, and below for the chosen part's buttons, two rows of them, and the menu's orb.
        val (above, below) = with(density) { 104.dp.toPx() to 210.dp.toPx() }
        val usable = Size(size.width * 0.86f, (size.height - above - below).coerceAtLeast(size.height * 0.3f))
        scale = min(usable.width / max(right - left, 100), usable.height / max(bottom - top, 100))
        offset = Offset(
            size.width / 2f - (left + right) / 2f * scale,
            above + usable.height / 2f - (top + bottom) / 2f * scale,
        )
    }
    val roomsHere = plan.rooms.count { it.level == level }
    LaunchedEffect(level, size, roomsHere) { fit() }

    // A change that the core refuses leaves no draft behind either.
    LaunchedEffect(scope.state.revision) { draft = null }
    fun change(message: String? = null, onDone: () -> Unit = {}, block: suspend (io.generalpawz.lafamilia.core.Core, String) -> Unit) =
        model.change(message, onDone = { draft = null; onDone() }, block = block)

    val colors = MaterialTheme.colorScheme
    val measurer = rememberTextMeasurer()
    val labelStyle = MaterialTheme.typography.labelLarge.copy(color = colors.onSurface)
    val smallStyle = MaterialTheme.typography.labelSmall.copy(color = colors.onSurfaceVariant)

    Box(modifier.fillMaxSize().onSizeChanged { size = it }) {
        Canvas(
            Modifier
                .fillMaxSize()
                .pointerInput(canEdit) {
                    awaitEachGesture {
                        val down = awaitFirstDown(requireUnconsumed = false)
                        if (scale <= 0f) return@awaitEachGesture
                        val base = current
                        val start = down.position
                        fun onPlan(at: Offset) =
                            PlanPoint(((at.x - offset.x) / scale).roundToInt(), ((at.y - offset.y) / scale).roundToInt())
                        // A thumb takes hold of a handle within half of the 48 dp that it is given.
                        val reach = (HANDLE.toPx() / 2 / scale).roundToInt().coerceAtLeast(4)
                        val snap = (10.dp.toPx() / scale).roundToInt().coerceIn(3, 40)
                        val hit = planHit(base, nav.level, onPlan(start), reach, selection?.room)
                        val drag = if (canEdit) dragFor(hit, selection, base) else null
                        var moved = false
                        var twoFingers = false
                        // What letting go writes.
                        var outline: List<PlanPoint>? = null
                        var step: PlanPoint? = null
                        var spot: OpeningSpot? = null
                        var thing: FurnitureInfo? = null

                        while (true) {
                            val event = awaitPointerEvent()
                            val pressed = event.changes.filter { it.pressed }
                            if (pressed.isEmpty()) break
                            if (pressed.size >= 2) {
                                // A second finger: the drag is off, the plan zooms and moves.
                                twoFingers = true
                                draft = null
                                val centroid = event.calculateCentroid(useCurrent = false)
                                val next = (scale * event.calculateZoom()).coerceIn(0.05f, 12f)
                                offset = centroid + event.calculatePan() - (centroid - offset) * (next / scale)
                                scale = next
                                event.changes.forEach { it.consume() }
                                continue
                            }
                            if (twoFingers) continue
                            val finger = pressed.first()
                            val total = finger.position - start
                            if (!moved && total.getDistance() > viewConfiguration.touchSlop) moved = true
                            if (!moved) continue
                            finger.consume()
                            val dx = (total.x / scale).roundToInt()
                            val dy = (total.y / scale).roundToInt()
                            when (drag) {
                                null -> offset += finger.positionChange()
                                is Drag.Corner -> {
                                    val room = base.room(drag.room) ?: continue
                                    val from = room.outline[drag.corner]
                                    val result = planDragCorner(
                                        base, drag.room, drag.corner.toUInt(), PlanPoint(from.x + dx, from.y + dy), snap,
                                    )
                                    outline = result.outline.takeIf { result.valid }
                                    draftValid = result.valid
                                    draft = base.with(room.copy(outline = result.outline))
                                }
                                is Drag.Wall -> {
                                    val room = base.room(drag.room) ?: continue
                                    val result = planDragWall(base, drag.room, drag.wall.toUInt(), dx, dy, snap)
                                    outline = result.outline.takeIf { result.valid }
                                    draftValid = result.valid
                                    draft = base.with(room.copy(outline = result.outline))
                                }
                                is Drag.Whole -> {
                                    val room = base.room(drag.room) ?: continue
                                    val by = planDragRoom(base, drag.room, dx, dy, snap)
                                    step = by
                                    draftValid = true
                                    draft = base.with(
                                        room.copy(
                                            outline = room.outline.map { PlanPoint(it.x + by.x, it.y + by.y) },
                                            middle = PlanPoint(room.middle.x + by.x, room.middle.y + by.y),
                                            furniture = room.furniture.map { it.copy(x = it.x + by.x, y = it.y + by.y) },
                                        ),
                                    )
                                }
                                is Drag.Opening -> {
                                    val room = base.room(drag.room) ?: continue
                                    val to = planOpeningSpot(base, drag.room, onPlan(finger.position), drag.opening.width)
                                        ?: continue
                                    spot = to
                                    draftValid = true
                                    draft = base.with(
                                        room.copy(
                                            openings = room.openings.map {
                                                if (it.id == drag.opening.id) it.copy(wall = to.wall, at = to.at, width = to.width) else it
                                            },
                                        ),
                                    )
                                }
                                is Drag.Thing -> {
                                    val to = drag.thing.copy(x = drag.thing.x + dx, y = drag.thing.y + dy)
                                    thing = to
                                    draftValid = true
                                    draft = base.copy(
                                        rooms = base.rooms.map { room ->
                                            room.copy(furniture = room.furniture.map { if (it.id == to.id) to else it })
                                        },
                                    )
                                }
                            }
                        }

                        when {
                            twoFingers -> draft = null
                            !moved -> selection = selectionFor(hit)
                            drag == null -> Unit
                            drag is Drag.Corner && outline != null -> change { core, space -> core.setOutline(space, drag.room, outline) }
                            drag is Drag.Wall && outline != null -> change { core, space -> core.setOutline(space, drag.room, outline) }
                            drag is Drag.Whole && step != null -> change { core, space -> core.moveRoom(space, drag.room, step.x, step.y) }
                            drag is Drag.Opening && spot != null ->
                                change { core, space -> core.setOpening(space, drag.opening.id, spot.wall, spot.at, spot.width) }
                            drag is Drag.Thing && thing != null -> change { core, space -> core.setFurniture(space, thing) }
                            else -> draft = null
                        }
                    }
                },
        ) {
            if (scale <= 0f) return@Canvas
            fun at(point: PlanPoint) = Offset(offset.x + point.x * scale, offset.y + point.y * scale)
            val wallWidth = max(12f * scale, 2.dp.toPx())

            // A line every metre, where metres are wide enough to tell apart.
            if (scale * 100 > 14.dp.toPx()) {
                val metre = scale * 100
                var x = offset.x % metre
                while (x < this.size.width) {
                    drawLine(colors.outlineVariant.copy(alpha = 0.35f), Offset(x, 0f), Offset(x, this.size.height))
                    x += metre
                }
                var y = offset.y % metre
                while (y < this.size.height) {
                    drawLine(colors.outlineVariant.copy(alpha = 0.35f), Offset(0f, y), Offset(this.size.width, y))
                    y += metre
                }
            }

            val rooms = shown.rooms.filter { it.level == level }
            val paths = rooms.associate { room ->
                room.id to Path().apply {
                    room.outline.forEachIndexed { i, point -> at(point).let { if (i == 0) moveTo(it.x, it.y) else lineTo(it.x, it.y) } }
                    close()
                }
            }
            for (room in rooms) {
                val selected = room.id == selection?.room
                drawPath(paths.getValue(room.id), if (selected) colors.primaryContainer else colors.surfaceVariant)
            }
            for (room in rooms) {
                val selected = room.id == selection?.room
                val color = when {
                    selected && draft != null && !draftValid -> colors.error
                    selected -> colors.primary
                    else -> colors.onSurface
                }
                drawPath(paths.getValue(room.id), color, style = Stroke(wallWidth))
            }
            // What a wall's length must not cover: doors and windows, and the rooms' names.
            val taken = mutableListOf<Rect>()
            for (room in rooms) {
                for (opening in room.openings) {
                    val wall = opening.wall.toInt()
                    if (wall >= room.outline.size) continue
                    val (a, b) = at(room.outline[wall]) to at(room.outline[(wall + 1) % room.outline.size])
                    val length = (b - a).getDistance()
                    if (length <= 0f) continue
                    val along = (b - a) / length
                    val from = a + along * ((opening.at - opening.width / 2f) * scale)
                    val to = a + along * ((opening.at + opening.width / 2f) * scale)
                    val selected = (selection as? Selection.Opening)?.id == opening.id
                    // The wall gives way, and the opening shows in its own colour.
                    drawLine(colors.surface, from, to, wallWidth * 1.15f)
                    drawLine(
                        if (opening.kind == OpeningType.DOOR) DOOR else WINDOW,
                        from, to, max(wallWidth * if (selected) 1.1f else 0.8f, 4.dp.toPx()), StrokeCap.Round,
                    )
                    if (selected) drawLine(colors.primary, from, to, wallWidth * 0.3f, StrokeCap.Round)
                    taken += Rect(Offset(min(from.x, to.x), min(from.y, to.y)), Offset(max(from.x, to.x), max(from.y, to.y))).inflate(wallWidth)
                }
            }
            for (room in rooms) {
                for (thing in room.furniture) {
                    val selected = (selection as? Selection.Thing)?.id == thing.id
                    val centre = at(PlanPoint(thing.x, thing.y))
                    val box = Size(thing.width * scale, thing.depth * scale)
                    rotate(thing.turn.toFloat(), centre) {
                        val corner = centre - Offset(box.width / 2, box.height / 2)
                        drawRoundRect(colors.surfaceContainerLowest, corner, box, CornerRadius(2.dp.toPx()))
                        drawRoundRect(
                            if (selected) colors.primary else colors.secondary, corner, box, CornerRadius(2.dp.toPx()),
                            style = Stroke(if (selected) 3.dp.toPx() else 1.dp.toPx()),
                        )
                    }
                }
            }
            for (room in rooms) {
                val name = measurer.measure(room.name, labelStyle)
                val area = measurer.measure(number(room.area) + " m²", smallStyle)
                val widest = room.outline.maxOf { it.x } - room.outline.minOf { it.x }
                if (name.size.width < widest * scale) {
                    val middle = at(room.middle)
                    // The name stays readable on top of a sofa.
                    val wide = max(name.size.width, area.size.width) + 12.dp.toPx()
                    val tall = name.size.height + area.size.height + 6.dp.toPx()
                    drawRoundRect(
                        (if (room.id == selection?.room) colors.primaryContainer else colors.surfaceVariant).copy(alpha = 0.86f),
                        middle - Offset(wide / 2, name.size.height + 3.dp.toPx()), Size(wide, tall), CornerRadius(8.dp.toPx()),
                    )
                    taken += Rect(middle - Offset(wide / 2, name.size.height + 3.dp.toPx()), Size(wide, tall))
                    drawText(name, topLeft = middle - Offset(name.size.width / 2f, name.size.height.toFloat()))
                    drawText(area, topLeft = middle - Offset(area.size.width / 2f, 0f))
                }
            }
            // The selected room shows how long its walls are and where to take hold of it.
            selectedRoom?.let { room ->
                val n = room.outline.size
                val picked = (selection as? Selection.Wall)?.wall
                if (picked != null && picked < n) drawLine(colors.tertiary, at(room.outline[picked]), at(room.outline[(picked + 1) % n]), wallWidth * 1.4f, StrokeCap.Round)
                room.outline.forEach { taken += Rect(at(it), 9.dp.toPx()) }
                val pad = Offset(4.dp.toPx(), 1.dp.toPx())
                // The chosen wall finds its place first: its length is what the person is after.
                for (i in (0 until n).sortedBy { it != picked }) {
                    val (p, q) = room.outline[i] to room.outline[(i + 1) % n]
                    val (a, b) = at(p) to at(q)
                    val metres = hypot((q.x - p.x).toDouble(), (q.y - p.y).toDouble()) / 100
                    val text = measurer.measure(number(metres) + " m", smallStyle.copy(color = colors.onPrimary))
                    val size = Size(text.size.width + 2 * pad.x, text.size.height + 2 * pad.y)
                    val chip = lengthSpot(a, b, size, wallWidth, taken, must = i == picked) ?: continue
                    taken += chip
                    drawRoundRect(if (i == picked) colors.tertiary else colors.primary, chip.topLeft, size, CornerRadius(6.dp.toPx()))
                    drawText(text, if (i == picked) colors.onTertiary else colors.onPrimary, chip.topLeft + pad)
                }
                room.outline.forEachIndexed { i, point ->
                    val chosen = (selection as? Selection.Corner)?.corner == i
                    drawCircle(colors.surface, 9.dp.toPx(), at(point))
                    drawCircle(if (chosen) colors.tertiary else colors.primary, if (chosen) 8.dp.toPx() else 6.dp.toPx(), at(point))
                }
            }
        }

        Row(
            Modifier.fillMaxWidth().statusBarsPadding().padding(horizontal = Space.m, vertical = Space.s),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            LevelStepper(level, onChange = { nav.level = it; selection = null })
            Box(Modifier.weight(1f))
            RoundButton(Icons.Filled.ViewInAr, stringResource(R.string.nav_home_view_3d), { nav.open("home_view_3d") }, size = HANDLE)
            Box(Modifier.size(Space.s))
            RoundButton(Icons.Filled.ZoomOutMap, stringResource(R.string.home_fit), ::fit, size = HANDLE)
        }

        if (scale > 0f) {
            PlanNodes(shown.rooms.filter { it.level == level }, selection, selectedRoom, at = { Offset(offset.x + it.x * scale, offset.y + it.y * scale) }, scale, size) { selection = it }
        }

        if (roomsHere == 0) {
            Empty(
                Icons.Outlined.MeetingRoom,
                stringResource(R.string.home_no_rooms_title),
                stringResource(R.string.home_no_rooms),
                action = stringResource(R.string.home_add_room).takeIf { canEdit },
                onAction = { nav.adding = "room" },
                modifier = Modifier.align(Alignment.Center),
            )
        } else if (canEdit) {
            // What can be done with the chosen part, where the thumb is; the orb keeps its corner.
            Column(
                Modifier.align(Alignment.BottomStart).padding(start = Space.m, bottom = 18.dp, end = 84.dp),
                verticalArrangement = Arrangement.spacedBy(Space.s),
            ) {
                val chosen = selection
                val said = when (chosen) {
                    null -> stringResource(R.string.home_plan_hint)
                    is Selection.Whole -> selectedRoom?.name
                    is Selection.Thing -> selectedRoom?.furniture?.firstOrNull { it.id == chosen.id }
                        ?.let { it.name.ifEmpty { homeText(LocalContext.current, "shape", it.shape) } }
                    is Selection.Opening -> selectedRoom?.openings?.firstOrNull { it.id == chosen.id }?.let {
                        stringResource(if (it.kind == OpeningType.DOOR) R.string.home_door else R.string.home_window) + " · ${it.width} cm"
                    }
                    is Selection.Wall -> stringResource(R.string.home_wall)
                    is Selection.Corner -> stringResource(R.string.home_corner)
                }
                Column(
                    Modifier.clip(RoundedCornerShape(Radius.card)).background(colors.surfaceContainerLowest).padding(vertical = Space.m),
                    verticalArrangement = Arrangement.spacedBy(Space.s),
                ) {
                    if (said != null) {
                        Text(
                            said,
                            style = if (chosen == null) MaterialTheme.typography.bodyMedium else MaterialTheme.typography.titleMedium,
                            color = if (chosen == null) colors.onSurfaceVariant else colors.onSurface,
                            modifier = Modifier.padding(horizontal = Space.l),
                        )
                    }
                    if (chosen != null) {
                        // All of them in sight: a row that scrolls hides its last button without a hint.
                        FlowRow(
                            Modifier.padding(horizontal = Space.m),
                            horizontalArrangement = Arrangement.spacedBy(Space.s),
                            verticalArrangement = Arrangement.spacedBy(Space.s),
                        ) { Actions(chosen, selectedRoom, onProperties = { editing = true }, onFurniture = { picking = true }, change = ::change, select = { selection = it }, onContents = { nav.open("inventory_places", it) }) }
                    }
                }
            }
        }
    }

    if (editing) {
        val thing = selectedRoom?.furniture?.firstOrNull { it.id == (selection as? Selection.Thing)?.id }
        when {
            thing != null -> ThingSheet(thing, onDismiss = { editing = false }) { changed ->
                editing = false
                change { core, space -> core.setFurniture(space, changed) }
            }
            selectedRoom != null -> RoomSheet(scope, selectedRoom, onDismiss = { editing = false })
        }
    }
    if (picking) {
        selectedRoom?.let { room ->
            ShapeSheet(onDismiss = { picking = false }) { shape ->
                picking = false
                var made: String? = null
                change(onDone = { made?.let { selection = Selection.Thing(room.id, it) } }) { core, space ->
                    made = core.addFurniture(space, room.id, shape)
                }
            }
        }
    }
}

/**
 * Where a wall's length is written: on the wall from [a] to [b], as near to
 * its middle as nothing in [taken] is covered; else beside it. `null` when
 * there is no room, unless it [must] be there.
 */
internal fun lengthSpot(a: Offset, b: Offset, size: Size, wallWidth: Float, taken: List<Rect>, must: Boolean): Rect? {
    val length = (b - a).getDistance()
    if (length <= 0f) return null
    val along = (b - a) / length
    val across = Offset(-along.y, along.x)
    fun chip(share: Float, aside: Float) = (a + (b - a) * share + across * aside).let { Rect(it - Offset(size.width / 2, size.height / 2), size) }
    // How much of the wall the chip takes, which depends on the way the wall runs.
    val needs = abs(along.x) * size.width + abs(along.y) * size.height
    val beside = abs(across.x) * size.width / 2 + abs(across.y) * size.height / 2 + wallWidth
    if (length > needs * 1.2f) {
        for (aside in listOf(0f, beside, -beside)) for (step in listOf(0f, 0.1f, -0.1f, 0.2f, -0.2f, 0.3f, -0.3f, 0.4f, -0.4f)) {
            if ((0.5f - abs(step)) * length < needs / 2) continue
            chip(0.5f + step, aside).let { spot -> if (taken.none { it.overlaps(spot) }) return spot }
        }
    }
    return if (must) chip(0.5f, beside) else null
}

/**
 * The plan for whatever cannot see it, such as a screen reader, and for a
 * test that touches it from outside: a node over every room, and over each
 * part of the chosen room that a finger can take hold of, exactly where it
 * is drawn. The nodes draw nothing and take no touch of their own.
 */
@Composable
private fun PlanNodes(
    rooms: List<RoomInfo>,
    selection: Selection?,
    chosen: RoomInfo?,
    at: (PlanPoint) -> Offset,
    scale: Float,
    view: IntSize,
    select: (Selection) -> Unit,
) {
    val density = LocalDensity.current
    val context = LocalContext.current
    val (cornerWord, wallWord) = stringResource(R.string.home_corner) to stringResource(R.string.home_wall)
    val (doorWord, windowWord) = stringResource(R.string.home_door) to stringResource(R.string.home_window)
    val handle = with(density) { HANDLE.toPx() }

    @Composable
    fun Node(left: Float, top: Float, width: Float, height: Float, description: String, selected: Boolean, pick: () -> Unit) {
        // Only what is on the screen: a room larger than it would else lie beside it for a screen reader.
        val (x, y) = max(left, 0f) to max(top, 0f)
        val (wide, high) = min(left + width, view.width.toFloat()) - x to min(top + height, view.height.toFloat()) - y
        if (wide <= 0f || high <= 0f) return
        Box(
            Modifier
                .offset { IntOffset(x.roundToInt(), y.roundToInt()) }
                .size(with(density) { wide.roundToInt().toDp() }, with(density) { high.roundToInt().toDp() })
                .semantics {
                    contentDescription = description
                    this.selected = selected
                    role = Role.Button
                    onClick { pick(); true }
                },
        )
    }

    /** A node that is at least one handle wide and high, around a point. */
    @Composable
    fun Around(centre: Offset, description: String, selected: Boolean, wide: Float = handle, high: Float = handle, pick: () -> Unit) {
        val (w, h) = max(wide, handle) to max(high, handle)
        Node(centre.x - w / 2, centre.y - h / 2, w, h, description, selected, pick)
    }

    for (room in rooms) {
        val (from, to) = at(PlanPoint(room.outline.minOf { it.x }, room.outline.minOf { it.y })) to
            at(PlanPoint(room.outline.maxOf { it.x }, room.outline.maxOf { it.y }))
        Node(from.x, from.y, to.x - from.x, to.y - from.y, room.name + ", " + number(room.area) + " m²", chosen?.id == room.id) { select(Selection.Whole(room.id)) }
    }
    if (chosen == null) return
    val n = chosen.outline.size
    for (i in 0 until n) {
        val (a, b) = at(chosen.outline[i]) to at(chosen.outline[(i + 1) % n])
        val here = (selection as? Selection.Wall)?.takeIf { it.wall == i }
        Around((a + b) / 2f, "$wallWord ${i + 1}", here != null) {
            val (p, q) = chosen.outline[i] to chosen.outline[(i + 1) % n]
            select(Selection.Wall(chosen.id, i, (hypot((q.x - p.x).toDouble(), (q.y - p.y).toDouble()) / 2).roundToInt()))
        }
    }
    chosen.outline.forEachIndexed { i, point ->
        Around(at(point), "$cornerWord ${i + 1}", (selection as? Selection.Corner)?.corner == i) { select(Selection.Corner(chosen.id, i)) }
    }
    for (opening in chosen.openings) {
        val wall = opening.wall.toInt()
        if (wall >= n) continue
        val (a, b) = at(chosen.outline[wall]) to at(chosen.outline[(wall + 1) % n])
        val length = (b - a).getDistance()
        if (length <= 0f) continue
        val centre = a + (b - a) / length * (opening.at * scale)
        val word = if (opening.kind == OpeningType.DOOR) doorWord else windowWord
        Around(centre, "$word · ${opening.width} cm", (selection as? Selection.Opening)?.id == opening.id) { select(Selection.Opening(chosen.id, opening.id)) }
    }
    for (thing in chosen.furniture) {
        val name = thing.name.ifEmpty { homeText(context, "shape", thing.shape) }
        val reach = max(thing.width, thing.depth) * scale
        Around(at(PlanPoint(thing.x, thing.y)), name, (selection as? Selection.Thing)?.id == thing.id, wide = reach, high = reach) {
            select(Selection.Thing(chosen.id, thing.id))
        }
    }
}

/** The buttons for what is chosen on the plan. */
@Composable
private fun Actions(
    chosen: Selection,
    room: RoomInfo?,
    onProperties: () -> Unit,
    onFurniture: () -> Unit,
    change: (String?, () -> Unit, suspend (io.generalpawz.lafamilia.core.Core, String) -> Unit) -> Unit,
    select: (Selection) -> Unit,
    onContents: (String) -> Unit,
) {
    fun delete(message: String, id: String) =
        change(message, { select(Selection.Whole(chosen.room)) }) { core, space -> core.deleteRecord(space, id) }
    when (chosen) {
        is Selection.Whole -> {
            Action(Icons.Filled.Chair, stringResource(R.string.home_furniture), onClick = onFurniture)
            Action(Icons.Filled.Tune, stringResource(R.string.home_properties), onClick = onProperties)
            Action(Icons.Filled.Inventory2, stringResource(R.string.stock_contents)) { onContents(chosen.room) }
        }
        is Selection.Wall -> {
            fun open(kind: OpeningType) {
                var made: String? = null
                change(null, { made?.let { select(Selection.Opening(chosen.room, it)) } }) { core, space ->
                    made = core.addOpening(space, chosen.room, chosen.wall.toUInt(), chosen.at, kind)
                }
            }
            Action(Icons.Filled.DoorFront, stringResource(R.string.home_door)) { open(OpeningType.DOOR) }
            Action(Icons.Filled.Window, stringResource(R.string.home_window)) { open(OpeningType.WINDOW) }
            Action(Icons.Filled.ControlPoint, stringResource(R.string.home_corner)) {
                change(null, { select(Selection.Corner(chosen.room, chosen.wall + 1)) }) { core, space ->
                    core.addCorner(space, chosen.room, chosen.wall.toUInt(), chosen.at)
                }
            }
        }
        is Selection.Corner -> {
            val removed = stringResource(R.string.home_corner_removed)
            Action(Icons.Filled.DeleteOutline, stringResource(R.string.home_remove_corner)) {
                change(removed, { select(Selection.Whole(chosen.room)) }) { core, space ->
                    core.removeCorner(space, chosen.room, chosen.corner.toUInt())
                }
            }
        }
        is Selection.Opening -> {
            val opening = room?.openings?.firstOrNull { it.id == chosen.id }
            fun widen(by: Int) {
                opening?.let { change(null, {}) { core, space -> core.setOpening(space, it.id, it.wall, it.at, it.width + by) } }
            }
            val name = stringResource(if (opening?.kind == OpeningType.WINDOW) R.string.home_window else R.string.home_door)
            val deleted = stringResource(R.string.shell_deleted, name)
            Action(Icons.Filled.Remove, stringResource(R.string.home_narrower)) { widen(-10) }
            Action(Icons.Filled.Add, stringResource(R.string.home_wider)) { widen(10) }
            Action(Icons.Filled.DeleteOutline, stringResource(R.string.shell_delete)) { delete(deleted, chosen.id) }
        }
        is Selection.Thing -> {
            val thing = room?.furniture?.firstOrNull { it.id == chosen.id }
            val name = thing?.let { it.name.ifEmpty { homeText(LocalContext.current, "shape", it.shape) } }.orEmpty()
            val deleted = stringResource(R.string.shell_deleted, name)
            Action(Icons.Filled.Inventory2, stringResource(R.string.stock_contents)) { onContents(chosen.id) }
            Action(Icons.AutoMirrored.Filled.RotateRight, stringResource(R.string.home_turn)) {
                thing?.let { change(null, {}) { core, space -> core.setFurniture(space, it.copy(turn = it.turn + 45)) } }
            }
            Action(Icons.Filled.Tune, stringResource(R.string.home_properties), onClick = onProperties)
            Action(Icons.Filled.DeleteOutline, stringResource(R.string.shell_delete)) { delete(deleted, chosen.id) }
        }
    }
}

/** What a drag that starts on [hit] moves: only what is selected already. */
private fun dragFor(hit: PlanHit, selection: Selection?, plan: HomePlan): Drag? = when (hit) {
    is PlanHit.Corner -> Drag.Corner(hit.room, hit.corner.toInt()).takeIf { selection?.room == hit.room }
    is PlanHit.Wall -> Drag.Wall(hit.room, hit.wall.toInt()).takeIf { selection?.room == hit.room }
    is PlanHit.Room -> Drag.Whole(hit.room).takeIf { selection?.room == hit.room }
    is PlanHit.Opening -> plan.room(hit.room)?.openings?.firstOrNull { it.id == hit.id }
        ?.takeIf { (selection as? Selection.Opening)?.id == hit.id }
        ?.let { Drag.Opening(hit.room, it) }
    is PlanHit.Furniture -> plan.room(hit.room)?.furniture?.firstOrNull { it.id == hit.id }
        ?.takeIf { (selection as? Selection.Thing)?.id == hit.id }
        ?.let { Drag.Thing(it) }
    PlanHit.Nothing -> null
}

private fun selectionFor(hit: PlanHit): Selection? = when (hit) {
    is PlanHit.Corner -> Selection.Corner(hit.room, hit.corner.toInt())
    is PlanHit.Wall -> Selection.Wall(hit.room, hit.wall.toInt(), hit.at)
    is PlanHit.Room -> Selection.Whole(hit.room)
    is PlanHit.Opening -> Selection.Opening(hit.room, hit.id)
    is PlanHit.Furniture -> Selection.Thing(hit.room, hit.id)
    PlanHit.Nothing -> null
}

@Composable
private fun Action(icon: ImageVector, text: String, onClick: () -> Unit) = SideButton(text, onClick, icon = icon, compact = true)

/** The furniture there is to choose from, as tiles. */
@Composable
private fun ShapeSheet(onDismiss: () -> Unit, onPick: (String) -> Unit) {
    val context = LocalContext.current
    val shapes = remember { furnitureShapes() }
    val tones = Look.tones
    Sheet(stringResource(R.string.home_furniture), onDismiss) {
        for (row in shapes.chunked(3)) {
            Row(horizontalArrangement = Arrangement.spacedBy(Space.s)) {
                for (shape in row) {
                    Column(
                        Modifier
                            .weight(1f)
                            .clip(RoundedCornerShape(Radius.field))
                            .background(tones.raised)
                            .clickable(role = Role.Button) { onPick(shape.id) }
                            .padding(vertical = Space.m, horizontal = Space.xs),
                        horizontalAlignment = Alignment.CenterHorizontally,
                        verticalArrangement = Arrangement.spacedBy(Space.xs),
                    ) {
                        Icon(shapeIcon(shape.id), contentDescription = null, tint = tones.accent, modifier = Modifier.size(28.dp))
                        Text(homeText(context, "shape", shape.id), style = MaterialTheme.typography.labelMedium, textAlign = TextAlign.Center, maxLines = 1, overflow = TextOverflow.Ellipsis)
                        Text("${shape.width} × ${shape.depth}", style = MaterialTheme.typography.labelSmall, color = tones.inkSoft)
                    }
                }
                repeat(3 - row.size) { Box(Modifier.weight(1f)) }
            }
        }
    }
}

@Composable
private fun ThingSheet(thing: FurnitureInfo, onDismiss: () -> Unit, onSave: (FurnitureInfo) -> Unit) {
    val shape = homeText(LocalContext.current, "shape", thing.shape)
    var name by rememberSaveable { mutableStateOf(thing.name) }
    var width by rememberSaveable { mutableStateOf(thing.width.toString()) }
    var depth by rememberSaveable { mutableStateOf(thing.depth.toString()) }
    var height by rememberSaveable { mutableStateOf(thing.height.toString()) }
    Sheet(
        thing.name.ifBlank { shape },
        onDismiss,
        save = stringResource(R.string.shell_save),
        onSave = {
            onSave(
                thing.copy(
                    name = name,
                    width = width.toIntOrNull() ?: thing.width,
                    depth = depth.toIntOrNull() ?: thing.depth,
                    height = height.toIntOrNull() ?: thing.height,
                ),
            )
        },
    ) {
        Field(name, { name = it.take(80) }, stringResource(R.string.home_thing_name))
        Row(horizontalArrangement = Arrangement.spacedBy(Space.s)) {
            Whole(width, { width = it }, stringResource(R.string.home_width), Modifier.weight(1f))
            Whole(depth, { depth = it }, stringResource(R.string.home_depth), Modifier.weight(1f))
            Whole(height, { height = it }, stringResource(R.string.home_thing_height), Modifier.weight(1f))
        }
    }
}
