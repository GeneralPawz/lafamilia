package io.generalpawz.lafamilia.ui.home

import androidx.compose.foundation.Canvas
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.outlined.MeetingRoom
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.Path
import androidx.compose.ui.graphics.StrokeJoin
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.pluralStringResource
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import io.generalpawz.lafamilia.R
import io.generalpawz.lafamilia.core.HomePlan
import io.generalpawz.lafamilia.core.OpeningType
import io.generalpawz.lafamilia.core.RoomInfo
import io.generalpawz.lafamilia.core.SizePreset
import io.generalpawz.lafamilia.core.roomPresets
import io.generalpawz.lafamilia.ui.Scope
import io.generalpawz.lafamilia.ui.kit.Choice
import io.generalpawz.lafamilia.ui.kit.Choices
import io.generalpawz.lafamilia.ui.kit.Empty
import io.generalpawz.lafamilia.ui.kit.Field
import io.generalpawz.lafamilia.ui.kit.ListRow
import io.generalpawz.lafamilia.ui.kit.Look
import io.generalpawz.lafamilia.ui.kit.Page
import io.generalpawz.lafamilia.ui.kit.Radius
import io.generalpawz.lafamilia.ui.kit.Sheet
import io.generalpawz.lafamilia.ui.kit.Space
import io.generalpawz.lafamilia.ui.kit.group
import io.generalpawz.lafamilia.ui.kit.section
import kotlin.math.max

/** The home's rooms by storey, each with its shape. */
@Composable
fun Rooms(scope: Scope, plan: HomePlan) {
    var editing by rememberSaveable { mutableStateOf<String?>(null) }
    val storeys = plan.rooms.groupBy { it.level }.toSortedMap(reverseOrder())
    val names = storeys.keys.associateWith { levelName(it) }
    Page(
        stringResource(R.string.nav_home_rooms),
        subtitle = if (plan.rooms.isEmpty()) null else pluralStringResource(
            R.plurals.home_rooms_summary, plan.rooms.size, plan.rooms.size.toString(), number(plan.rooms.sumOf { it.area }, 1),
        ),
    ) {
        if (plan.rooms.isEmpty()) {
            item {
                Empty(
                    Icons.Outlined.MeetingRoom,
                    stringResource(R.string.home_no_rooms_title),
                    stringResource(R.string.home_no_rooms),
                    action = stringResource(R.string.home_add_room).takeIf { scope.canEdit },
                    onAction = { scope.nav.adding = "room" },
                )
            }
        }
        for ((level, rooms) in storeys) {
            if (storeys.size > 1) section(names.getValue(level), key = "level$level")
            group(rooms, key = { it.id }) { room, shape ->
                ListRow(
                    room.name,
                    supporting = roomContents(room),
                    shape = shape,
                    leading = { RoomShape(room) },
                    trailing = { Text(stringResource(R.string.home_area, number(room.area, 1)), style = MaterialTheme.typography.labelLarge, color = Look.tones.inkSoft, modifier = Modifier.padding(end = Space.s)) },
                    onClick = { editing = room.id }.takeIf { scope.canEdit },
                )
            }
        }
    }
    plan.rooms.firstOrNull { it.id == editing }?.let { room -> RoomSheet(scope, room, onDismiss = { editing = null }) }
}

@Composable
private fun roomContents(room: RoomInfo): String {
    val doors = room.openings.count { it.kind == OpeningType.DOOR }
    val windows = room.openings.count { it.kind == OpeningType.WINDOW }
    return listOfNotNull(
        pluralStringResource(R.plurals.home_doors, doors, doors.toString()).takeIf { doors > 0 },
        pluralStringResource(R.plurals.home_windows, windows, windows.toString()).takeIf { windows > 0 },
        pluralStringResource(R.plurals.home_things, room.furniture.size, room.furniture.size.toString()).takeIf { room.furniture.isNotEmpty() },
    ).joinToString(" · ")
}

/** A room's outline, small. */
@Composable
fun RoomShape(room: RoomInfo, modifier: Modifier = Modifier, size: Dp = 46.dp) {
    val tones = Look.tones
    Box(modifier.size(size).clip(RoundedCornerShape(Radius.badge)).background(tones.soft), contentAlignment = Alignment.Center) {
        Canvas(Modifier.size(size * 0.62f)) {
            val left = room.outline.minOf { it.x }
            val top = room.outline.minOf { it.y }
            val wide = room.outline.maxOf { it.x } - left
            val deep = room.outline.maxOf { it.y } - top
            val scale = this.size.width / max(max(wide, deep), 1)
            val shift = Offset((this.size.width - wide * scale) / 2, (this.size.height - deep * scale) / 2)
            val path = Path().apply {
                room.outline.forEachIndexed { i, p ->
                    val at = Offset((p.x - left) * scale, (p.y - top) * scale) + shift
                    if (i == 0) moveTo(at.x, at.y) else lineTo(at.x, at.y)
                }
                close()
            }
            drawPath(path, tones.surface)
            drawPath(path, tones.onSoft, style = Stroke(2.dp.toPx(), join = StrokeJoin.Round))
        }
    }
}

/** The outline a new room starts with, drawn small. */
@Composable
private fun PresetTile(preset: SizePreset, chosen: Boolean, onClick: () -> Unit) {
    val tones = Look.tones
    val ink = if (chosen) tones.onAccent else tones.ink
    Column(
        Modifier
            .width(104.dp)
            .clip(RoundedCornerShape(Radius.field))
            .background(if (chosen) tones.accent else tones.raised)
            .clickable(role = Role.RadioButton, onClick = onClick)
            .padding(Space.m),
        horizontalAlignment = Alignment.CenterHorizontally,
        verticalArrangement = Arrangement.spacedBy(Space.s),
    ) {
        Canvas(Modifier.size(52.dp)) {
            val scale = this.size.width / 580f
            val (w, d) = preset.width * scale to preset.depth * scale
            val from = Offset((this.size.width - w) / 2, (this.size.height - d) / 2)
            val path = Path().apply {
                moveTo(from.x, from.y)
                if (preset.id == "l_shape") {
                    lineTo(from.x + w / 2, from.y)
                    lineTo(from.x + w / 2, from.y + d / 2)
                    lineTo(from.x + w, from.y + d / 2)
                } else {
                    lineTo(from.x + w, from.y)
                }
                lineTo(from.x + w, from.y + d)
                lineTo(from.x, from.y + d)
                close()
            }
            drawPath(path, ink, style = Stroke(2.5.dp.toPx(), join = StrokeJoin.Round))
        }
        Text(homeText(LocalContext.current, "preset", preset.id), style = MaterialTheme.typography.labelMedium, color = ink, maxLines = 1)
        Text("${number(preset.width / 100.0)} × ${number(preset.depth / 100.0)} m", style = MaterialTheme.typography.labelSmall, color = ink, maxLines = 1)
    }
}

@Composable
fun AddRoomSheet(scope: Scope, above: @Composable () -> Unit, onDismiss: () -> Unit) {
    val nav = scope.nav
    val presets = remember { roomPresets() }
    var name by rememberSaveable { mutableStateOf("") }
    var preset by rememberSaveable { mutableStateOf("medium") }
    var level by rememberSaveable { mutableStateOf(nav.level) }
    Sheet(
        stringResource(R.string.home_add_room),
        onDismiss,
        save = stringResource(R.string.home_add_room),
        canSave = name.isNotBlank(),
        onSave = {
            onDismiss()
            var made: String? = null
            scope.model.change(onDone = {
                nav.level = level
                nav.made = made
                // The room is there to be pulled into shape, which is what the plan is for.
                if (nav.section != "home_plan") nav.open("home_plan")
            }) { core, space -> made = core.addRoom(space, name, level, preset) }
        },
        above = above,
    ) {
        Field(name, { name = it }, stringResource(R.string.home_room_name), first = true)
        Choices(stringResource(R.string.home_room_shape), line = true) {
            for (each in presets) PresetTile(each, chosen = preset == each.id) { preset = each.id }
        }
        Choices(stringResource(R.string.home_storey), line = true) {
            val levels = scope.state.plan?.levels.orEmpty().toSet() + setOf(-1, 0, 1, nav.level)
            for (each in levels.sortedDescending()) Choice(levelName(each), level == each, { level = each })
        }
    }
}

@Composable
fun RoomSheet(scope: Scope, room: RoomInfo, onDismiss: () -> Unit) {
    var name by rememberSaveable { mutableStateOf(room.name) }
    var height by rememberSaveable { mutableStateOf(room.height.toString()) }
    val deleted = stringResource(R.string.shell_deleted, room.name)
    Sheet(
        room.name,
        onDismiss,
        save = stringResource(R.string.shell_save),
        canSave = name.isNotBlank() && height.toIntOrNull() != null,
        onSave = {
            onDismiss()
            scope.model.change { core, space ->
                if (name != room.name) core.renameRoom(space, room.id, name)
                height.toIntOrNull()?.takeIf { it != room.height }?.let { core.setRoomHeight(space, room.id, it) }
            }
        },
        onDelete = {
            onDismiss()
            scope.model.change(deleted) { core, space -> core.deleteRoom(space, room.id) }
        },
    ) {
        Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(Space.l)) {
            RoomShape(room, size = 72.dp)
            Column {
                Text(stringResource(R.string.home_area, number(room.area, 1)), style = MaterialTheme.typography.titleLarge)
                Text(roomContents(room), style = MaterialTheme.typography.bodyMedium, color = Look.tones.inkSoft)
            }
        }
        Field(name, { name = it }, stringResource(R.string.home_room_name))
        Whole(height, { height = it }, stringResource(R.string.home_height), suffix = "cm")
    }
}

/** A field for a whole number. */
@Composable
internal fun Whole(value: String, onChange: (String) -> Unit, label: String, modifier: Modifier = Modifier, suffix: String? = null) =
    Field(value, { text -> onChange(text.filter(Char::isDigit).take(4)) }, label, modifier, keyboard = KeyboardType.Number, suffix = suffix)
