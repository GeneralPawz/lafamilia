package io.generalpawz.lafamilia.ui.home

import androidx.compose.foundation.Canvas
import androidx.compose.foundation.clickable
import androidx.compose.foundation.gestures.awaitEachGesture
import androidx.compose.foundation.gestures.awaitFirstDown
import androidx.compose.foundation.gestures.calculateCentroid
import androidx.compose.foundation.gestures.calculatePan
import androidx.compose.foundation.gestures.calculateZoom
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.Add
import androidx.compose.material.icons.filled.Chair
import androidx.compose.material.icons.filled.ControlPoint
import androidx.compose.material.icons.filled.Delete
import androidx.compose.material.icons.filled.Inventory2
import androidx.compose.material.icons.filled.DoorFront
import androidx.compose.material.icons.filled.Remove
import androidx.compose.material.icons.filled.RotateRight
import androidx.compose.material.icons.filled.Tune
import androidx.compose.material.icons.filled.Window
import androidx.compose.material.icons.filled.ZoomOutMap
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.AssistChip
import androidx.compose.material3.ExtendedFloatingActionButton
import androidx.compose.material3.FilterChip
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.ListItem
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableFloatStateOf
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.geometry.CornerRadius
import androidx.compose.ui.geometry.Offset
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
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.drawText
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.text.rememberTextMeasurer
import androidx.compose.ui.unit.IntSize
import androidx.compose.ui.unit.dp
import io.generalpawz.lafamilia.AppModel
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
import io.generalpawz.lafamilia.core.roomPresets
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
@Composable
fun PlanEditor(
    model: AppModel,
    plan: HomePlan,
    canEdit: Boolean,
    onContents: (String) -> Unit,
    modifier: Modifier = Modifier,
) {
    var level by rememberSaveable { mutableIntStateOf(0) }
    var selection by remember { mutableStateOf<Selection?>(null) }
    // The plan as a drag in progress would leave it, and whether it may stay so.
    var draft by remember { mutableStateOf<HomePlan?>(null) }
    var draftValid by remember { mutableStateOf(true) }
    // Pixels per centimetre, and where the plan's zero is on the screen.
    var scale by remember { mutableFloatStateOf(0f) }
    var offset by remember { mutableStateOf(Offset.Zero) }
    var size by remember { mutableStateOf(IntSize.Zero) }
    var adding by remember { mutableStateOf(false) }
    var picking by remember { mutableStateOf(false) }
    var editingRoom by remember { mutableStateOf(false) }
    var editingThing by remember { mutableStateOf(false) }

    val current by rememberUpdatedState(plan)
    val shown = draft ?: plan
    val selectedRoom = shown.room(selection?.room)?.takeIf { it.level == level }
    if (selection != null && selectedRoom == null && draft == null) selection = null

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
        // Room above for the controls, and below for the menu's orb.
        val usable = Size(size.width * 0.86f, size.height * 0.62f)
        scale = min(usable.width / max(right - left, 100), usable.height / max(bottom - top, 100))
        offset = Offset(
            size.width / 2f - (left + right) / 2f * scale,
            size.height * 0.52f - (top + bottom) / 2f * scale,
        )
    }
    val roomsHere = plan.rooms.count { it.level == level }
    LaunchedEffect(level, size, roomsHere) { fit() }

    fun change(onDone: () -> Unit = {}, block: (io.generalpawz.lafamilia.core.Core, String) -> Unit) =
        model.home(onDone = { draft = null; onDone() }, block = block)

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
                        val reach = (22.dp.toPx() / scale).roundToInt().coerceAtLeast(4)
                        val snap = (10.dp.toPx() / scale).roundToInt().coerceIn(3, 40)
                        val hit = planHit(base, level, onPlan(start), reach, selection?.room)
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
                        from, to, wallWidth * if (selected) 1.1f else 0.5f, StrokeCap.Round,
                    )
                    if (selected) drawLine(colors.primary, from, to, wallWidth * 0.3f, StrokeCap.Round)
                }
            }
            for (room in rooms) {
                for (thing in room.furniture) {
                    val selected = (selection as? Selection.Thing)?.id == thing.id
                    val centre = at(PlanPoint(thing.x, thing.y))
                    val box = Size(thing.width * scale, thing.depth * scale)
                    rotate(thing.turn.toFloat(), centre) {
                        val corner = centre - Offset(box.width / 2, box.height / 2)
                        drawRoundRect(colors.secondaryContainer, corner, box, CornerRadius(2.dp.toPx()))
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
                    drawText(name, topLeft = middle - Offset(name.size.width / 2f, name.size.height.toFloat()))
                    drawText(area, topLeft = middle - Offset(area.size.width / 2f, 0f))
                }
            }
            // The selected room shows how long its walls are and where to take hold of it.
            selectedRoom?.let { room ->
                val n = room.outline.size
                for (i in 0 until n) {
                    val (p, q) = room.outline[i] to room.outline[(i + 1) % n]
                    val (a, b) = at(p) to at(q)
                    val metres = hypot((q.x - p.x).toDouble(), (q.y - p.y).toDouble()) / 100
                    val text = measurer.measure(number(metres) + " m", smallStyle.copy(color = colors.onPrimary))
                    if ((b - a).getDistance() > text.size.width * 1.4f) {
                        val middle = (a + b) / 2f
                        val pad = Offset(4.dp.toPx(), 1.dp.toPx())
                        val corner = middle - Offset(text.size.width / 2f, text.size.height / 2f)
                        drawRoundRect(
                            colors.primary, corner - pad,
                            Size(text.size.width + 2 * pad.x, text.size.height + 2 * pad.y), CornerRadius(6.dp.toPx()),
                        )
                        drawText(text, topLeft = corner)
                    }
                    (selection as? Selection.Wall)?.takeIf { it.wall == i }?.let {
                        drawLine(colors.tertiary, a, b, wallWidth * 1.4f, StrokeCap.Round)
                    }
                }
                room.outline.forEachIndexed { i, point ->
                    val chosen = (selection as? Selection.Corner)?.corner == i
                    drawCircle(colors.surface, 9.dp.toPx(), at(point))
                    drawCircle(if (chosen) colors.tertiary else colors.primary, if (chosen) 8.dp.toPx() else 6.dp.toPx(), at(point))
                }
            }
        }

        Column(Modifier.fillMaxWidth().padding(top = 8.dp)) {
            Row(Modifier.fillMaxWidth().padding(horizontal = 8.dp), verticalAlignment = Alignment.CenterVertically) {
                LevelStepper(level, onChange = { level = it; selection = null })
                Box(Modifier.weight(1f))
                IconButton(onClick = ::fit) {
                    Icon(Icons.Filled.ZoomOutMap, contentDescription = stringResource(R.string.home_fit))
                }
            }
            if (canEdit) {
                Row(
                    Modifier.fillMaxWidth().horizontalScroll(rememberScrollState()).padding(horizontal = 12.dp),
                    horizontalArrangement = Arrangement.spacedBy(8.dp),
                ) {
                    when (val chosen = selection) {
                        null -> Unit
                        is Selection.Whole -> {
                            Action(Icons.Filled.Tune, stringResource(R.string.home_properties)) { editingRoom = true }
                            Action(Icons.Filled.Chair, stringResource(R.string.home_furniture)) { picking = true }
                        }
                        is Selection.Wall -> {
                            fun open(kind: OpeningType) {
                                var made: String? = null
                                change(onDone = { made?.let { selection = Selection.Opening(chosen.room, it) } }) { core, space ->
                                    made = core.addOpening(space, chosen.room, chosen.wall.toUInt(), chosen.at, kind)
                                }
                            }
                            Action(Icons.Filled.DoorFront, stringResource(R.string.home_door)) { open(OpeningType.DOOR) }
                            Action(Icons.Filled.Window, stringResource(R.string.home_window)) { open(OpeningType.WINDOW) }
                            Action(Icons.Filled.ControlPoint, stringResource(R.string.home_corner)) {
                                change(onDone = { selection = Selection.Corner(chosen.room, chosen.wall + 1) }) { core, space ->
                                    core.addCorner(space, chosen.room, chosen.wall.toUInt(), chosen.at)
                                }
                            }
                        }
                        is Selection.Corner -> Action(Icons.Filled.Delete, stringResource(R.string.home_remove_corner)) {
                            change(onDone = { selection = Selection.Whole(chosen.room) }) { core, space ->
                                core.removeCorner(space, chosen.room, chosen.corner.toUInt())
                            }
                        }
                        is Selection.Opening -> {
                            val opening = selectedRoom?.openings?.firstOrNull { it.id == chosen.id }
                            fun widen(by: Int) = opening?.let {
                                change { core, space -> core.setOpening(space, it.id, it.wall, it.at, it.width + by) }
                            }
                            Action(Icons.Filled.Remove, stringResource(R.string.home_narrower)) { widen(-10) }
                            Action(Icons.Filled.Add, stringResource(R.string.home_wider)) { widen(10) }
                            Action(Icons.Filled.Delete, stringResource(R.string.shell_delete)) {
                                change(onDone = { selection = Selection.Whole(chosen.room) }) { core, space ->
                                    core.deleteRecord(space, chosen.id)
                                }
                            }
                        }
                        is Selection.Thing -> {
                            val thing = selectedRoom?.furniture?.firstOrNull { it.id == chosen.id }
                            Action(Icons.Filled.RotateRight, stringResource(R.string.home_turn)) {
                                thing?.let { change { core, space -> core.setFurniture(space, it.copy(turn = it.turn + 45)) } }
                            }
                            Action(Icons.Filled.Tune, stringResource(R.string.home_properties)) { editingThing = true }
                            Action(Icons.Filled.Inventory2, stringResource(R.string.stock_contents)) { onContents(chosen.id) }
                            Action(Icons.Filled.Delete, stringResource(R.string.shell_delete)) {
                                change(onDone = { selection = Selection.Whole(chosen.room) }) { core, space ->
                                    core.deleteRecord(space, chosen.id)
                                }
                            }
                        }
                    }
                }
            }
            if (roomsHere == 0 || selection == null) {
                Surface(
                    color = colors.surface.copy(alpha = 0.85f),
                    shape = MaterialTheme.shapes.medium,
                    modifier = Modifier.padding(horizontal = 16.dp, vertical = 4.dp),
                ) {
                    Text(
                        stringResource(if (roomsHere == 0) R.string.home_no_rooms else R.string.home_plan_hint),
                        style = MaterialTheme.typography.bodySmall,
                        color = colors.onSurfaceVariant,
                        modifier = Modifier.padding(8.dp),
                    )
                }
            }
        }

        if (canEdit) {
            ExtendedFloatingActionButton(
                onClick = { adding = true },
                icon = { Icon(Icons.Filled.Add, contentDescription = null) },
                text = { Text(stringResource(R.string.home_room)) },
                modifier = Modifier.align(Alignment.BottomStart).padding(16.dp),
            )
        }
    }

    if (adding) {
        AddRoomDialog(
            onDismiss = { adding = false },
            onAdd = { name, preset ->
                adding = false
                var made: String? = null
                change(onDone = { made?.let { selection = Selection.Whole(it) } }) { core, space ->
                    made = core.addRoom(space, name, level, preset)
                }
            },
        )
    }
    if (editingRoom) {
        selectedRoom?.let { room ->
            RoomDialog(
                room,
                onDismiss = { editingRoom = false },
                onSave = { name, height ->
                    editingRoom = false
                    change { core, space ->
                        if (name != room.name) core.renameRoom(space, room.id, name)
                        if (height != room.height) core.setRoomHeight(space, room.id, height)
                    }
                },
                onDelete = {
                    editingRoom = false
                    selection = null
                    change { core, space -> core.deleteRoom(space, room.id) }
                },
            )
        }
    }
    if (picking) {
        selectedRoom?.let { room ->
            ShapePicker(
                onDismiss = { picking = false },
                onPick = { shape ->
                    picking = false
                    var made: String? = null
                    change(onDone = { made?.let { selection = Selection.Thing(room.id, it) } }) { core, space ->
                        made = core.addFurniture(space, room.id, shape)
                    }
                },
            )
        }
    }
    if (editingThing) {
        selectedRoom?.furniture?.firstOrNull { it.id == (selection as? Selection.Thing)?.id }?.let { thing ->
            ThingDialog(
                thing,
                onDismiss = { editingThing = false },
                onSave = { changed ->
                    editingThing = false
                    change { core, space -> core.setFurniture(space, changed) }
                },
            )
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
private fun Action(icon: ImageVector, text: String, onClick: () -> Unit) {
    AssistChip(
        onClick = onClick,
        label = { Text(text) },
        leadingIcon = { Icon(icon, contentDescription = null) },
        colors = androidx.compose.material3.AssistChipDefaults.assistChipColors(containerColor = MaterialTheme.colorScheme.surface),
    )
}

@Composable
internal fun AddRoomDialog(onDismiss: () -> Unit, onAdd: (String, String) -> Unit) {
    val context = LocalContext.current
    val presets = remember { roomPresets() }
    var name by rememberSaveable { mutableStateOf("") }
    var preset by rememberSaveable { mutableStateOf("medium") }
    AlertDialog(
        onDismissRequest = onDismiss,
        title = { Text(stringResource(R.string.home_add_room)) },
        text = {
            Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
                OutlinedTextField(name, { name = it }, label = { Text(stringResource(R.string.home_room_name)) }, singleLine = true)
                Text(stringResource(R.string.home_room_shape), style = MaterialTheme.typography.labelLarge)
                for (option in presets) {
                    FilterChip(
                        selected = preset == option.id,
                        onClick = { preset = option.id },
                        label = {
                            Text(
                                homeText(context, "preset", option.id) + " · " +
                                    number(option.width / 100.0) + " × " + number(option.depth / 100.0) + " m",
                            )
                        },
                    )
                }
            }
        },
        confirmButton = {
            TextButton(onClick = { onAdd(name, preset) }, enabled = name.isNotBlank()) { Text(stringResource(R.string.home_add_room)) }
        },
        dismissButton = { TextButton(onClick = onDismiss) { Text(stringResource(R.string.shell_cancel)) } },
    )
}

@Composable
internal fun RoomDialog(room: RoomInfo, onDismiss: () -> Unit, onSave: (String, Int) -> Unit, onDelete: () -> Unit) {
    var name by rememberSaveable { mutableStateOf(room.name) }
    var height by rememberSaveable { mutableStateOf(room.height.toString()) }
    var deleting by rememberSaveable { mutableStateOf(false) }
    if (deleting) {
        AlertDialog(
            onDismissRequest = { deleting = false },
            title = { Text(stringResource(R.string.home_delete_room_title)) },
            text = { Text(stringResource(R.string.home_delete_room_text)) },
            confirmButton = { TextButton(onClick = onDelete) { Text(stringResource(R.string.shell_delete)) } },
            dismissButton = { TextButton(onClick = { deleting = false }) { Text(stringResource(R.string.shell_cancel)) } },
        )
        return
    }
    AlertDialog(
        onDismissRequest = onDismiss,
        title = { Text(room.name) },
        text = {
            Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
                OutlinedTextField(name, { name = it }, label = { Text(stringResource(R.string.home_room_name)) }, singleLine = true)
                Whole(height, { height = it }, stringResource(R.string.home_height))
                TextButton(onClick = { deleting = true }) {
                    Text(stringResource(R.string.shell_delete), color = MaterialTheme.colorScheme.error)
                }
            }
        },
        confirmButton = {
            TextButton(
                onClick = { onSave(name, height.toIntOrNull() ?: room.height) },
                enabled = name.isNotBlank(),
            ) { Text(stringResource(R.string.shell_save)) }
        },
        dismissButton = { TextButton(onClick = onDismiss) { Text(stringResource(R.string.shell_cancel)) } },
    )
}

/** A field for a whole number. */
@Composable
internal fun Whole(value: String, onChange: (String) -> Unit, label: String, modifier: Modifier = Modifier) {
    OutlinedTextField(
        value = value,
        onValueChange = { text -> onChange(text.filter(Char::isDigit).take(4)) },
        label = { Text(label) },
        singleLine = true,
        keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Number),
        modifier = modifier,
    )
}

@Composable
private fun ShapePicker(onDismiss: () -> Unit, onPick: (String) -> Unit) {
    val context = LocalContext.current
    val shapes = remember { furnitureShapes() }
    AlertDialog(
        onDismissRequest = onDismiss,
        title = { Text(stringResource(R.string.home_furniture)) },
        text = {
            LazyColumn(Modifier.heightIn(max = 420.dp)) {
                items(shapes, key = { it.id }) { shape ->
                    ListItem(
                        headlineContent = { Text(homeText(context, "shape", shape.id)) },
                        supportingContent = { Text("${shape.width} × ${shape.depth} × ${shape.height} cm") },
                        modifier = Modifier.clickable { onPick(shape.id) },
                    )
                }
            }
        },
        confirmButton = { TextButton(onClick = onDismiss) { Text(stringResource(R.string.shell_cancel)) } },
    )
}

@Composable
private fun ThingDialog(thing: FurnitureInfo, onDismiss: () -> Unit, onSave: (FurnitureInfo) -> Unit) {
    val context = LocalContext.current
    var name by rememberSaveable { mutableStateOf(thing.name) }
    var width by rememberSaveable { mutableStateOf(thing.width.toString()) }
    var depth by rememberSaveable { mutableStateOf(thing.depth.toString()) }
    var height by rememberSaveable { mutableStateOf(thing.height.toString()) }
    AlertDialog(
        onDismissRequest = onDismiss,
        title = { Text(thing.name.ifBlank { homeText(context, "shape", thing.shape) }) },
        text = {
            Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
                OutlinedTextField(name, { name = it.take(80) }, label = { Text(stringResource(R.string.home_thing_name)) }, singleLine = true)
                Whole(width, { width = it }, stringResource(R.string.home_width))
                Whole(depth, { depth = it }, stringResource(R.string.home_depth))
                Whole(height, { height = it }, stringResource(R.string.home_thing_height))
            }
        },
        confirmButton = {
            TextButton(onClick = {
                onSave(
                    thing.copy(
                        name = name,
                        width = width.toIntOrNull() ?: thing.width,
                        depth = depth.toIntOrNull() ?: thing.depth,
                        height = height.toIntOrNull() ?: thing.height,
                    ),
                )
            }) { Text(stringResource(R.string.shell_save)) }
        },
        dismissButton = { TextButton(onClick = onDismiss) { Text(stringResource(R.string.shell_cancel)) } },
    )
}
