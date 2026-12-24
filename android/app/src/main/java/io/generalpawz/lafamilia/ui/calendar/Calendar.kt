package io.generalpawz.lafamilia.ui.calendar

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.gestures.detectTapGestures
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.IntrinsicSize
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.aspectRatio
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.offset
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.pager.HorizontalPager
import androidx.compose.foundation.pager.rememberPagerState
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.Build
import androidx.compose.material.icons.filled.Cake
import androidx.compose.material.icons.filled.Description
import androidx.compose.material.icons.filled.TaskAlt
import androidx.compose.material.icons.filled.Today
import androidx.compose.material.icons.outlined.CalendarMonth
import androidx.compose.material.icons.outlined.TaskAlt
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.res.pluralStringResource
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.style.TextDecoration
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import io.generalpawz.lafamilia.R
import io.generalpawz.lafamilia.core.AgendaDay
import io.generalpawz.lafamilia.core.AgendaEntry
import io.generalpawz.lafamilia.core.AgendaKind
import io.generalpawz.lafamilia.today
import io.generalpawz.lafamilia.ui.People
import io.generalpawz.lafamilia.ui.Scope
import io.generalpawz.lafamilia.ui.dayText
import io.generalpawz.lafamilia.ui.kit.BelowLists
import io.generalpawz.lafamilia.ui.kit.Empty
import io.generalpawz.lafamilia.ui.kit.Look
import io.generalpawz.lafamilia.ui.kit.Page
import io.generalpawz.lafamilia.ui.kit.PageTitle
import io.generalpawz.lafamilia.ui.kit.Pill
import io.generalpawz.lafamilia.ui.kit.Radius
import io.generalpawz.lafamilia.ui.kit.RoundButton
import io.generalpawz.lafamilia.ui.kit.Sheet
import io.generalpawz.lafamilia.ui.kit.Space
import io.generalpawz.lafamilia.ui.kit.TitleFace
import io.generalpawz.lafamilia.ui.kit.Tones
import io.generalpawz.lafamilia.ui.kit.personTones
import io.generalpawz.lafamilia.ui.kit.section
import io.generalpawz.lafamilia.ui.loaded
import io.generalpawz.lafamilia.ui.longDay
import io.generalpawz.lafamilia.ui.tasks.TaskSheet
import io.generalpawz.lafamilia.ui.timeText
import io.generalpawz.lafamilia.ui.weekdayText
import java.time.LocalDate
import java.time.LocalTime
import java.time.YearMonth
import java.time.ZoneId
import java.time.format.DateTimeFormatter
import java.time.format.TextStyle
import java.time.temporal.IsoFields
import java.util.Locale
import kotlinx.coroutines.launch

/** The phone's time zone by its name. */
fun zone(): String = ZoneId.systemDefault().id

/** What is on from one day to another, from the core. */
@Composable
fun Scope.agenda(from: LocalDate, to: LocalDate): List<AgendaDay>? =
    loaded(from, to) { core, space -> core.agenda(space, from.toString(), to.toString(), today(), zone()) }?.let { days ->
        // Daily chores would bury the events, so they come when asked for.
        if (nav.withTasks) days else remember(days) {
            days.map { day -> day.copy(entries = day.entries.filter { it.kind != AgendaKind.TASK && it.kind != AgendaKind.MAINTENANCE }) }
                .filter { it.entries.isNotEmpty() }
        }
    }

/** Shows or hides the tasks in a calendar. */
@Composable
private fun TasksButton(scope: Scope) {
    val on = scope.nav.withTasks
    RoundButton(
        if (on) Icons.Filled.TaskAlt else Icons.Outlined.TaskAlt,
        stringResource(if (on) R.string.calendar_hide_tasks else R.string.calendar_show_tasks),
        { scope.nav.withTasks = !on },
        chosen = on,
    )
}

/** An entry's colours: those of the one person it is about, else those of what it is. */
@Composable
fun entryTones(entry: AgendaEntry): Tones = when (entry.kind) {
    AgendaKind.TASK -> Look.of("tasks")
    AgendaKind.MAINTENANCE -> Look.of("home")
    AgendaKind.BIRTHDAY, AgendaKind.MEDICATION -> Look.of("health")
    AgendaKind.DOCUMENT -> Look.of("family")
    AgendaKind.OUTSIDE -> Look.of("calendar")
    AgendaKind.EVENT -> entry.who.singleOrNull()?.let { personTones(it) } ?: Look.of("calendar")
}

private fun entryIcon(entry: AgendaEntry): ImageVector? = when (entry.kind) {
    AgendaKind.TASK -> Icons.Filled.TaskAlt
    AgendaKind.MAINTENANCE -> Icons.Filled.Build
    AgendaKind.BIRTHDAY -> Icons.Filled.Cake
    AgendaKind.DOCUMENT -> Icons.Filled.Description
    AgendaKind.OUTSIDE -> outsideIcon(entry.icon)
    AgendaKind.EVENT, AgendaKind.MEDICATION -> null
}

/** What was tapped in a calendar, shown in a sheet over it. */
class Opened(val entry: AgendaEntry)

@Composable
fun OpenedSheet(scope: Scope, opened: Opened?, onDismiss: () -> Unit) {
    val entry = opened?.entry ?: return
    when (entry.kind) {
        AgendaKind.EVENT -> EventSheet(scope, entry.id, entry.seriesDay, onDismiss)
        AgendaKind.TASK -> TaskSheet(scope, entry.id, onDismiss)
        AgendaKind.BIRTHDAY -> LaunchedEffect(entry) {
            onDismiss()
            scope.nav.open("calendar_birthdays")
        }
        AgendaKind.DOCUMENT -> LaunchedEffect(entry) {
            onDismiss()
            scope.nav.open("family_documents")
        }
        AgendaKind.MAINTENANCE -> LaunchedEffect(entry) {
            onDismiss()
            scope.nav.open("home_maintenance")
        }
        AgendaKind.MEDICATION -> LaunchedEffect(entry) {
            onDismiss()
            scope.nav.open("health_illness")
        }
        AgendaKind.OUTSIDE -> Sheet(entry.title, onDismiss) {
            Text("${longDay(LocalDate.parse(entry.firstDay))}\n${whenText(entry)}", style = MaterialTheme.typography.bodyLarge)
            if (entry.place.isNotEmpty()) Text(entry.place, style = MaterialTheme.typography.bodyLarge)
            People(scope, entry.who, size = 36.dp)
            Pill(stringResource(R.string.calendar_outside_from, entry.source), icon = outsideIcon(entry.icon))
        }
    }
}

/** When an entry is, in words. */
@Composable
fun whenText(entry: AgendaEntry): String {
    val starts = entry.starts
    val ends = entry.ends
    return when {
        entry.kind == AgendaKind.BIRTHDAY -> entry.age?.let { stringResource(R.string.calendar_turns, it.toString()) } ?: stringResource(R.string.calendar_birthday)
        entry.kind == AgendaKind.DOCUMENT -> stringResource(R.string.folks_runs_out)
        entry.kind == AgendaKind.MAINTENANCE -> stringResource(R.string.home_maintenance_kind)
        starts != null && ends != null -> "${timeText(starts)} – ${timeText(ends)}"
        starts != null -> timeText(starts)
        ends != null -> stringResource(R.string.calendar_until, timeText(ends))
        entry.firstDay != entry.lastDay -> "${dayText(entry.firstDay)} – ${dayText(entry.lastDay)}"
        entry.kind == AgendaKind.TASK -> stringResource(R.string.calendar_task)
        else -> stringResource(R.string.calendar_all_day)
    }
}

/** An entry as a card in its own colour, for every list of entries. */
@Composable
fun EntryCard(scope: Scope, entry: AgendaEntry, modifier: Modifier = Modifier, onOpen: () -> Unit) {
    val tones = entryTones(entry)
    val past = !entry.allDay && entry.endMs < System.currentTimeMillis() || entry.done
    Row(
        modifier
            .fillMaxWidth()
            .clip(RoundedCornerShape(16.dp))
            .background(if (past) Look.tones.surface else tones.soft)
            .clickable(role = Role.Button, onClick = onOpen)
            .height(IntrinsicSize.Min)
            .heightIn(min = 58.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Box(Modifier.width(6.dp).fillMaxHeight().background(tones.accent))
        Column(Modifier.weight(1f).padding(horizontal = Space.m, vertical = 10.dp)) {
            Row(verticalAlignment = Alignment.CenterVertically) {
                entryIcon(entry)?.let { Icon(it, contentDescription = null, tint = if (past) Look.tones.inkSoft else tones.onSoft, modifier = Modifier.padding(end = 6.dp).size(17.dp)) }
                Text(
                    entry.title,
                    style = MaterialTheme.typography.titleMedium,
                    color = if (past) Look.tones.inkSoft else tones.onSoft,
                    textDecoration = if (entry.done) TextDecoration.LineThrough else null,
                    maxLines = 2,
                    overflow = TextOverflow.Ellipsis,
                )
            }
            Text(
                listOf(whenText(entry), entry.place).filter { it.isNotEmpty() }.joinToString(" · "),
                style = MaterialTheme.typography.bodyMedium,
                color = if (past) Look.tones.inkSoft else tones.onSoft,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
            )
        }
        People(scope, entry.who, Modifier.padding(end = Space.m))
    }
}

/** The next weeks, day by day. */
@Composable
fun Agenda(scope: Scope) {
    val start = LocalDate.now()
    val days = scope.agenda(start, start.plusDays(90))
    var opened by remember { mutableStateOf<Opened?>(null) }
    val months = DateTimeFormatter.ofPattern("LLLL y")
    Page(stringResource(R.string.nav_calendar_agenda), subtitle = longDay(start), actions = { TasksButton(scope) }) {
        days ?: return@Page
        if (days.isEmpty()) {
            item(key = "empty") {
                Empty(
                    Icons.Outlined.CalendarMonth,
                    stringResource(R.string.calendar_none_title),
                    stringResource(R.string.calendar_none),
                    action = stringResource(R.string.calendar_new).takeIf { scope.canEdit },
                    onAction = { scope.nav.adding = "event" },
                )
            }
        }
        var month = YearMonth.from(start)
        for (day in days) {
            val date = LocalDate.parse(day.day)
            if (YearMonth.from(date) != month) {
                month = YearMonth.from(date)
                section(date.format(months), key = "month$month")
            }
            item(key = day.day) {
                Row(Modifier.padding(bottom = Space.l)) {
                    DayMark(date, Modifier.width(56.dp))
                    Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(6.dp)) {
                        for (entry in day.entries) EntryCard(scope, entry) { opened = Opened(entry) }
                    }
                }
            }
        }
    }
    OpenedSheet(scope, opened) { opened = null }
}

@Composable
private fun DayMark(date: LocalDate, modifier: Modifier = Modifier) {
    val now = date == LocalDate.now()
    val tones = Look.tones
    Column(modifier.padding(end = Space.m), horizontalAlignment = Alignment.CenterHorizontally) {
        Text(weekdayText(date.dayOfWeek.value), style = MaterialTheme.typography.labelMedium, color = if (now) tones.accent else tones.inkSoft)
        Box(
            Modifier.padding(top = 2.dp).size(42.dp).clip(CircleShape).background(if (now) tones.accent else tones.wash),
            contentAlignment = Alignment.Center,
        ) {
            Text(
                date.dayOfMonth.toString(),
                fontFamily = TitleFace,
                style = MaterialTheme.typography.titleLarge,
                color = if (now) tones.onAccent else tones.ink,
            )
        }
    }
}

private const val PAGES = 4000
private const val NOW = PAGES / 2

/** A month as a grid of days, and below it what is on the chosen one. */
@Composable
fun Month(scope: Scope) {
    val thisMonth = remember { YearMonth.now() }
    val pager = rememberPagerState(NOW) { PAGES }
    var chosen by rememberSaveable { mutableStateOf(today()) }
    var opened by remember { mutableStateOf<Opened?>(null) }
    val month = thisMonth.plusMonths((pager.currentPage - NOW).toLong())
    val coroutines = rememberCoroutineScope()
    ForNew(scope, chosen)
    LaunchedEffect(month) {
        // Turning the page chooses a day on it: today, or the first.
        if (YearMonth.from(LocalDate.parse(chosen)) != month) chosen = (if (month == thisMonth) LocalDate.now() else month.atDay(1)).toString()
    }
    val first = month.atDay(1).minusDays((month.atDay(1).dayOfWeek.value - 1).toLong())
    val days = scope.agenda(first, first.plusDays(41))
    val shown = days?.firstOrNull { it.day == chosen }?.entries.orEmpty()
    Page(
        month.format(DateTimeFormatter.ofPattern(if (month.year == thisMonth.year) "LLLL" else "LLLL y")).replaceFirstChar { it.titlecase() },
        actions = {
            if (pager.currentPage != NOW || chosen != today()) {
                RoundButton(Icons.Filled.Today, stringResource(R.string.calendar_today), {
                    chosen = today()
                    coroutines.launch { pager.animateScrollToPage(NOW) }
                })
            }
            TasksButton(scope)
        },
    ) {
        item(key = "grid") {
            Column {
                Row(Modifier.fillMaxWidth().padding(bottom = 4.dp)) {
                    for (day in 1..7) {
                        Text(
                            weekdayText(day).take(2),
                            style = MaterialTheme.typography.labelMedium,
                            color = Look.tones.inkSoft,
                            textAlign = androidx.compose.ui.text.style.TextAlign.Center,
                            modifier = Modifier.weight(1f),
                        )
                    }
                }
                HorizontalPager(pager, beyondViewportPageCount = 0) { page ->
                    val each = thisMonth.plusMonths((page - NOW).toLong())
                    MonthGrid(scope, each, chosen) { chosen = it }
                }
            }
        }
        item(key = "chosen") {
            Text(
                longDay(LocalDate.parse(chosen)),
                style = MaterialTheme.typography.titleLarge,
                modifier = Modifier.fillMaxWidth().padding(top = Space.l, bottom = Space.m),
            )
        }
        if (days != null && shown.isEmpty()) {
            item(key = "none") {
                Text(stringResource(R.string.calendar_nothing), style = MaterialTheme.typography.bodyLarge, color = Look.tones.inkSoft, modifier = Modifier.fillMaxWidth())
            }
        }
        for (entry in shown) {
            item(key = "${entry.kind}${entry.id}${entry.seriesDay}") { EntryCard(scope, entry, Modifier.padding(bottom = 6.dp)) { opened = Opened(entry) } }
        }
    }
    OpenedSheet(scope, opened) { opened = null }
}

/** New makes an event on [day] (and at [time]) while this is on screen. */
@Composable
private fun ForNew(scope: Scope, day: String, time: String? = null) {
    DisposableEffect(day, time) {
        scope.nav.day = day
        scope.nav.time = time
        onDispose {
            scope.nav.day = null
            scope.nav.time = null
        }
    }
}

@Composable
private fun MonthGrid(scope: Scope, month: YearMonth, chosen: String, onChoose: (String) -> Unit) {
    val first = month.atDay(1).minusDays((month.atDay(1).dayOfWeek.value - 1).toLong())
    val byDay = scope.agenda(first, first.plusDays(41))?.associate { it.day to it.entries }.orEmpty()
    val now = LocalDate.now()
    Column {
        for (week in 0 until 6) {
            Row(Modifier.fillMaxWidth()) {
                for (weekday in 0 until 7) {
                    val date = first.plusDays((week * 7 + weekday).toLong())
                    val entries = byDay[date.toString()].orEmpty()
                    val isChosen = date.toString() == chosen
                    val inMonth = YearMonth.from(date) == month
                    val words = "${longDay(date)}, " + pluralStringResource(R.plurals.calendar_entries, entries.size, entries.size.toString())
                    Column(
                        Modifier
                            .weight(1f)
                            .aspectRatio(0.88f)
                            .padding(1.5.dp)
                            .clip(RoundedCornerShape(13.dp))
                            .background(if (isChosen) Look.tones.soft else if (inMonth) Look.tones.surface else Look.tones.wash)
                            .clickable(role = Role.Button) { onChoose(date.toString()) }
                            .semantics { contentDescription = words }
                            .padding(top = 4.dp),
                        horizontalAlignment = Alignment.CenterHorizontally,
                    ) {
                        Box(
                            Modifier.size(25.dp).clip(CircleShape).background(if (date == now) Look.tones.accent else androidx.compose.ui.graphics.Color.Transparent),
                            contentAlignment = Alignment.Center,
                        ) {
                            Text(
                                date.dayOfMonth.toString(),
                                style = MaterialTheme.typography.labelLarge,
                                fontSize = 14.sp,
                                color = when {
                                    date == now -> Look.tones.onAccent
                                    isChosen -> Look.tones.onSoft
                                    inMonth -> Look.tones.ink
                                    else -> Look.tones.inkSoft.copy(alpha = 0.6f)
                                },
                            )
                        }
                        Column(Modifier.padding(horizontal = 5.dp, vertical = 3.dp), verticalArrangement = Arrangement.spacedBy(2.dp)) {
                            for (entry in entries.take(3)) {
                                Box(Modifier.fillMaxWidth().height(4.dp).clip(CircleShape).background(entryTones(entry).accent.copy(alpha = if (inMonth) 1f else 0.4f)))
                            }
                        }
                    }
                }
            }
        }
    }
}

private val HOUR = 54.dp

/** An entry of one day with the part of the day's width it gets. */
private class Slot(val entry: AgendaEntry, val from: Int, val to: Int, var lane: Int = 0, var lanes: Int = 1)

private fun minutes(time: String): Int = LocalTime.parse(time).let { it.hour * 60 + it.minute }

/** Puts entries that overlap side by side. */
private fun lanes(entries: List<AgendaEntry>): List<Slot> {
    val slots = entries.filter { !it.allDay && (it.starts != null || it.ends != null) }.map { entry ->
        val from = entry.starts?.let(::minutes) ?: 0
        val to = entry.ends?.let(::minutes) ?: if (entry.kind == AgendaKind.TASK) from + 30 else 24 * 60
        Slot(entry, from, maxOf(to, from + 30).coerceAtMost(24 * 60))
    }.sortedWith(compareBy({ it.from }, { -it.to }))
    var cluster = mutableListOf<Slot>()
    var end = -1
    fun close() {
        val count = (cluster.maxOfOrNull { it.lane } ?: 0) + 1
        cluster.forEach { it.lanes = count }
        cluster = mutableListOf()
    }
    for (slot in slots) {
        if (slot.from >= end) close()
        val busy = cluster.filter { it.to > slot.from }.map { it.lane }.toSet()
        slot.lane = generateSequence(0) { it + 1 }.first { it !in busy }
        cluster += slot
        end = maxOf(end, slot.to)
    }
    close()
    return slots
}

/** A week by the hour. A tap on free time makes an event there. */
@Composable
fun Week(scope: Scope) {
    val monday = remember { LocalDate.now().let { it.minusDays((it.dayOfWeek.value - 1).toLong()) } }
    val pager = rememberPagerState(NOW) { PAGES }
    val coroutines = rememberCoroutineScope()
    val first = monday.plusWeeks((pager.currentPage - NOW).toLong())
    val last = first.plusDays(6)
    val hours = rememberScrollState()
    val density = LocalDensity.current
    LaunchedEffect(Unit) { hours.scrollTo(with(density) { (HOUR * 7).roundToPx() }) }
    var opened by remember { mutableStateOf<Opened?>(null) }
    val short = DateTimeFormatter.ofPattern(android.text.format.DateFormat.getBestDateTimePattern(Locale.getDefault(), "dMMM"))
    ForNew(scope, if (LocalDate.now() in first..last) today() else first.toString())
    Column(Modifier.fillMaxSize().statusBarsPadding()) {
        PageTitle(
            stringResource(R.string.calendar_week_number, first.get(IsoFields.WEEK_OF_WEEK_BASED_YEAR).toString()),
            "${first.format(short)} – ${last.format(short)}",
            Modifier.padding(start = Space.page, end = Space.page, top = Space.xl),
        ) {
            if (pager.currentPage != NOW) {
                RoundButton(Icons.Filled.Today, stringResource(R.string.calendar_today), { coroutines.launch { pager.animateScrollToPage(NOW) } })
            }
            TasksButton(scope)
        }
        HorizontalPager(pager, Modifier.weight(1f)) { page ->
            val start = monday.plusWeeks((page - NOW).toLong())
            val byDay = scope.agenda(start, start.plusDays(6))?.associate { it.day to it.entries }.orEmpty()
            Column(Modifier.fillMaxSize()) {
                Row(Modifier.fillMaxWidth().padding(end = Space.s)) {
                    Box(Modifier.width(44.dp))
                    for (i in 0 until 7) {
                        val date = start.plusDays(i.toLong())
                        Column(Modifier.weight(1f), horizontalAlignment = Alignment.CenterHorizontally) {
                            DayHead(date)
                            for (entry in byDay[date.toString()].orEmpty().filter { it.allDay || (it.starts == null && it.ends == null) }.take(3)) {
                                val tones = entryTones(entry)
                                Text(
                                    entry.title,
                                    fontSize = 10.sp, lineHeight = 13.sp, maxLines = 1, overflow = TextOverflow.Clip, softWrap = false,
                                    color = tones.onSoft,
                                    modifier = Modifier.fillMaxWidth().padding(horizontal = 1.dp, vertical = 1.dp).clip(RoundedCornerShape(5.dp)).background(tones.soft)
                                        .clickable { opened = Opened(entry) }.padding(horizontal = 3.dp, vertical = 2.dp),
                                )
                            }
                        }
                    }
                }
                val line = Look.tones.line
                Row(Modifier.weight(1f).padding(top = Space.xs, end = Space.s).verticalScroll(hours)) {
                    Column(Modifier.width(44.dp)) {
                        for (hour in 0 until 24) {
                            Box(Modifier.height(HOUR).fillMaxWidth(), contentAlignment = Alignment.TopCenter) {
                                if (hour > 0) {
                                    Text(hour.toString(), style = MaterialTheme.typography.labelSmall, color = Look.tones.inkSoft, modifier = Modifier.offset(y = (-7).dp))
                                }
                            }
                        }
                    }
                    for (i in 0 until 7) {
                        val date = start.plusDays(i.toLong())
                        DayColumn(scope, date, byDay[date.toString()].orEmpty(), line, Modifier.weight(1f)) { opened = Opened(it) }
                    }
                }
            }
        }
    }
    OpenedSheet(scope, opened) { opened = null }
}

@Composable
private fun DayHead(date: LocalDate) {
    val now = date == LocalDate.now()
    Text(weekdayText(date.dayOfWeek.value).take(2), style = MaterialTheme.typography.labelMedium, color = if (now) Look.tones.accent else Look.tones.inkSoft)
    Box(
        Modifier.padding(vertical = 3.dp).size(32.dp).clip(CircleShape).background(if (now) Look.tones.accent else Look.tones.wash),
        contentAlignment = Alignment.Center,
    ) { Text(date.dayOfMonth.toString(), style = MaterialTheme.typography.titleMedium, color = if (now) Look.tones.onAccent else Look.tones.ink) }
}

@Composable
private fun DayColumn(
    scope: Scope,
    date: LocalDate,
    entries: List<AgendaEntry>,
    line: androidx.compose.ui.graphics.Color,
    modifier: Modifier,
    onOpen: (AgendaEntry) -> Unit,
) {
    val slots = remember(entries) { lanes(entries) }
    val now = Look.states.alarm.text
    BoxWithConstraints(
        modifier
            .height(HOUR * 24 + BelowLists)
            .drawBehind {
                for (hour in 0..24) {
                    val y = hour * HOUR.toPx()
                    drawLine(line, Offset(0f, y), Offset(size.width, y), 1f)
                }
                drawLine(line, Offset(0f, 0f), Offset(0f, 24 * HOUR.toPx()), 1f)
            }
            .pointerInput(date) {
                detectTapGestures { tap ->
                    if (!scope.canEdit) return@detectTapGestures
                    // The half hour that was touched.
                    val half = (tap.y / HOUR.toPx() * 2).toInt().coerceIn(0, 47)
                    scope.nav.day = date.toString()
                    scope.nav.time = "%02d:%02d".format(half / 2, half % 2 * 30)
                    scope.nav.adding = "event"
                }
            },
    ) {
        for (slot in slots) {
            val tones = entryTones(slot.entry)
            val wide = maxWidth / slot.lanes
            Column(
                Modifier
                    .offset(x = wide * slot.lane, y = HOUR * (slot.from / 60f))
                    .size(width = wide, height = HOUR * ((slot.to - slot.from) / 60f))
                    .padding(1.dp)
                    .clip(RoundedCornerShape(7.dp))
                    .background(tones.soft)
                    .border(1.dp, tones.accent.copy(alpha = 0.5f), RoundedCornerShape(7.dp))
                    .clickable { onOpen(slot.entry) }
                    .padding(horizontal = 3.dp, vertical = 2.dp),
            ) {
                Text(
                    slot.entry.title,
                    style = MaterialTheme.typography.labelSmall.copy(
                        fontSize = 11.sp, lineHeight = 13.sp,
                        hyphens = androidx.compose.ui.text.style.Hyphens.Auto,
                        lineBreak = androidx.compose.ui.text.style.LineBreak.Paragraph,
                    ),
                    color = tones.onSoft,
                    // Side by side there is room for a few letters: the start of the
                    // word says more than its syllables below each other.
                    maxLines = if (wide < 36.dp) 1 else Int.MAX_VALUE,
                    softWrap = wide >= 36.dp,
                    overflow = if (wide < 36.dp) TextOverflow.Clip else TextOverflow.Ellipsis,
                )
            }
        }
        if (date == LocalDate.now()) {
            val at = LocalTime.now().let { it.hour + it.minute / 60f }
            Row(Modifier.offset(y = HOUR * at - 4.dp), verticalAlignment = Alignment.CenterVertically) {
                Box(Modifier.size(8.dp).clip(CircleShape).background(now))
                Box(Modifier.fillMaxWidth().height(2.dp).background(now))
            }
        }
    }
}
