package io.generalpawz.lafamilia.ui.home

import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.material3.Button
import androidx.compose.material3.Card
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.unit.dp
import io.generalpawz.lafamilia.AppModel
import io.generalpawz.lafamilia.R
import io.generalpawz.lafamilia.core.HomePlan
import io.generalpawz.lafamilia.core.OpeningType

/** The home's rooms, storey by storey, as a list. */
@Composable
fun Rooms(model: AppModel, plan: HomePlan, canEdit: Boolean) {
    var level by rememberSaveable { mutableIntStateOf(0) }
    var adding by rememberSaveable { mutableStateOf(false) }
    var editing by rememberSaveable { mutableStateOf<String?>(null) }
    val here = plan.rooms.filter { it.level == level }

    Text(stringResource(R.string.nav_home_rooms), style = MaterialTheme.typography.headlineMedium)
    Text(
        stringResource(R.string.home_rooms_summary, plan.rooms.size.toString(), number(plan.rooms.sumOf { it.area }, 1)),
        color = MaterialTheme.colorScheme.onSurfaceVariant,
    )
    LevelStepper(level, onChange = { level = it })
    LazyColumn(verticalArrangement = Arrangement.spacedBy(8.dp)) {
        if (here.isEmpty()) {
            item { Text(stringResource(R.string.home_no_rooms), color = MaterialTheme.colorScheme.onSurfaceVariant) }
        }
        items(here, key = { it.id }) { room ->
            Card(Modifier.fillMaxWidth().clickable(enabled = canEdit) { editing = room.id }) {
                Column(Modifier.padding(16.dp)) {
                    Text(room.name, style = MaterialTheme.typography.titleMedium)
                    Text(stringResource(R.string.home_area, number(room.area)))
                    Text(
                        stringResource(
                            R.string.home_room_contents,
                            room.openings.count { it.kind == OpeningType.DOOR }.toString(),
                            room.openings.count { it.kind == OpeningType.WINDOW }.toString(),
                            room.furniture.size.toString(),
                        ),
                        style = MaterialTheme.typography.bodySmall,
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                    )
                }
            }
        }
        if (canEdit) {
            item { Button(onClick = { adding = true }) { Text(stringResource(R.string.home_add_room)) } }
        }
        // Room for the orb, so that the last entry is not under it.
        item { Spacer(Modifier.height(88.dp)) }
    }

    if (adding) {
        AddRoomDialog(
            onDismiss = { adding = false },
            onAdd = { name, preset ->
                adding = false
                model.home { core, space -> core.addRoom(space, name, level, preset) }
            },
        )
    }
    plan.rooms.firstOrNull { it.id == editing }?.let { room ->
        RoomDialog(
            room,
            onDismiss = { editing = null },
            onSave = { name, height ->
                editing = null
                model.home { core, space ->
                    if (name != room.name) core.renameRoom(space, room.id, name)
                    if (height != room.height) core.setRoomHeight(space, room.id, height)
                }
            },
            onDelete = {
                editing = null
                model.home { core, space -> core.deleteRoom(space, room.id) }
            },
        )
    }
}
