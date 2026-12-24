package io.generalpawz.lafamilia.ui

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.Groups
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.material3.TimePicker
import androidx.compose.material3.TimePickerDialog
import androidx.compose.material3.rememberTimePickerState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.draw.clip
import androidx.compose.ui.res.pluralStringResource
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.toggleableState
import androidx.compose.ui.state.ToggleableState
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import io.generalpawz.lafamilia.R
import io.generalpawz.lafamilia.core.Core
import io.generalpawz.lafamilia.core.MemberInfo
import io.generalpawz.lafamilia.core.RepeatRule
import io.generalpawz.lafamilia.ui.kit.Avatar
import io.generalpawz.lafamilia.ui.kit.Choice
import io.generalpawz.lafamilia.ui.kit.Choices
import io.generalpawz.lafamilia.ui.kit.Look
import io.generalpawz.lafamilia.ui.kit.QuietButton
import io.generalpawz.lafamilia.ui.kit.Mood
import io.generalpawz.lafamilia.ui.kit.Space
import io.generalpawz.lafamilia.ui.kit.Stepper
import java.time.DayOfWeek
import java.time.LocalDate
import java.time.LocalTime
import java.time.format.DateTimeFormatter
import java.time.format.FormatStyle
import java.time.format.TextStyle
import java.util.Locale

/**
 * What a screen shows, asked of the core again whenever the household's
 * records or one of [keys] changed. `null` until the first answer.
 */
@Composable
fun <T> Scope.loaded(vararg keys: Any?, read: suspend (Core, String) -> T): T? {
    var value by remember { mutableStateOf<T?>(null) }
    LaunchedEffect(state.revision, *keys) { model.read(read)?.let { value = it } }
    return value
}

fun Scope.member(id: String?): MemberInfo? = household.members.firstOrNull { it.personId == id }

/** A member's first name; somebody who left has none any more. */
fun Scope.firstName(id: String?): String = member(id)?.name?.trim()?.substringBefore(' ').orEmpty()

/** A few people beside each other, overlapping. */
@Composable
fun People(scope: Scope, ids: List<String>, modifier: Modifier = Modifier, size: Dp = 30.dp) {
    val known = ids.mapNotNull { scope.member(it) }
    Row(modifier, horizontalArrangement = Arrangement.spacedBy((-8).dp)) {
        for (member in known.take(4)) {
            Avatar(member.name, member.personId, size = size, modifier = Modifier.border(2.dp, Look.tones.surface, CircleShape))
        }
    }
}

/** Chooses members by their faces. Nobody chosen means everybody: [everybody] says so. */
@Composable
fun WhoPicker(scope: Scope, label: String, chosen: List<String>, everybody: String?, onChange: (List<String>) -> Unit, single: Boolean = false) {
    Choices(label, line = true) {
        if (everybody != null) {
            Face(everybody, chosen.isEmpty(), { onChange(emptyList()) }) {
                Box(Modifier.size(52.dp).clip(CircleShape).background(Look.tones.soft), contentAlignment = Alignment.Center) {
                    Icon(Icons.Filled.Groups, contentDescription = null, tint = Look.tones.onSoft)
                }
            }
        }
        for (member in scope.household.members) {
            val on = member.personId in chosen
            Face(member.name.substringBefore(' '), on, {
                onChange(if (single) listOf(member.personId) else if (on) chosen - member.personId else chosen + member.personId)
            }) { Avatar(member.name, member.personId, size = 52.dp) }
        }
    }
}

@Composable
private fun Face(name: String, chosen: Boolean, onClick: () -> Unit, picture: @Composable () -> Unit) {
    Column(
        Modifier
            .clip(MaterialTheme.shapes.medium)
            .clickable(role = Role.Checkbox, onClick = onClick)
            .semantics { toggleableState = ToggleableState(chosen) }
            .padding(4.dp),
        horizontalAlignment = Alignment.CenterHorizontally,
        verticalArrangement = Arrangement.spacedBy(4.dp),
    ) {
        Box(
            Modifier.border(3.dp, if (chosen) Look.tones.accent else androidx.compose.ui.graphics.Color.Transparent, CircleShape).padding(5.dp)
                .alpha(if (chosen) 1f else 0.55f),
        ) { picture() }
        Text(
            name,
            style = MaterialTheme.typography.labelMedium,
            color = if (chosen) Look.tones.ink else Look.tones.inkSoft,
            maxLines = 1,
            overflow = TextOverflow.Ellipsis,
            modifier = Modifier.widthIn(max = 72.dp),
        )
    }
}

// Days and times in words

/** A day as people say it: today, tomorrow, a weekday within the week, else the date. */
@Composable
fun dayText(day: String): String {
    val date = LocalDate.parse(day)
    val away = date.toEpochDay() - LocalDate.now().toEpochDay()
    return when (away) {
        0L -> stringResource(R.string.calendar_today)
        1L -> stringResource(R.string.calendar_tomorrow)
        -1L -> stringResource(R.string.calendar_yesterday)
        in 2L..6L -> date.dayOfWeek.getDisplayName(TextStyle.FULL, Locale.getDefault())
        else -> shortDay(date)
    }
}

/** `Do., 7. Jan.`, with the year when it could be mistaken for another. */
fun shortDay(date: LocalDate): String {
    val near = kotlin.math.abs(date.toEpochDay() - LocalDate.now().toEpochDay()) < 180
    val pattern = if (near) "EdMMM" else "dMMMy"
    return date.format(DateTimeFormatter.ofPattern(android.text.format.DateFormat.getBestDateTimePattern(Locale.getDefault(), pattern)))
}

fun longDay(date: LocalDate): String = date.format(DateTimeFormatter.ofLocalizedDate(FormatStyle.FULL))

/** `15:30` or `3:30 PM`, as the phone's language has it. */
fun timeText(time: String): String = LocalTime.parse(time).format(DateTimeFormatter.ofLocalizedTime(FormatStyle.SHORT))

fun weekdayText(day: Int, style: TextStyle = TextStyle.SHORT): String =
    DayOfWeek.of(day).getDisplayName(style, Locale.getDefault())

@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun ClockPicker(time: String?, onDismiss: () -> Unit, onPick: (String) -> Unit) {
    val start = time?.let(LocalTime::parse) ?: LocalTime.of(LocalTime.now().hour, 0).plusHours(1)
    val picker = rememberTimePickerState(start.hour, start.minute, is24Hour = android.text.format.DateFormat.is24HourFormat(androidx.compose.ui.platform.LocalContext.current))
    TimePickerDialog(
        onDismissRequest = onDismiss,
        title = {},
        confirmButton = {
            QuietButton(stringResource(R.string.shell_done), {
                onPick("%02d:%02d".format(picker.hour, picker.minute))
                onDismiss()
            })
        },
        dismissButton = { QuietButton(stringResource(R.string.shell_cancel), onDismiss, mood = Mood.Quiet) },
    ) { TimePicker(picker) }
}

// Repeating

/** The kinds of repeating there are to choose from. */
private enum class Beat(val text: Int) {
    Never(R.string.calendar_repeat_never),
    Days(R.string.calendar_repeat_daily),
    Weeks(R.string.calendar_repeat_weekly),
    Months(R.string.calendar_repeat_monthly),
    Years(R.string.calendar_repeat_yearly),
    AfterDone(R.string.calendar_repeat_after),
}

private fun beatOf(rule: RepeatRule): Beat = when (rule) {
    RepeatRule.Never -> Beat.Never
    is RepeatRule.Days -> Beat.Days
    is RepeatRule.Weeks -> Beat.Weeks
    is RepeatRule.Months, is RepeatRule.MonthsWeekday -> Beat.Months
    is RepeatRule.Years -> Beat.Years
    is RepeatRule.AfterDone -> Beat.AfterDone
}

private fun everyOf(rule: RepeatRule): Int = when (rule) {
    RepeatRule.Never -> 1u
    is RepeatRule.Days -> rule.every
    is RepeatRule.Weeks -> rule.every
    is RepeatRule.Months -> rule.every
    is RepeatRule.MonthsWeekday -> rule.every
    is RepeatRule.Years -> rule.every
    is RepeatRule.AfterDone -> rule.days
}.toInt()

/** A rule in words, such as `alle 2 Wochen am Di. und Do.`; `null` for none. */
@Composable
fun repeatText(rule: RepeatRule): String? {
    val every = everyOf(rule)
    val text = every.toString()
    return when (rule) {
        RepeatRule.Never -> null
        is RepeatRule.Days -> pluralStringResource(R.plurals.calendar_every_days, every, text)
        is RepeatRule.Weeks -> {
            val base = pluralStringResource(R.plurals.calendar_every_weeks, every, text)
            val on = rule.on.map { it.toInt() }
            when {
                on.isEmpty() -> base
                every == 1 && on == listOf(1, 2, 3, 4, 5) -> stringResource(R.string.calendar_workdays)
                else -> "$base, " + on.joinToString(", ") { weekdayText(it) }
            }
        }
        is RepeatRule.Months -> pluralStringResource(R.plurals.calendar_every_months, every, text)
        is RepeatRule.MonthsWeekday -> pluralStringResource(R.plurals.calendar_every_months, every, text)
        is RepeatRule.Years -> pluralStringResource(R.plurals.calendar_every_years, every, text)
        is RepeatRule.AfterDone -> pluralStringResource(R.plurals.calendar_after_days, every, text)
    }
}

/** Chooses how something comes round again, starting on [day]. [afterDone]: tasks can count from when they were done. */
@Composable
fun RepeatPicker(rule: RepeatRule, day: LocalDate, afterDone: Boolean, onChange: (RepeatRule) -> Unit) {
    val beat = beatOf(rule)
    val every = everyOf(rule)
    fun rule(beat: Beat, every: Int): RepeatRule = every.coerceIn(1, 365).toUInt().let {
        when (beat) {
            Beat.Never -> RepeatRule.Never
            Beat.Days -> RepeatRule.Days(it)
            Beat.Weeks -> RepeatRule.Weeks(it, (rule as? RepeatRule.Weeks)?.on ?: byteArrayOf())
            Beat.Months -> if (rule is RepeatRule.MonthsWeekday) RepeatRule.MonthsWeekday(it) else RepeatRule.Months(it)
            Beat.Years -> RepeatRule.Years(it)
            Beat.AfterDone -> RepeatRule.AfterDone(it)
        }
    }
    Choices(stringResource(R.string.calendar_repeat)) {
        for (each in Beat.entries) {
            if (each == Beat.AfterDone && !afterDone) continue
            Choice(stringResource(each.text), beat == each, { onChange(rule(each, if (each == Beat.AfterDone) 7 else 1)) })
        }
    }
    if (beat == Beat.Never) return
    if (beat == Beat.Weeks) {
        val on = (rule as RepeatRule.Weeks).on.map { it.toInt() }.ifEmpty { listOf(day.dayOfWeek.value) }
        Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.SpaceBetween) {
            for (weekday in 1..7) {
                val chosen = weekday in on
                Box(
                    Modifier
                        .size(42.dp)
                        .clip(CircleShape)
                        .background(if (chosen) Look.tones.accent else Look.tones.raised)
                        .clickable(role = Role.Checkbox) {
                            val next = (if (chosen) on - weekday else on + weekday).sorted()
                            if (next.isNotEmpty()) onChange(RepeatRule.Weeks(rule.every, next.map { it.toByte() }.toByteArray()))
                        }
                        .semantics { toggleableState = ToggleableState(chosen) },
                    contentAlignment = Alignment.Center,
                ) {
                    Text(
                        weekdayText(weekday, TextStyle.SHORT_STANDALONE).take(2),
                        style = MaterialTheme.typography.labelLarge,
                        color = if (chosen) Look.tones.onAccent else Look.tones.ink,
                    )
                }
            }
        }
    }
    if (beat == Beat.Months) {
        Choices(null) {
            Choice(stringResource(R.string.calendar_monthly_day, day.dayOfMonth.toString()), rule is RepeatRule.Months, { onChange(RepeatRule.Months(every.toUInt())) })
            Choice(monthWeekday(day), rule is RepeatRule.MonthsWeekday, { onChange(RepeatRule.MonthsWeekday(every.toUInt())) })
        }
    }
    Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(Space.m)) {
        Text(repeatText(rule).orEmpty().replaceFirstChar { it.uppercase() }, style = MaterialTheme.typography.bodyLarge, modifier = Modifier.weight(1f))
        Stepper(
            every.toString(),
            less = stringResource(R.string.calendar_more_often),
            more = stringResource(R.string.calendar_less_often),
            onLess = { onChange(rule(beat, every - 1)) }.takeIf { every > 1 },
            onMore = { onChange(rule(beat, every + 1)) },
        )
    }
}

/** `am letzten Freitag`: the weekday of [day] counted within its month. */
@Composable
private fun monthWeekday(day: LocalDate): String {
    val number = (day.dayOfMonth - 1) / 7 + 1
    val count = stringResource(
        when (number) {
            1 -> R.string.calendar_first
            2 -> R.string.calendar_second
            3 -> R.string.calendar_third
            4 -> R.string.calendar_fourth
            else -> R.string.calendar_last
        },
    )
    return stringResource(R.string.calendar_monthly_weekday, count, day.dayOfWeek.getDisplayName(TextStyle.FULL, Locale.getDefault()))
}
