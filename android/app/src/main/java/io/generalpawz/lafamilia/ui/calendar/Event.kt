package io.generalpawz.lafamilia.ui.calendar

import android.content.Intent
import android.net.Uri
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.padding
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.Autorenew
import androidx.compose.material.icons.filled.Edit
import androidx.compose.material.icons.filled.Event
import androidx.compose.material.icons.filled.EventRepeat
import androidx.compose.material.icons.filled.Map
import androidx.compose.material.icons.filled.NotificationsActive
import androidx.compose.material.icons.filled.Place
import androidx.compose.material.icons.filled.Schedule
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
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.pluralStringResource
import androidx.compose.ui.res.stringResource
import io.generalpawz.lafamilia.R
import io.generalpawz.lafamilia.core.EventDraft
import io.generalpawz.lafamilia.core.EventInfo
import io.generalpawz.lafamilia.core.RepeatRule
import io.generalpawz.lafamilia.today
import io.generalpawz.lafamilia.ui.ClockPicker
import io.generalpawz.lafamilia.ui.People
import io.generalpawz.lafamilia.ui.RepeatPicker
import io.generalpawz.lafamilia.ui.Scope
import io.generalpawz.lafamilia.ui.WhoPicker
import io.generalpawz.lafamilia.ui.dayText
import io.generalpawz.lafamilia.ui.firstName
import io.generalpawz.lafamilia.ui.kit.Choice
import io.generalpawz.lafamilia.ui.kit.Choices
import io.generalpawz.lafamilia.ui.kit.Field
import io.generalpawz.lafamilia.ui.kit.Look
import io.generalpawz.lafamilia.ui.kit.Mood
import io.generalpawz.lafamilia.ui.kit.PickLine
import io.generalpawz.lafamilia.ui.kit.Pill
import io.generalpawz.lafamilia.ui.kit.RoundButton
import io.generalpawz.lafamilia.ui.kit.Sheet
import io.generalpawz.lafamilia.ui.kit.SideButton
import io.generalpawz.lafamilia.ui.kit.Space
import io.generalpawz.lafamilia.ui.kit.SwitchLine
import io.generalpawz.lafamilia.ui.loaded
import io.generalpawz.lafamilia.ui.longDay
import io.generalpawz.lafamilia.ui.repeatText
import io.generalpawz.lafamilia.ui.stock.DayPicker
import io.generalpawz.lafamilia.ui.tasks.quick
import io.generalpawz.lafamilia.ui.timeText
import java.time.LocalDate
import java.time.LocalDateTime
import java.time.LocalTime
import java.time.temporal.ChronoUnit

/** Which occurrences of a repeating event a change is for. */
private enum class Reach { One, Following, All }

/** How long before an event to remind, in minutes, for timed events and for whole days (counted from 9 o'clock). */
private val Before = listOf(0u, 10u, 30u, 60u, 1440u)
private val BeforeDay = listOf(0u, 1440u, 10080u)

@Composable
private fun remindText(minutes: UInt, allDay: Boolean): String = when {
    allDay && minutes == 0u -> stringResource(R.string.calendar_remind_that_day)
    allDay && minutes == 10080u -> stringResource(R.string.calendar_remind_week)
    minutes == 0u -> stringResource(R.string.calendar_remind_start)
    minutes == 1440u -> stringResource(R.string.calendar_remind_day)
    minutes % 60u == 0u -> pluralStringResource(R.plurals.calendar_remind_hours, (minutes / 60u).toInt(), (minutes / 60u).toString())
    else -> pluralStringResource(R.plurals.calendar_remind_minutes, minutes.toInt(), minutes.toString())
}

/** An event opened, at the occurrence on [seriesDay]. */
@OptIn(ExperimentalLayoutApi::class)
@Composable
fun EventSheet(scope: Scope, id: String, seriesDay: String, onDismiss: () -> Unit) {
    val event = scope.loaded(id) { core, space -> core.event(space, id) } ?: return
    val context = LocalContext.current
    val repeats = event.repeat != RepeatRule.Never
    var editing by remember { mutableStateOf<Reach?>(null) }
    var asking by remember { mutableStateOf<String?>(null) }
    val deleted = stringResource(R.string.shell_deleted, event.title)
    // The occurrence that was opened, not the first of the series.
    val shift = ChronoUnit.DAYS.between(LocalDate.parse(event.startDay), LocalDate.parse(seriesDay))
    val here = event.copy(
        startDay = seriesDay,
        endDay = LocalDate.parse(event.endDay).plusDays(shift).toString(),
    )
    editing?.let { reach ->
        EventEditor(scope, if (reach == Reach.All) event else here, reach.ordinal, seriesDay, above = null, onDismiss = onDismiss)
        return
    }
    fun delete(reach: Reach) {
        onDismiss()
        scope.model.change(deleted) { core, space ->
            when (reach) {
                Reach.One -> core.deleteOccurrence(space, id, seriesDay)
                Reach.Following -> core.deleteFollowing(space, id, seriesDay)
                Reach.All -> core.deleteEvent(space, id)
            }
        }
    }
    if (asking != null) {
        val deleting = asking == "delete"
        Sheet(stringResource(if (deleting) R.string.calendar_delete_which else R.string.calendar_change_which), onDismiss = { asking = null }) {
            for ((reach, text) in listOf(Reach.One to R.string.calendar_only_this, Reach.Following to R.string.calendar_this_following, Reach.All to R.string.calendar_all)) {
                SideButton(stringResource(text), {
                    asking = null
                    if (deleting) delete(reach) else editing = reach
                }, wide = true)
            }
        }
        return
    }
    Sheet(
        event.title,
        onDismiss,
        onDelete = { if (repeats) asking = "delete" else delete(Reach.All) }.takeIf { scope.canEdit },
        tool = if (scope.canEdit) {
            { RoundButton(Icons.Filled.Edit, stringResource(R.string.shell_edit), { if (repeats) asking = "edit" else editing = Reach.All }) }
        } else {
            null
        },
    ) {
        Text(longDay(LocalDate.parse(here.startDay)), style = MaterialTheme.typography.titleLarge)
        val times = when {
            here.startTime == null && here.startDay == here.endDay -> stringResource(R.string.calendar_all_day)
            here.startTime == null -> stringResource(R.string.calendar_until, longDay(LocalDate.parse(here.endDay)))
            here.startDay == here.endDay -> "${timeText(here.startTime!!)} – ${timeText(here.endTime!!)}"
            else -> "${timeText(here.startTime!!)} – ${dayText(here.endDay)}, ${timeText(here.endTime!!)}"
        }
        Text(times, style = MaterialTheme.typography.bodyLarge)
        FlowRow(horizontalArrangement = Arrangement.spacedBy(Space.s), verticalArrangement = Arrangement.spacedBy(Space.s)) {
            repeatText(event.repeat)?.let { Pill(it, icon = Icons.Filled.Autorenew) }
            for (each in event.remind) Pill(remindText(each, event.startTime == null), icon = Icons.Filled.NotificationsActive)
            if (event.zone != zone()) Pill(event.zone.substringAfterLast('/').replace('_', ' '), Mood.Warn, icon = Icons.Filled.Schedule)
        }
        if (event.who.isNotEmpty()) {
            Row(verticalAlignment = Alignment.CenterVertically) {
                People(scope, event.who)
                Text(event.who.joinToString(", ") { scope.firstName(it) }, style = MaterialTheme.typography.bodyLarge, modifier = Modifier.padding(start = Space.m))
            }
        }
        if (event.place.isNotEmpty()) {
            PickLine(Icons.Filled.Place, stringResource(R.string.calendar_place), event.place, {
                // Whatever map app the person has.
                runCatching { context.startActivity(Intent(Intent.ACTION_VIEW, Uri.parse("geo:0,0?q=" + Uri.encode(event.place)))) }
            })
        }
        if (event.note.isNotEmpty()) Text(event.note, style = MaterialTheme.typography.bodyLarge)
    }
}

/**
 * Makes an event, or changes one. A new one can be said in one line:
 * `Zahnarzt morgen 15:30`. [reach]: of a repeating event, the ordinal of
 * what is changed (this one, this and what follows, all).
 */
@Composable
fun EventEditor(scope: Scope, event: EventInfo?, reach: Int, seriesDay: String?, above: (@Composable () -> Unit)?, onDismiss: () -> Unit) {
    val changes = Reach.entries[reach]
    val givenDay = remember { if (event == null) scope.nav.day else null }
    val givenTime = remember { if (event == null) scope.nav.time else null }
    var title by rememberSaveable { mutableStateOf(event?.title.orEmpty()) }
    var place by rememberSaveable { mutableStateOf(event?.place.orEmpty()) }
    var note by rememberSaveable { mutableStateOf(event?.note.orEmpty()) }
    // Set by hand, or left to the line; the start as a whole.
    var setAllDay by remember { mutableStateOf(event?.let { it.startTime == null }) }
    var setStart by remember { mutableStateOf(event?.let { LocalDateTime.of(LocalDate.parse(it.startDay), it.startTime?.let(LocalTime::parse) ?: LocalTime.of(9, 0)) }) }
    var setEnd by remember { mutableStateOf(event?.let { LocalDateTime.of(LocalDate.parse(it.endDay), it.endTime?.let(LocalTime::parse) ?: LocalTime.of(10, 0)) }) }
    var setRepeat by remember { mutableStateOf(event?.repeat) }
    var setWho by remember { mutableStateOf(event?.who) }
    var until by remember { mutableStateOf(event?.until) }
    var remind by remember { mutableStateOf(event?.remind ?: listOf(30u)) }
    var picking by remember { mutableStateOf<String?>(null) }

    val read = remember(title) { if (event == null) quick(scope, title) else null }
    val time = read?.time ?: givenTime
    val allDay = setAllDay ?: (time == null && (read?.day != null))
    val start = setStart ?: LocalDateTime.of(
        LocalDate.parse(read?.day ?: givenDay ?: today()),
        time?.let(LocalTime::parse) ?: LocalTime.of(LocalTime.now().hour, 0).let { if (it.hour < 22) it.plusHours(1) else it },
    )
    val length = setEnd?.let { ChronoUnit.MINUTES.between(setStart ?: start, it) }
        ?: read?.endTime?.let { ChronoUnit.MINUTES.between(start.toLocalTime(), LocalTime.parse(it)).takeIf { m -> m > 0 } }
        ?: read?.minutes?.toLong()
        ?: 60L
    val end = setEnd ?: start.plusMinutes(length)
    val repeat = setRepeat ?: read?.repeat ?: RepeatRule.Never
    val who = setWho ?: read?.people ?: emptyList()
    val name = if (read != null && setStart == null) read.text else title
    val fits = if (allDay) !end.toLocalDate().isBefore(start.toLocalDate()) else !end.isBefore(start)

    /** Moving the start takes the end along. */
    fun moveStart(to: LocalDateTime) {
        val minutes = ChronoUnit.MINUTES.between(start, end)
        setStart = to
        setEnd = to.plusMinutes(minutes)
    }

    Sheet(
        stringResource(if (event == null) R.string.calendar_new else R.string.calendar_edit),
        onDismiss,
        save = stringResource(R.string.shell_save),
        canSave = name.isNotBlank() && fits,
        onSave = {
            onDismiss()
            fun clock(at: LocalDateTime) = "%02d:%02d".format(at.hour, at.minute).takeIf { !allDay }
            val draft = EventDraft(
                event?.id.orEmpty(), name.trim(), note, place,
                start.toLocalDate().toString(), clock(start), end.toLocalDate().toString(), clock(end),
                event?.zone ?: zone(), repeat, until.takeIf { repeat != RepeatRule.Never }, who, remind,
            )
            scope.model.change(onDone = {
                if (event == null && !scope.nav.section.startsWith("calendar_") && scope.nav.section != "today") scope.nav.open("calendar_agenda")
            }) { core, space ->
                when {
                    event == null || changes == Reach.All || seriesDay == null -> core.saveEvent(space, draft)
                    changes == Reach.One -> core.saveOccurrence(space, event.id, seriesDay, draft)
                    else -> core.saveFollowing(space, event.id, seriesDay, draft)
                }
            }
        },
        above = above,
    ) {
        Field(title, { title = it }, stringResource(R.string.calendar_title), first = event == null)
        if (event == null && title.isBlank()) {
            Text(stringResource(R.string.calendar_title_hint), style = MaterialTheme.typography.bodyMedium, color = Look.tones.inkSoft)
        }
        SwitchLine(stringResource(R.string.calendar_all_day), allDay, {
            setAllDay = it
            // A whole day is reminded of by days, not minutes.
            remind = if (it) listOf(1440u) else listOf(30u)
        })
        When(stringResource(R.string.calendar_starts), start, allDay, onDay = { picking = "startDay" }, onTime = { picking = "startTime" })
        When(stringResource(R.string.calendar_ends), end, allDay, onDay = { picking = "endDay" }, onTime = { picking = "endTime" })
        if (!fits) Text(stringResource(R.string.calendar_end_early), style = MaterialTheme.typography.bodyMedium, color = Look.states.alarm.text)
        WhoPicker(scope, stringResource(R.string.calendar_who), who, stringResource(R.string.calendar_everybody), { setWho = it })
        if (changes != Reach.One) {
            RepeatPicker(repeat, start.toLocalDate(), afterDone = false) { setRepeat = it }
            if (repeat != RepeatRule.Never) {
                PickLine(Icons.Filled.EventRepeat, stringResource(R.string.calendar_repeat_until), until?.let { dayText(it) }, { picking = "until" }, onClear = { until = null })
            }
        }
        Choices(stringResource(R.string.calendar_remind)) {
            for (each in (if (allDay) BeforeDay else Before)) {
                Choice(remindText(each, allDay), each in remind, { remind = if (each in remind) remind - each else (remind + each).sorted() })
            }
        }
        Field(place, { place = it.take(200) }, stringResource(R.string.calendar_place), leading = Icons.Filled.Map)
        Field(note, { note = it }, stringResource(R.string.calendar_note), lines = 2)
    }
    when (picking) {
        "startDay" -> DayPicker(start.toLocalDate().toString(), { picking = null }) { moveStart(LocalDateTime.of(LocalDate.parse(it), start.toLocalTime())) }
        "startTime" -> ClockPicker("%02d:%02d".format(start.hour, start.minute), { picking = null }) { moveStart(LocalDateTime.of(start.toLocalDate(), LocalTime.parse(it))) }
        "endDay" -> DayPicker(end.toLocalDate().toString(), { picking = null }) {
            setStart = start
            setEnd = LocalDateTime.of(LocalDate.parse(it), end.toLocalTime())
        }
        "endTime" -> ClockPicker("%02d:%02d".format(end.hour, end.minute), { picking = null }) {
            setStart = start
            val at = LocalDateTime.of(end.toLocalDate(), LocalTime.parse(it))
            // An end before the start on the same day means the next morning.
            setEnd = if (at.isBefore(start) && end.toLocalDate() == start.toLocalDate()) at.plusDays(1) else at
        }
        "until" -> DayPicker(until ?: start.toLocalDate().plusMonths(3).toString(), { picking = null }) { until = it }
    }
}

@Composable
private fun When(label: String, at: LocalDateTime, allDay: Boolean, onDay: () -> Unit, onTime: () -> Unit) {
    Row(horizontalArrangement = Arrangement.spacedBy(Space.s)) {
        PickLine(Icons.Filled.Event, label, dayText(at.toLocalDate().toString()), onDay, Modifier.weight(1.35f))
        if (!allDay) PickLine(Icons.Filled.Schedule, "", timeText("%02d:%02d".format(at.hour, at.minute)), onTime, Modifier.weight(1f))
    }
}
