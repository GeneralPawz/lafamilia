package io.generalpawz.lafamilia.ui.tasks

import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.lazy.LazyListScope
import androidx.compose.foundation.lazy.LazyRow
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.filled.Undo
import androidx.compose.material.icons.filled.Add
import androidx.compose.material.icons.filled.AddTask
import androidx.compose.material.icons.filled.Autorenew
import androidx.compose.material.icons.filled.Close
import androidx.compose.material.icons.filled.Edit
import androidx.compose.material.icons.filled.Event
import androidx.compose.material.icons.filled.MeetingRoom
import androidx.compose.material.icons.filled.Pause
import androidx.compose.material.icons.filled.PhotoCamera
import androidx.compose.material.icons.filled.PlayArrow
import androidx.compose.material.icons.filled.Schedule
import androidx.compose.material.icons.filled.SkipNext
import androidx.compose.material.icons.filled.Star
import androidx.compose.material.icons.outlined.Checklist
import androidx.compose.material.icons.outlined.WbSunny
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
import androidx.compose.ui.graphics.Shape
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.pluralStringResource
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.style.TextDecoration
import androidx.compose.ui.unit.dp
import io.generalpawz.lafamilia.R
import io.generalpawz.lafamilia.core.MemberRole
import io.generalpawz.lafamilia.core.QuickEntry
import io.generalpawz.lafamilia.core.QuickPerson
import io.generalpawz.lafamilia.core.RepeatRule
import io.generalpawz.lafamilia.core.StepDraft
import io.generalpawz.lafamilia.core.TaskDraft
import io.generalpawz.lafamilia.core.TaskInfo
import io.generalpawz.lafamilia.core.TaskState
import io.generalpawz.lafamilia.core.readQuick
import io.generalpawz.lafamilia.today
import io.generalpawz.lafamilia.ui.ClockPicker
import io.generalpawz.lafamilia.ui.People
import io.generalpawz.lafamilia.ui.RepeatPicker
import io.generalpawz.lafamilia.ui.Scope
import io.generalpawz.lafamilia.ui.WhoPicker
import io.generalpawz.lafamilia.ui.bleed
import io.generalpawz.lafamilia.ui.dayText
import io.generalpawz.lafamilia.ui.firstName
import io.generalpawz.lafamilia.ui.kit.CheckRing
import io.generalpawz.lafamilia.ui.kit.Choice
import io.generalpawz.lafamilia.ui.kit.Choices
import io.generalpawz.lafamilia.ui.kit.Empty
import io.generalpawz.lafamilia.ui.kit.Field
import io.generalpawz.lafamilia.ui.kit.ListRow
import io.generalpawz.lafamilia.ui.kit.LocalPageMargin
import io.generalpawz.lafamilia.ui.kit.Look
import io.generalpawz.lafamilia.ui.kit.Mood
import io.generalpawz.lafamilia.ui.kit.Page
import io.generalpawz.lafamilia.ui.kit.PickLine
import io.generalpawz.lafamilia.ui.kit.Pill
import io.generalpawz.lafamilia.ui.kit.ProgressRing
import io.generalpawz.lafamilia.ui.kit.QuietButton
import io.generalpawz.lafamilia.ui.kit.RoundButton
import io.generalpawz.lafamilia.ui.kit.Sheet
import io.generalpawz.lafamilia.ui.kit.SideButton
import io.generalpawz.lafamilia.ui.kit.Space
import io.generalpawz.lafamilia.ui.kit.Stepper
import io.generalpawz.lafamilia.ui.kit.SwitchLine
import io.generalpawz.lafamilia.ui.kit.group
import io.generalpawz.lafamilia.ui.kit.rememberPhotoSource
import io.generalpawz.lafamilia.ui.kit.section
import io.generalpawz.lafamilia.ui.loaded
import io.generalpawz.lafamilia.ui.member
import io.generalpawz.lafamilia.ui.repeatText
import io.generalpawz.lafamilia.ui.stock.DayPicker
import io.generalpawz.lafamilia.ui.timeText
import java.time.LocalDate
import java.time.LocalTime

/** When a task is due, in a word or two. */
@Composable
fun dueText(task: TaskInfo): String? {
    val due = task.due ?: return null
    val late = -(task.daysLeft ?: 0)
    return when {
        task.state == TaskState.PAUSED -> task.pausedUntil?.let { stringResource(R.string.tasks_paused_until, dayText(it)) }
        late > 0 -> pluralStringResource(R.plurals.tasks_overdue, late, late.toString())
        else -> listOfNotNull(dayText(due), task.time?.let(::timeText)).joinToString(", ")
    }
}

/** Who has done a task when somebody ticks it off here: a child without a phone when it is theirs, else the person who holds this one. */
private fun Scope.doer(task: TaskInfo): String {
    val whose = task.turn ?: task.who.singleOrNull()
    return if (member(whose)?.managed == true) whose!! else account.personId
}

/**
 * A task in a list. The ring does it, or takes back what was done today;
 * the row opens it.
 */
@OptIn(ExperimentalLayoutApi::class)
@Composable
fun TaskRow(scope: Scope, task: TaskInfo, shape: Shape, showDue: Boolean = true, onOpen: () -> Unit) {
    val done = task.doneToday
    val doneText = stringResource(R.string.tasks_done, task.name)
    val waiting = task.state == TaskState.WAITING || done?.waiting == true
    val canDo = scope.canEdit && (done != null || task.state !in setOf(TaskState.DONE, TaskState.PAUSED, TaskState.WAITING))
    ListRow(
        task.name,
        shape = shape,
        quiet = done != null,
        supporting = listOfNotNull(
            if (!showDue) task.time?.let(::timeText) else null,
            task.roomName,
            repeatText(task.repeat),
        ).joinToString(" · ").ifEmpty { null },
        leading = {
            CheckRing(
                done = done != null,
                description = stringResource(if (done != null) R.string.tasks_not_done else R.string.tasks_do),
                onClick = {
                    if (done != null) {
                        scope.model.change { core, space -> core.reopenTask(space, done.id) }
                    } else {
                        scope.model.change(doneText) { core, space -> core.completeTask(space, task.id, scope.doer(task), today()) }
                    }
                }.takeIf { canDo },
                module = "tasks",
            )
        },
        below = {
            val due = dueText(task)
            val ticked = task.steps.count { it.done }
            FlowRow(
                horizontalArrangement = Arrangement.spacedBy(6.dp),
                verticalArrangement = Arrangement.spacedBy(6.dp),
                modifier = Modifier.padding(top = if ((showDue && due != null) || waiting || task.steps.isNotEmpty() || task.points > 0u) 6.dp else 0.dp),
            ) {
                if (waiting) Pill(stringResource(R.string.tasks_waiting), Mood.Accent)
                if (showDue && due != null && done == null) {
                    Pill(due, if (task.state == TaskState.OVERDUE) Mood.Alarm else if (task.state == TaskState.TODAY) Mood.Warn else Mood.Quiet)
                }
                if (task.steps.isNotEmpty()) Pill("$ticked/${task.steps.size}", icon = Icons.Outlined.Checklist)
                if (task.points > 0u) Pill(task.points.toString(), icon = Icons.Filled.Star)
            }
        },
        trailing = { People(scope, done?.let { listOf(it.by) } ?: task.turn?.let { listOf(it) } ?: task.who) },
        onClick = onOpen,
    )
}

fun LazyListScope.tasks(scope: Scope, tasks: List<TaskInfo>, showDue: Boolean = true, onOpen: (TaskInfo) -> Unit) =
    group(tasks, key = { it.id }) { task, shape -> TaskRow(scope, task, shape, showDue) { onOpen(task) } }

/** What the person who holds the phone has to do, and how far they are. */
@Composable
fun MyDayPage(scope: Scope) {
    val day = scope.loaded { core, space -> core.myDay(space, scope.account.personId, today()) }
    var open by remember { mutableStateOf<String?>(null) }
    val texts = listOf(R.string.tasks_overdue_title, R.string.tasks_today, R.string.tasks_whenever, R.string.tasks_others, R.string.tasks_done_title)
        .map { stringResource(it) }
    val done = day?.done?.size ?: 0
    val left = day?.tasks?.count { it.state != TaskState.WHENEVER } ?: 0
    Page(
        stringResource(R.string.nav_tasks_my_day),
        subtitle = if (day == null || done + left == 0) null else stringResource(R.string.tasks_progress, done.toString(), (done + left).toString()),
        actions = {
            if (done + left > 0) {
                ProgressRing(done / (done + left).toFloat(), size = 56.dp) { Text("$done/${done + left}", style = MaterialTheme.typography.labelMedium) }
            }
        },
    ) {
        day ?: return@Page
        if (day.routines.isNotEmpty()) item(key = "routines") { RoutineCards(scope, day.routines, Modifier.padding(top = Space.s)) }
        val overdue = day.tasks.filter { it.state == TaskState.OVERDUE }
        val now = day.tasks.filter { it.state == TaskState.TODAY }
        val whenever = day.tasks.filter { it.state == TaskState.WHENEVER }
        if (day.tasks.isEmpty() && day.done.isEmpty() && day.routines.isEmpty()) {
            item(key = "empty") {
                Empty(
                    Icons.Outlined.WbSunny,
                    stringResource(R.string.tasks_free_title),
                    stringResource(R.string.tasks_free),
                    action = stringResource(R.string.tasks_new).takeIf { scope.canEdit },
                    onAction = { scope.nav.adding = "task" },
                )
            }
        }
        if (overdue.isNotEmpty()) section(texts[0])
        tasks(scope, overdue) { open = it.id }
        if (now.isNotEmpty()) section(texts[1])
        tasks(scope, now, showDue = false) { open = it.id }
        if (whenever.isNotEmpty()) section(texts[2])
        tasks(scope, whenever) { open = it.id }
        if (day.others.isNotEmpty()) section(texts[3])
        tasks(scope, day.others) { open = it.id }
        if (day.done.isNotEmpty()) section(texts[4])
        tasks(scope, day.done) { open = it.id }
    }
    open?.let { TaskSheet(scope, it, onDismiss = { open = null }) }
}

/** Every task of the household, by person if asked. */
@Composable
fun AllTasks(scope: Scope) {
    val all = scope.loaded { core, space -> core.tasks(space, today()) }
    var open by remember { mutableStateOf<String?>(null) }
    // `null`: everybody's.
    var person by rememberSaveable { mutableStateOf<String?>(null) }
    val headings = mapOf(
        TaskState.OVERDUE to R.string.tasks_overdue_title,
        TaskState.TODAY to R.string.tasks_today,
        TaskState.WAITING to R.string.tasks_waiting,
        TaskState.UPCOMING to R.string.tasks_upcoming,
        TaskState.WHENEVER to R.string.tasks_whenever,
        TaskState.PAUSED to R.string.tasks_paused,
        TaskState.DONE to R.string.tasks_done_title,
    ).mapValues { stringResource(it.value) }
    Page(stringResource(R.string.nav_tasks_all)) {
        all ?: return@Page
        if (all.isEmpty()) {
            item(key = "empty") {
                Empty(
                    Icons.Filled.AddTask,
                    stringResource(R.string.tasks_none_title),
                    stringResource(R.string.tasks_none),
                    action = stringResource(R.string.tasks_new).takeIf { scope.canEdit },
                    onAction = { scope.nav.adding = "task" },
                )
            }
            return@Page
        }
        item(key = "people") {
            LazyRow(
                contentPadding = PaddingValues(horizontal = LocalPageMargin.current),
                horizontalArrangement = Arrangement.spacedBy(Space.s),
                modifier = Modifier.bleed(LocalPageMargin.current),
            ) {
                item { Choice(stringResource(R.string.tasks_everybody), person == null, { person = null }) }
                for (member in scope.household.members) {
                    item(key = member.personId) {
                        Choice(member.name.substringBefore(' '), person == member.personId, { person = member.personId })
                    }
                }
            }
        }
        val shown = all.filter { task -> person == null || (task.turn?.let { it == person } ?: (person in task.who)) }
        for ((state, heading) in headings) {
            val some = shown.filter { it.state == state }
            if (some.isEmpty()) continue
            section(heading, key = state)
            tasks(scope, some, showDue = state != TaskState.TODAY) { open = it.id }
        }
        if (shown.isEmpty()) {
            item(key = "none") { Empty(Icons.Outlined.WbSunny, stringResource(R.string.tasks_free_title), stringResource(R.string.tasks_free_person, scope.firstName(person))) }
        }
    }
    open?.let { TaskSheet(scope, it, onDismiss = { open = null }) }
}

/** A task opened: its steps to tick, what it is about, and what else can be done with it. */
@OptIn(ExperimentalLayoutApi::class)
@Composable
fun TaskSheet(scope: Scope, id: String, onDismiss: () -> Unit) {
    val task = scope.loaded(id) { core, space -> core.task(space, id, today()) } ?: return
    var editing by remember { mutableStateOf(false) }
    var pausing by remember { mutableStateOf(false) }
    var by by remember(task.id) { mutableStateOf(scope.doer(task)) }
    if (editing) {
        TaskEditor(scope, task, above = null, onDismiss = onDismiss)
        return
    }
    val done = task.doneToday
    val doneText = stringResource(R.string.tasks_done, task.name)
    val skippedText = stringResource(R.string.tasks_skipped, task.name)
    val canDo = scope.canEdit && done == null && task.state !in setOf(TaskState.DONE, TaskState.PAUSED, TaskState.WAITING)
    val proof = rememberPhotoSource { bytes ->
        val photo = scope.model.read { core, space -> core.addPhoto(space, bytes) } ?: return@rememberPhotoSource
        onDismiss()
        scope.model.change(doneText) { core, space -> core.completeTaskWith(space, task.id, by, today(), photo) }
    }
    Sheet(
        task.name,
        onDismiss,
        save = stringResource(R.string.tasks_do).takeIf { canDo },
        onSave = {
            onDismiss()
            scope.model.change(doneText) { core, space -> core.completeTask(space, task.id, by, today()) }
        },
        tool = if (scope.canEdit) ({ RoundButton(Icons.Filled.Edit, stringResource(R.string.shell_edit), { editing = true }) }) else null,
    ) {
        FlowRow(horizontalArrangement = Arrangement.spacedBy(Space.s), verticalArrangement = Arrangement.spacedBy(Space.s)) {
            dueText(task)?.let {
                Pill(it, if (task.state == TaskState.OVERDUE) Mood.Alarm else Mood.Accent, icon = Icons.Filled.Event)
            }
            repeatText(task.repeat)?.let { Pill(it, icon = Icons.Filled.Autorenew) }
            task.roomName?.let { Pill(it, icon = Icons.Filled.MeetingRoom) }
            if (task.points > 0u) Pill(pluralStringResource(R.plurals.tasks_points, task.points.toInt(), task.points.toString()), icon = Icons.Filled.Star)
        }
        if (task.note.isNotEmpty()) Text(task.note, style = MaterialTheme.typography.bodyLarge)
        val people = task.turn?.let { listOf(it) } ?: task.who
        if (people.isNotEmpty()) {
            Row(verticalAlignment = Alignment.CenterVertically) {
                People(scope, people, size = 36.dp)
                Text(
                    if (task.turn != null) stringResource(R.string.tasks_turn, scope.firstName(task.turn)) else people.joinToString(", ") { scope.firstName(it) },
                    style = MaterialTheme.typography.bodyLarge,
                    modifier = Modifier.padding(start = Space.m),
                )
            }
        }
        if (task.steps.isNotEmpty()) {
            Column(verticalArrangement = Arrangement.spacedBy(3.dp), modifier = Modifier.padding(top = Space.s)) {
                for (step in task.steps) {
                    StepLine(step.name, step.done, enabled = canDo) { scope.model.change { core, space -> core.setStep(space, step.id, !step.done, today()) } }
                }
            }
        }
        task.last?.let { last ->
            val by = scope.member(last.by)?.name.orEmpty()
            Text(
                stringResource(if (last.skipped) R.string.tasks_last_skipped else R.string.tasks_last, dayText(java.time.Instant.ofEpochMilli(last.at).atZone(java.time.ZoneId.systemDefault()).toLocalDate().toString()), by),
                style = MaterialTheme.typography.bodyMedium,
                color = Look.tones.inkSoft,
            )
        }
        val doers = scope.household.members.filter { it.role != MemberRole.GUEST }
        if (canDo && doers.size > 1) {
            Choices(stringResource(R.string.tasks_done_by), line = true) {
                for (each in doers) Choice(if (each.personId == scope.account.personId) stringResource(R.string.tasks_done_by_me) else each.name.substringBefore(' '), by == each.personId, { by = each.personId })
            }
        }
        if (scope.canEdit) {
            FlowRow(horizontalArrangement = Arrangement.spacedBy(Space.s), verticalArrangement = Arrangement.spacedBy(Space.s)) {
                if (done != null) {
                    SideButton(stringResource(R.string.tasks_not_done), {
                        onDismiss()
                        scope.model.change { core, space -> core.reopenTask(space, done.id) }
                    }, icon = Icons.AutoMirrored.Filled.Undo)
                }
                if (canDo) SideButton(stringResource(R.string.tasks_do_photo), proof.camera, icon = Icons.Filled.PhotoCamera)
                if (canDo && task.repeat != RepeatRule.Never) {
                    SideButton(stringResource(R.string.tasks_skip), {
                        onDismiss()
                        scope.model.change(skippedText) { core, space -> core.skipTask(space, task.id, scope.account.personId, today()) }
                    }, icon = Icons.Filled.SkipNext)
                }
                if (task.state == TaskState.PAUSED) {
                    SideButton(stringResource(R.string.tasks_resume), { scope.model.change { core, space -> core.pauseTask(space, task.id, null) } }, icon = Icons.Filled.PlayArrow)
                } else if (task.repeat != RepeatRule.Never) {
                    SideButton(stringResource(R.string.tasks_pause), { pausing = true }, icon = Icons.Filled.Pause)
                }
            }
        }
    }
    if (pausing) {
        DayPicker(LocalDate.now().plusWeeks(2).toString(), onDismiss = { pausing = false }) { day ->
            scope.model.change { core, space -> core.pauseTask(space, task.id, day) }
        }
    }
}

/** A step to tick, large enough for small hands. */
@Composable
fun StepLine(name: String, done: Boolean, enabled: Boolean, onClick: () -> Unit) {
    Row(
        Modifier
            .fillMaxWidth()
            .clip(RoundedCornerShape(14.dp))
            .background(Look.tones.surface)
            .clickable(enabled = enabled, onClick = onClick)
            .heightIn(min = 52.dp)
            .padding(horizontal = Space.s),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        CheckRing(done, name, onClick.takeIf { enabled })
        Text(
            name,
            style = MaterialTheme.typography.bodyLarge,
            color = if (done) Look.tones.inkSoft else Look.tones.ink,
            textDecoration = if (done) TextDecoration.LineThrough else null,
            modifier = Modifier.padding(start = Space.s),
        )
    }
}

/** What the line a person typed says besides its text, for tasks and events alike. */
fun quick(scope: Scope, line: String): QuickEntry? = runCatching {
    readQuick(line, today(), "%02d:%02d".format(LocalTime.now().hour, LocalTime.now().minute), scope.household.members.map { QuickPerson(it.personId, it.name) })
}.getOrNull()

/** Makes a task, or changes one. A new one can be said in one line: `Müll rausbringen jeden Dienstag`. */
@Composable
fun TaskEditor(scope: Scope, task: TaskInfo?, above: (@Composable () -> Unit)?, onDismiss: () -> Unit) {
    var name by rememberSaveable { mutableStateOf(task?.name.orEmpty()) }
    // What was set by hand; the line fills in the rest.
    var setDay by remember { mutableStateOf<String?>(task?.day) }
    var daySet by remember { mutableStateOf(task != null) }
    var setTime by remember { mutableStateOf<String?>(task?.time) }
    var timeSet by remember { mutableStateOf(task != null) }
    var setRepeat by remember { mutableStateOf<RepeatRule?>(task?.repeat) }
    var setWho by remember { mutableStateOf<List<String>?>(task?.who) }
    val read = remember(name) { if (task == null) quick(scope, name) else null }
    val day = if (daySet) setDay else read?.day
    val time = if (timeSet) setTime else read?.time
    val repeat = setRepeat ?: read?.repeat ?: RepeatRule.Never
    val who = setWho ?: read?.people ?: emptyList()
    val title = if (read != null && !(daySet && timeSet && setRepeat != null)) read.text else name

    var rotates by remember { mutableStateOf(task?.rotates ?: false) }
    var points by remember { mutableStateOf(task?.points?.toInt() ?: 0) }
    var check by remember { mutableStateOf(task?.check ?: false) }
    var room by remember { mutableStateOf(task?.room) }
    var note by rememberSaveable { mutableStateOf(task?.note.orEmpty()) }
    val steps = remember { mutableStateListOf<StepDraft>().apply { task?.steps?.forEach { add(StepDraft(it.id, it.name)) } } }
    var more by rememberSaveable { mutableStateOf(task != null && (task.points > 0u || task.check || task.room != null || task.note.isNotEmpty() || task.steps.isNotEmpty())) }
    var pickingDay by remember { mutableStateOf(false) }
    var pickingTime by remember { mutableStateOf(false) }
    val deleted = stringResource(R.string.shell_deleted, task?.name.orEmpty())

    Sheet(
        stringResource(if (task == null) R.string.tasks_new else R.string.tasks_edit),
        onDismiss,
        save = stringResource(R.string.shell_save),
        canSave = title.isNotBlank() && steps.all { it.name.isNotBlank() || it.id.isEmpty() },
        onSave = {
            onDismiss()
            val draft = TaskDraft(
                task?.id.orEmpty(), title.trim(), note, room,
                // A task that repeats has to start somewhere.
                day ?: today().takeIf { repeat != RepeatRule.Never || time != null },
                time, repeat, who, rotates && who.size > 1, points.toUInt(), check,
                steps.filter { it.name.isNotBlank() },
            )
            scope.model.change(onDone = {
                if (task == null && scope.state.moduleOfSection(scope.nav.section) != "tasks" && scope.nav.section != "today") scope.nav.open("tasks_all")
            }) { core, space -> core.saveTask(space, draft, today()) }
        },
        onDelete = task?.let {
            {
                onDismiss()
                scope.model.change(deleted) { core, space -> core.deleteTask(space, it.id) }
            }
        },
        above = above,
    ) {
        Field(name, { name = it }, stringResource(R.string.tasks_name), first = task == null)
        if (task == null && name.isBlank()) {
            Text(stringResource(R.string.tasks_name_hint), style = MaterialTheme.typography.bodyMedium, color = Look.tones.inkSoft)
        }
        PickLine(
            Icons.Filled.Event, stringResource(R.string.tasks_day), day?.let { dayText(it) }, { pickingDay = true },
            onClear = { daySet = true; setDay = null; timeSet = true; setTime = null; setRepeat = RepeatRule.Never },
        )
        if (day != null) {
            PickLine(
                Icons.Filled.Schedule, stringResource(R.string.tasks_time), time?.let(::timeText), { pickingTime = true },
                onClear = { timeSet = true; setTime = null },
            )
        }
        RepeatPicker(repeat, day?.let(LocalDate::parse) ?: LocalDate.now(), afterDone = true) {
            setRepeat = it
            if (day == null && it != RepeatRule.Never) { daySet = true; setDay = today() }
        }
        WhoPicker(scope, stringResource(R.string.tasks_who), who, stringResource(R.string.tasks_anyone), { setWho = it })
        if (who.size > 1) {
            SwitchLine(stringResource(R.string.tasks_rotates), rotates, { rotates = it }, supporting = stringResource(R.string.tasks_rotates_text, who.joinToString(" → ") { scope.firstName(it) }))
        }
        if (!more) {
            QuietButton(stringResource(R.string.tasks_more), { more = true })
        } else {
            Steps(steps)
            Row(verticalAlignment = Alignment.CenterVertically) {
                Column(Modifier.weight(1f)) {
                    Text(stringResource(R.string.tasks_points_label), style = MaterialTheme.typography.bodyLarge)
                    Text(stringResource(R.string.tasks_points_text), style = MaterialTheme.typography.bodySmall, color = Look.tones.inkSoft)
                }
                Stepper(
                    points.toString(), stringResource(R.string.tasks_points_less), stringResource(R.string.tasks_points_more),
                    onLess = { points -= 1 }.takeIf { points > 0 }, onMore = { points += 1 }.takeIf { points < 100 },
                )
            }
            SwitchLine(stringResource(R.string.tasks_check), check, { check = it }, supporting = stringResource(R.string.tasks_check_text))
            val rooms = scope.state.plan?.rooms.orEmpty()
            if (rooms.isNotEmpty()) {
                Choices(stringResource(R.string.home_room), line = true) {
                    Choice(stringResource(R.string.home_no_room), room == null, { room = null })
                    for (each in rooms) Choice(each.name, room == each.id, { room = each.id })
                }
            }
            Field(note, { note = it }, stringResource(R.string.tasks_note), lines = 2)
        }
    }
    if (pickingDay) DayPicker(day, onDismiss = { pickingDay = false }) { daySet = true; setDay = it }
    if (pickingTime) ClockPicker(time, onDismiss = { pickingTime = false }) { timeSet = true; setTime = it }
}

private fun io.generalpawz.lafamilia.UiState.moduleOfSection(section: String): String? =
    menu.firstOrNull { section in it.sections }?.id

/** The steps of a task or a routine, each a line; the last line is always free. */
@Composable
fun Steps(steps: MutableList<StepDraft>) {
    Text(stringResource(R.string.tasks_steps), style = MaterialTheme.typography.titleSmall, color = Look.tones.inkSoft)
    for (index in steps.indices) {
        Field(
            steps[index].name,
            { steps[index] = steps[index].copy(name = it) },
            stringResource(R.string.tasks_step, (index + 1).toString()),
            trailing = {
                androidx.compose.material3.IconButton(onClick = { steps.removeAt(index) }) {
                    Icon(Icons.Filled.Close, contentDescription = stringResource(R.string.shell_clear))
                }
            },
            onEnter = { steps.add(index + 1, StepDraft("", "")) },
        )
    }
    SideButton(stringResource(R.string.tasks_step_add), { steps += StepDraft("", "") }, icon = Icons.Filled.Add, wide = true)
}
