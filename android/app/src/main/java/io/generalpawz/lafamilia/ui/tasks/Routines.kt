package io.generalpawz.lafamilia.ui.tasks

import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyRow
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.Backpack
import androidx.compose.material.icons.filled.Bedtime
import androidx.compose.material.icons.filled.Cottage
import androidx.compose.material.icons.filled.LightMode
import androidx.compose.material.icons.filled.Restaurant
import androidx.compose.material.icons.filled.Schedule
import androidx.compose.material.icons.filled.SportsSoccer
import androidx.compose.material.icons.filled.Star
import androidx.compose.material.icons.outlined.WbTwilight
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateListOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.toggleableState
import androidx.compose.ui.state.ToggleableState
import androidx.compose.ui.unit.dp
import io.generalpawz.lafamilia.R
import io.generalpawz.lafamilia.core.RoutineDraft
import io.generalpawz.lafamilia.core.RoutineInfo
import io.generalpawz.lafamilia.core.RoutineToday
import io.generalpawz.lafamilia.core.StepDraft
import io.generalpawz.lafamilia.core.routineIcons
import io.generalpawz.lafamilia.today
import io.generalpawz.lafamilia.ui.ClockPicker
import io.generalpawz.lafamilia.ui.People
import io.generalpawz.lafamilia.ui.Scope
import io.generalpawz.lafamilia.ui.WhoPicker
import io.generalpawz.lafamilia.ui.bleed
import io.generalpawz.lafamilia.ui.kit.Badge
import io.generalpawz.lafamilia.ui.kit.Empty
import io.generalpawz.lafamilia.ui.kit.Field
import io.generalpawz.lafamilia.ui.kit.ListRow
import io.generalpawz.lafamilia.ui.kit.LocalPageMargin
import io.generalpawz.lafamilia.ui.kit.Look
import io.generalpawz.lafamilia.ui.kit.Page
import io.generalpawz.lafamilia.ui.kit.PickLine
import io.generalpawz.lafamilia.ui.kit.ProgressRing
import io.generalpawz.lafamilia.ui.kit.Radius
import io.generalpawz.lafamilia.ui.kit.Sheet
import io.generalpawz.lafamilia.ui.kit.Space
import io.generalpawz.lafamilia.ui.kit.group
import io.generalpawz.lafamilia.ui.kit.section
import io.generalpawz.lafamilia.ui.loaded
import io.generalpawz.lafamilia.ui.timeText
import io.generalpawz.lafamilia.ui.weekdayText

fun routineIcon(id: String): ImageVector = when (id) {
    "morning" -> Icons.Outlined.WbTwilight
    "noon" -> Icons.Filled.Restaurant
    "evening" -> Icons.Filled.Bedtime
    "school" -> Icons.Filled.Backpack
    "sport" -> Icons.Filled.SportsSoccer
    "weekend" -> Icons.Filled.Cottage
    "star" -> Icons.Filled.Star
    else -> Icons.Filled.LightMode
}

/** Today's routines side by side; a tap opens the steps. */
@Composable
fun RoutineCards(scope: Scope, routines: List<RoutineToday>, modifier: Modifier = Modifier) {
    var open by remember { mutableStateOf<String?>(null) }
    val tones = Look.of("tasks")
    LazyRow(
        contentPadding = PaddingValues(horizontal = LocalPageMargin.current),
        horizontalArrangement = Arrangement.spacedBy(10.dp),
        modifier = modifier.bleed(LocalPageMargin.current),
    ) {
        items(routines, key = { it.id }) { routine ->
            val done = routine.steps.count { it.done }
            val all = routine.steps.size
            Row(
                Modifier
                    .then(if (routines.size == 1) Modifier.fillParentMaxWidth() else Modifier.width(210.dp))
                    .clip(RoundedCornerShape(Radius.card))
                    .background(tones.soft)
                    .clickable(role = Role.Button) { open = routine.id }
                    .padding(Space.l),
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(Space.m),
            ) {
                ProgressRing(if (all == 0) 0f else done / all.toFloat(), size = 52.dp, color = tones.accent) {
                    Icon(routineIcon(routine.icon), contentDescription = null, tint = tones.onSoft, modifier = Modifier.size(24.dp))
                }
                Column {
                    Text(routine.name, style = MaterialTheme.typography.titleMedium, color = tones.onSoft, maxLines = 2)
                    Text(
                        if (all > 0 && done == all) stringResource(R.string.tasks_all_done) else listOfNotNull("$done/$all", routine.time?.let(::timeText)).joinToString(" · "),
                        style = MaterialTheme.typography.bodyMedium,
                        color = tones.onSoft,
                    )
                }
            }
        }
    }
    routines.firstOrNull { it.id == open }?.let { RoutineSteps(scope, it, onDismiss = { open = null }) }
}

@Composable
private fun RoutineSteps(scope: Scope, routine: RoutineToday, onDismiss: () -> Unit) {
    val done = routine.steps.count { it.done }
    val all = routine.steps.size
    Sheet(routine.name, onDismiss) {
        Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(Space.l)) {
            ProgressRing(if (all == 0) 0f else done / all.toFloat(), size = 72.dp) {
                Icon(routineIcon(routine.icon), contentDescription = null, tint = Look.tones.accent, modifier = Modifier.size(32.dp))
            }
            Text(
                if (all > 0 && done == all) stringResource(R.string.tasks_all_done) else stringResource(R.string.tasks_progress, done.toString(), all.toString()),
                style = MaterialTheme.typography.titleLarge,
            )
        }
        Column(verticalArrangement = Arrangement.spacedBy(Space.xs)) {
            for (step in routine.steps) {
                StepLine(step.name, step.done, enabled = scope.canEdit) {
                    scope.model.change { core, space -> core.tickRoutine(space, step.id, scope.account.personId, today(), !step.done) }
                }
            }
        }
    }
}

/** The household's routines: what belongs together every morning, evening or before school. */
@Composable
fun Routines(scope: Scope) {
    val mine = scope.loaded { core, space -> core.myDay(space, scope.account.personId, today()).routines }
    val all = scope.loaded { core, space -> core.routines(space) }
    var editing by remember { mutableStateOf<RoutineInfo?>(null) }
    val headings = stringResource(R.string.tasks_today) to stringResource(R.string.tasks_routines_all)
    Page(stringResource(R.string.nav_tasks_routines)) {
        all ?: return@Page
        if (all.isEmpty()) {
            item(key = "empty") {
                Empty(
                    Icons.Outlined.WbTwilight,
                    stringResource(R.string.tasks_routines_none_title),
                    stringResource(R.string.tasks_routines_none),
                    action = stringResource(R.string.tasks_routine_new).takeIf { scope.canEdit },
                    onAction = { scope.nav.adding = "routine" },
                )
            }
            return@Page
        }
        if (!mine.isNullOrEmpty()) {
            section(headings.first)
            item(key = "today") { RoutineCards(scope, mine) }
        }
        section(headings.second)
        group(all, key = { it.id }) { routine, shape ->
            ListRow(
                routine.name,
                supporting = listOfNotNull(
                    if (routine.weekdays.isEmpty()) stringResource(R.string.tasks_every_day) else routine.weekdays.joinToString(", ") { weekdayText(it.toInt()) },
                    routine.time?.let(::timeText),
                ).joinToString(" · "),
                shape = shape,
                leading = { Badge(routineIcon(routine.icon)) },
                trailing = { People(scope, routine.who) },
                onClick = { editing = routine }.takeIf { scope.canEdit },
            )
        }
    }
    editing?.let { RoutineSheet(scope, it, above = null, onDismiss = { editing = null }) }
}

@Composable
fun RoutineSheet(scope: Scope, routine: RoutineInfo?, above: (@Composable () -> Unit)?, onDismiss: () -> Unit) {
    var name by rememberSaveable { mutableStateOf(routine?.name.orEmpty()) }
    var icon by rememberSaveable { mutableStateOf(routine?.icon ?: "morning") }
    var who by remember { mutableStateOf(routine?.who.orEmpty()) }
    var weekdays by remember { mutableStateOf(routine?.weekdays?.map { it.toInt() }?.ifEmpty { null } ?: (1..7).toList()) }
    var time by rememberSaveable { mutableStateOf(routine?.time) }
    val steps = remember {
        mutableStateListOf<StepDraft>().apply {
            routine?.steps?.forEach { add(StepDraft(it.id, it.name)) }
            if (routine == null) add(StepDraft("", ""))
        }
    }
    var picking by remember { mutableStateOf(false) }
    val deleted = stringResource(R.string.shell_deleted, routine?.name.orEmpty())
    Sheet(
        routine?.name ?: stringResource(R.string.tasks_routine_new),
        onDismiss,
        save = stringResource(R.string.shell_save),
        canSave = name.isNotBlank() && steps.any { it.name.isNotBlank() } && weekdays.isNotEmpty(),
        onSave = {
            onDismiss()
            val draft = RoutineDraft(
                routine?.id.orEmpty(), name, icon, who,
                if (weekdays.size == 7) byteArrayOf() else weekdays.sorted().map { it.toByte() }.toByteArray(),
                time, steps.filter { it.name.isNotBlank() },
            )
            scope.model.change(onDone = { if (routine == null && scope.nav.section != "tasks_routines") scope.nav.open("tasks_routines") }) { core, space ->
                core.saveRoutine(space, draft)
            }
        },
        onDelete = routine?.let {
            {
                onDismiss()
                scope.model.change(deleted) { core, space -> core.deleteRoutine(space, it.id) }
            }
        },
        above = above,
    ) {
        Field(name, { name = it }, stringResource(R.string.tasks_routine_name), first = routine == null)
        Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.SpaceBetween) {
            for (each in remember { routineIcons() }) {
                val chosen = each == icon
                Box(
                    Modifier.size(42.dp).clip(CircleShape).background(if (chosen) Look.tones.accent else Look.tones.raised)
                        .clickable(role = Role.RadioButton) { icon = each },
                    contentAlignment = Alignment.Center,
                ) { Icon(routineIcon(each), contentDescription = null, tint = if (chosen) Look.tones.onAccent else Look.tones.ink, modifier = Modifier.size(22.dp)) }
            }
        }
        Steps(steps)
        WhoPicker(scope, stringResource(R.string.tasks_who), who, stringResource(R.string.tasks_everybody), { who = it })
        Weekdays(weekdays) { weekdays = it }
        PickLine(Icons.Filled.Schedule, stringResource(R.string.tasks_time), time?.let(::timeText), { picking = true }, onClear = { time = null })
    }
    if (picking) ClockPicker(time ?: "07:00", onDismiss = { picking = false }) { time = it }
}

/** The days of the week as round buttons. */
@Composable
fun Weekdays(chosen: List<Int>, onChange: (List<Int>) -> Unit) {
    Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.SpaceBetween) {
        for (day in 1..7) {
            val on = day in chosen
            Box(
                Modifier.size(42.dp).clip(CircleShape).background(if (on) Look.tones.accent else Look.tones.raised)
                    .clickable(role = Role.Checkbox) { onChange(if (on) chosen - day else chosen + day) }
                    .semantics { toggleableState = ToggleableState(on) },
                contentAlignment = Alignment.Center,
            ) {
                Text(weekdayText(day).take(2), style = MaterialTheme.typography.labelLarge, color = if (on) Look.tones.onAccent else Look.tones.ink)
            }
        }
    }
}
