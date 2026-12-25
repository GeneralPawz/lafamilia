package io.generalpawz.lafamilia.ui

import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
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
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyRow
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.Build
import androidx.compose.material.icons.filled.CheckCircle
import androidx.compose.material.icons.filled.CloudOff
import androidx.compose.material.icons.filled.Event
import androidx.compose.material.icons.filled.GroupAdd
import androidx.compose.material.icons.filled.HourglassBottom
import androidx.compose.material.icons.filled.MeetingRoom
import androidx.compose.material.icons.filled.NotificationsActive
import androidx.compose.material.icons.filled.ProductionQuantityLimits
import androidx.compose.material.icons.filled.Restaurant
import androidx.compose.material.icons.filled.Search
import androidx.compose.material.icons.filled.ShoppingCart
import androidx.compose.material.icons.filled.TaskAlt
import androidx.compose.material.icons.outlined.WbSunny
import androidx.compose.material3.Icon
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
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.layout.layout
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.pluralStringResource
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.dp
import io.generalpawz.lafamilia.R
import io.generalpawz.lafamilia.core.AgendaKind
import io.generalpawz.lafamilia.core.FirstStep
import io.generalpawz.lafamilia.core.MaintenanceState
import io.generalpawz.lafamilia.core.MealInfo
import io.generalpawz.lafamilia.core.TaskState
import io.generalpawz.lafamilia.platform.Reminders
import io.generalpawz.lafamilia.today
import io.generalpawz.lafamilia.ui.calendar.EntryCard
import io.generalpawz.lafamilia.ui.calendar.Opened
import io.generalpawz.lafamilia.ui.calendar.OpenedSheet
import io.generalpawz.lafamilia.ui.calendar.agenda
import io.generalpawz.lafamilia.ui.family.NoteCard
import io.generalpawz.lafamilia.ui.kit.Avatar
import io.generalpawz.lafamilia.ui.kit.Badge
import io.generalpawz.lafamilia.ui.kit.Empty
import io.generalpawz.lafamilia.ui.kit.LaFamiliaTheme
import io.generalpawz.lafamilia.ui.kit.ListRow
import io.generalpawz.lafamilia.ui.kit.LocalPageMargin
import io.generalpawz.lafamilia.ui.kit.Look
import io.generalpawz.lafamilia.ui.kit.Mood
import io.generalpawz.lafamilia.ui.kit.Page
import io.generalpawz.lafamilia.ui.kit.Pill
import io.generalpawz.lafamilia.ui.kit.QuietButton
import io.generalpawz.lafamilia.ui.kit.RoundButton
import io.generalpawz.lafamilia.ui.kit.SideButton
import io.generalpawz.lafamilia.ui.kit.Space
import io.generalpawz.lafamilia.ui.kit.group
import io.generalpawz.lafamilia.ui.kit.section
import io.generalpawz.lafamilia.ui.kitchen.MealRow
import io.generalpawz.lafamilia.ui.kitchen.MealSheet
import io.generalpawz.lafamilia.ui.tasks.RoutineCards
import io.generalpawz.lafamilia.ui.tasks.TaskSheet
import io.generalpawz.lafamilia.ui.tasks.tasks
import java.time.LocalDate
import java.time.LocalTime
import java.time.format.DateTimeFormatter
import java.time.format.FormatStyle

/** One thing that wants a look, and the screen that shows it. */
private class Hint(val section: String, val module: String, val icon: ImageVector, val text: String)

/** What Today shows as events: tasks and upkeep have places of their own. */
private val OfTheDay = setOf(AgendaKind.EVENT, AgendaKind.BIRTHDAY, AgendaKind.OUTSIDE)

/** The day of the person who holds the phone. */
@Composable
fun Today(scope: Scope) {
    val state = scope.state
    val first = scope.account.name.trim().substringBefore(' ')
    val greeting = when (LocalTime.now().hour) {
        in 4..10 -> R.string.shell_morning
        in 11..17 -> R.string.shell_day
        else -> R.string.shell_evening
    }
    val due = state.jobs.count { it.state == MaintenanceState.DUE }
    val hints = listOfNotNull(
        Hint(
            "inventory_expiring", "inventory", Icons.Filled.HourglassBottom,
            pluralStringResource(R.plurals.stock_today_expiring, state.expiringSoon, state.expiringSoon.toString()),
        ).takeIf { state.expiringSoon > 0 },
        Hint(
            "inventory_low_stock", "inventory", Icons.Filled.ProductionQuantityLimits,
            pluralStringResource(R.plurals.stock_today_low, state.runningLow, state.runningLow.toString()),
        ).takeIf { state.runningLow > 0 },
        Hint(
            "home_maintenance", "home", Icons.Filled.Build,
            pluralStringResource(R.plurals.shell_jobs_due, due, due.toString()),
        ).takeIf { due > 0 },
    )
    val day = scope.loaded { core, space -> core.myDay(space, scope.account.personId, today()) }
    val now = LocalDate.now()
    val events = scope.agenda(now, now.plusDays(1))
    val todays = events?.firstOrNull { it.day == today() }?.entries.orEmpty().filter { it.kind in OfTheDay }
    val tomorrows = events?.firstOrNull { it.day == now.plusDays(1).toString() }?.entries.orEmpty().filter { it.kind in OfTheDay }
    // What is due; what can wait for whenever stays with the tasks.
    val meals = scope.loaded { core, space -> core.meals(space, today(), today()).filter { !it.done } }.orEmpty()
    var openMeal by remember { mutableStateOf<MealInfo?>(null) }
    val mealsTitle = stringResource(R.string.kitchen_today)
    // What is over makes room for what is still to come.
    val clock = System.currentTimeMillis()
    val over = todays.count { !it.allDay && it.endMs < clock }
    var showOver by rememberSaveable { mutableStateOf(false) }
    val tasks = day?.tasks.orEmpty().filter { it.state != TaskState.WHENEVER } + day?.done.orEmpty()
    var opened by remember { mutableStateOf<Opened?>(null) }
    var openTask by remember { mutableStateOf<String?>(null) }
    // Asked where it matters: as soon as there is something to be reminded of.
    val context = LocalContext.current
    var declined by rememberSaveable { mutableStateOf(Reminders.allowed(context)) }
    val ask = rememberLauncherForActivityResult(ActivityResultContracts.RequestPermission()) {
        declined = true
        scope.model.sync()
    }
    val askReminders = !declined && (todays.isNotEmpty() || tomorrows.isNotEmpty() || tasks.isNotEmpty())
    val eventsTitle = stringResource(R.string.shell_events)
    val tomorrowTitle = stringResource(R.string.calendar_tomorrow)
    val tasksTitle = stringResource(R.string.nav_tasks)
    val doneCount = day?.done?.size ?: 0
    val glance = stringResource(R.string.shell_glance)
    val board = stringResource(R.string.shell_board)
    val steps = scope.loaded { core, space -> core.firstSteps(space) }.orEmpty().takeIf { scope.canEdit }.orEmpty()
    val stepsTitle = stringResource(R.string.shell_steps)

    Page(
        title = stringResource(greeting, first),
        subtitle = LocalDate.now().format(DateTimeFormatter.ofLocalizedDate(FormatStyle.FULL)),
        actions = {
            RoundButton(Icons.Filled.Search, stringResource(R.string.shell_search), {
                scope.nav.query = ""
                scope.nav.open(SEARCH)
            })
            val settings = stringResource(R.string.shell_settings)
            Box {
                Avatar(
                    scope.account.name,
                    scope.account.personId,
                    size = 48.dp,
                    modifier = Modifier.clip(CircleShape).clickable(role = Role.Button) { scope.nav.open(SETTINGS) }.semantics { contentDescription = settings },
                )
                // Something has not reached the server: behind the avatar it says what.
                if (state.online == false || state.waiting > 0) {
                    Box(Modifier.align(Alignment.TopEnd).size(13.dp).background(Look.tones.wash, CircleShape).padding(2.dp).background(Look.states.warn.text, CircleShape))
                }
            }
        },
        beside = {
            if (meals.isNotEmpty()) {
                section(mealsTitle)
                group(meals, key = { it.id }) { meal, shape -> MealRow(scope, meal, shape) { openMeal = meal } }
            }
            if (tomorrows.isNotEmpty()) {
                section(tomorrowTitle)
                for (entry in tomorrows) {
                    item(key = "tomorrow${entry.id}${entry.seriesDay}") { EntryCard(scope, entry, Modifier.padding(bottom = 6.dp)) { opened = Opened(entry) } }
                }
            }
            if (hints.isNotEmpty()) {
                section(glance)
                group(hints, key = { it.section }) { hint, shape ->
                    ListRow(
                        hint.text,
                        shape = shape,
                        leading = { Badge(hint.icon, module = hint.module) },
                        onClick = { scope.nav.open(hint.section) },
                    )
                }
            }
            if (state.notes.isNotEmpty()) {
                section(board)
                item(key = "notes") {
                    // The notes run from edge to edge of the screen.
                    LazyRow(
                        contentPadding = PaddingValues(horizontal = LocalPageMargin.current),
                        horizontalArrangement = Arrangement.spacedBy(10.dp),
                        modifier = Modifier.bleed(LocalPageMargin.current),
                    ) {
                        items(state.notes.take(6), key = { it.id }) { note ->
                            NoteCard(scope, note, lines = 5, onClick = { scope.nav.open("family_board") }, modifier = Modifier.width(232.dp))
                        }
                    }
                }
            }
        },
    ) {
        if (state.online == false) {
            item(key = "offline") {
                Row(Modifier.fillMaxWidth().padding(bottom = Space.s)) {
                    Pill(stringResource(R.string.shell_offline_short), Mood.Warn, icon = Icons.Filled.CloudOff)
                }
            }
        }
        if (askReminders) {
            item(key = "reminders") {
                ListRow(
                    stringResource(R.string.shell_reminders_off),
                    whole = true,
                    supporting = stringResource(R.string.shell_reminders_off_text),
                    leading = { Badge(Icons.Filled.NotificationsActive) },
                    below = {
                        FlowRow(Modifier.padding(top = Space.s), horizontalArrangement = Arrangement.spacedBy(Space.s)) {
                            SideButton(stringResource(R.string.shell_reminders_on), {
                                if (android.os.Build.VERSION.SDK_INT >= 33) ask.launch(android.Manifest.permission.POST_NOTIFICATIONS) else declined = true
                            })
                            QuietButton(stringResource(R.string.shell_not_now), { declined = true }, mood = Mood.Quiet)
                        }
                    },
                    modifier = Modifier.padding(top = Space.s),
                )
            }
        }
        if (!day?.routines.isNullOrEmpty()) {
            item(key = "routines") { RoutineCards(scope, day.routines, Modifier.padding(top = Space.s)) }
        }
        if (todays.isNotEmpty()) {
            section(eventsTitle) {
                if (over > 0) {
                    QuietButton(
                        if (showOver) stringResource(R.string.shell_hide_over) else pluralStringResource(R.plurals.shell_over, over, over.toString()),
                        { showOver = !showOver },
                        mood = Mood.Quiet,
                    )
                }
            }
            if (over == todays.size && !showOver) {
                item(key = "over") {
                    Text(stringResource(R.string.shell_all_over), style = MaterialTheme.typography.bodyLarge, color = Look.tones.inkSoft, modifier = Modifier.fillMaxWidth())
                }
            }
            for (entry in todays.filter { showOver || it.allDay || it.endMs >= clock }) {
                item(key = "${entry.id}${entry.seriesDay}") { EntryCard(scope, entry, Modifier.padding(bottom = 6.dp)) { opened = Opened(entry) } }
            }
        }
        if (tasks.isNotEmpty()) {
            section(tasksTitle) {
                Text("$doneCount/${tasks.size}", style = MaterialTheme.typography.labelMedium, color = Look.tones.inkSoft)
            }
            tasks(scope, tasks) { openTask = it.id }
        }
        if (steps.isNotEmpty()) {
            section(stepsTitle) {
                QuietButton(stringResource(R.string.shell_steps_hide), { scope.model.change { core, _ -> core.hideFirstSteps() } }, mood = Mood.Quiet)
            }
            group(steps, key = { "step${it.id}" }) { step, shape -> StepRow(scope, step, shape) }
        }
        if (steps.isEmpty() && day != null && events != null && hints.isEmpty() && state.notes.isEmpty() && tasks.isEmpty() && todays.isEmpty() && tomorrows.isEmpty() && day.routines.isEmpty()) {
            item(key = "quiet") {
                Empty(Icons.Outlined.WbSunny, stringResource(R.string.shell_all_quiet), stringResource(R.string.shell_all_quiet_text))
            }
        }
    }
    OpenedSheet(scope, opened) { opened = null }
    openMeal?.let { LaFamiliaTheme("kitchen") { MealSheet(scope, it, it.day, it.recipe, it.title, it.servings, above = null, onDismiss = { openMeal = null }) } }
    openTask?.let { TaskSheet(scope, it, onDismiss = { openTask = null }) }
}

/** One of the first steps in a new household; a tap leads to it. */
@Composable
private fun StepRow(scope: Scope, step: FirstStep, shape: androidx.compose.ui.graphics.Shape) {
    val nav = scope.nav
    val (icon, module, text) = when (step.id) {
        "invite" -> Triple(Icons.Filled.GroupAdd, "family", R.string.shell_step_invite)
        "task" -> Triple(Icons.Filled.TaskAlt, "tasks", R.string.shell_step_task)
        "shopping" -> Triple(Icons.Filled.ShoppingCart, "lists", R.string.shell_step_shopping)
        "event" -> Triple(Icons.Filled.Event, "calendar", R.string.shell_step_event)
        "home" -> Triple(Icons.Filled.MeetingRoom, "home", R.string.shell_step_home)
        else -> Triple(Icons.Filled.Restaurant, "kitchen", R.string.shell_step_recipe)
    }
    ListRow(
        stringResource(text), shape = shape, quiet = step.done,
        leading = { Badge(icon, module = module) },
        trailing = if (step.done) ({ Icon(Icons.Filled.CheckCircle, contentDescription = stringResource(R.string.shell_step_done), tint = Look.states.good.text) }) else null,
        onClick = {
            when (step.id) {
                "invite" -> nav.open("family_members")
                "task", "event" -> nav.adding = step.id
                "shopping" -> nav.open("lists_shopping")
                "home" -> nav.open("home_plan")
                else -> nav.open("kitchen_import")
            }
        }.takeIf { !step.done },
    )
}

/** Reaches over the page's margin on both sides. */
fun Modifier.bleed(margin: androidx.compose.ui.unit.Dp): Modifier = layout { measurable, constraints ->
    val extra = margin.roundToPx()
    val placeable = measurable.measure(constraints.copy(minWidth = 0, maxWidth = constraints.maxWidth + 2 * extra))
    layout(constraints.maxWidth, placeable.height) { placeable.place(-extra, 0) }
}
