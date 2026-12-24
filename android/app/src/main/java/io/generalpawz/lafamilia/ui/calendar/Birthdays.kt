package io.generalpawz.lafamilia.ui.calendar

import android.content.Intent
import android.net.Uri
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.text.selection.SelectionContainer
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.Add
import androidx.compose.material.icons.filled.Cake
import androidx.compose.material.icons.filled.EventAvailable
import androidx.compose.material.icons.filled.RssFeed
import androidx.compose.material.icons.filled.Share
import androidx.compose.material.icons.outlined.Cake
import androidx.compose.material.icons.outlined.RssFeed
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.pluralStringResource
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.input.KeyboardType
import io.generalpawz.lafamilia.R
import io.generalpawz.lafamilia.core.BirthdayInfo
import io.generalpawz.lafamilia.core.FeedInfo
import io.generalpawz.lafamilia.core.OutsideInfo
import io.generalpawz.lafamilia.today
import io.generalpawz.lafamilia.ui.Scope
import io.generalpawz.lafamilia.ui.WhoPicker
import io.generalpawz.lafamilia.ui.dayText
import io.generalpawz.lafamilia.ui.family.CodePicture
import io.generalpawz.lafamilia.ui.firstName
import io.generalpawz.lafamilia.ui.kit.Avatar
import io.generalpawz.lafamilia.ui.kit.Badge
import io.generalpawz.lafamilia.ui.kit.Choice
import io.generalpawz.lafamilia.ui.kit.Choices
import io.generalpawz.lafamilia.ui.kit.Empty
import io.generalpawz.lafamilia.ui.kit.Field
import io.generalpawz.lafamilia.ui.kit.ListRow
import io.generalpawz.lafamilia.ui.kit.Look
import io.generalpawz.lafamilia.ui.kit.MainButton
import io.generalpawz.lafamilia.ui.kit.Mood
import io.generalpawz.lafamilia.ui.kit.Page
import io.generalpawz.lafamilia.ui.kit.Pill
import io.generalpawz.lafamilia.ui.kit.QuietButton
import io.generalpawz.lafamilia.ui.kit.Sheet
import io.generalpawz.lafamilia.ui.kit.SideButton
import io.generalpawz.lafamilia.ui.kit.Space
import io.generalpawz.lafamilia.ui.kit.SwitchLine
import io.generalpawz.lafamilia.ui.kit.group
import io.generalpawz.lafamilia.ui.kit.section
import io.generalpawz.lafamilia.ui.loaded
import io.generalpawz.lafamilia.ui.member
import java.time.LocalDate
import java.time.format.TextStyle
import java.util.Locale
import kotlinx.coroutines.launch

/** Whose birthday is next. */
@Composable
fun Birthdays(scope: Scope) {
    val birthdays = scope.loaded { core, space -> core.birthdays(space, today()) }
    var editing by remember { mutableStateOf<BirthdayInfo?>(null) }
    Page(stringResource(R.string.nav_calendar_birthdays)) {
        birthdays ?: return@Page
        if (birthdays.isEmpty()) {
            item(key = "empty") {
                Empty(
                    Icons.Outlined.Cake,
                    stringResource(R.string.calendar_birthdays_none_title),
                    stringResource(R.string.calendar_birthdays_none),
                    action = stringResource(R.string.calendar_birthday_new).takeIf { scope.canEdit },
                    onAction = { scope.nav.adding = "birthday" },
                )
            }
        }
        group(birthdays, key = { it.id }) { each, shape ->
            val days = each.inDays.toInt()
            ListRow(
                each.name,
                supporting = listOfNotNull(dayText(each.next), each.turns?.let { stringResource(R.string.calendar_turns, it.toString()) }).joinToString(" · "),
                shape = shape,
                leading = {
                    val member = scope.member(each.person)
                    if (member != null) Avatar(member.name, member.personId) else Badge(Icons.Filled.Cake)
                },
                trailing = {
                    if (days == 0) {
                        Pill(stringResource(R.string.calendar_today), Mood.Accent, icon = Icons.Filled.Cake)
                    } else {
                        Pill(pluralStringResource(R.plurals.calendar_in_days, days, days.toString()), if (days <= 14) Mood.Warn else Mood.Quiet)
                    }
                },
                onClick = { editing = each }.takeIf { scope.canEdit },
            )
        }
    }
    editing?.let { BirthdaySheet(scope, it, above = null, onDismiss = { editing = null }) }
}

@Composable
fun BirthdaySheet(scope: Scope, birthday: BirthdayInfo?, above: (@Composable () -> Unit)?, onDismiss: () -> Unit) {
    val born = birthday?.born
    var name by rememberSaveable { mutableStateOf(birthday?.name.orEmpty()) }
    var person by rememberSaveable { mutableStateOf(birthday?.person) }
    var day by rememberSaveable { mutableStateOf(born?.takeLast(2)?.toIntOrNull()?.toString().orEmpty()) }
    var month by rememberSaveable { mutableIntStateOf(born?.dropLast(3)?.takeLast(2)?.toIntOrNull() ?: 0) }
    var year by rememberSaveable { mutableStateOf(born?.take(4)?.toIntOrNull()?.toString().orEmpty()) }
    // Without a year any leap day is fine.
    val date = runCatching { LocalDate.of(year.toIntOrNull() ?: 2000, month, day.toIntOrNull() ?: 0) }.getOrNull()
    val yearFits = year.isEmpty() || (year.length == 4 && date != null && !date.isAfter(LocalDate.now()))
    val deleted = stringResource(R.string.shell_deleted, birthday?.name.orEmpty())
    Sheet(
        birthday?.name ?: stringResource(R.string.calendar_birthday_new),
        onDismiss,
        save = stringResource(R.string.shell_save),
        canSave = name.isNotBlank() && date != null && yearFits,
        onSave = {
            onDismiss()
            val text = (if (year.isEmpty()) "-" else year) + "-%02d-%02d".format(month, day.toInt())
            scope.model.change(onDone = { if (birthday == null && scope.nav.section != "calendar_birthdays") scope.nav.open("calendar_birthdays") }) { core, space ->
                core.saveBirthday(space, birthday?.id, name, text, person)
            }
        },
        onDelete = birthday?.let {
            {
                onDismiss()
                scope.model.change(deleted) { core, space -> core.deleteBirthday(space, it.id) }
            }
        },
        above = above,
    ) {
        Field(name, { name = it }, stringResource(R.string.calendar_birthday_name), first = birthday == null)
        // Typed, not picked: nobody pages back forty years in a calendar.
        Row(horizontalArrangement = Arrangement.spacedBy(Space.m)) {
            Field(day, { day = it.filter(Char::isDigit).take(2) }, stringResource(R.string.calendar_birthday_day), Modifier.weight(1f), keyboard = KeyboardType.Number)
            Field(year, { year = it.filter(Char::isDigit).take(4) }, stringResource(R.string.calendar_birthday_year), Modifier.weight(1.4f), keyboard = KeyboardType.Number)
        }
        Choices(stringResource(R.string.calendar_birthday_month)) {
            for (each in 1..12) {
                Choice(java.time.Month.of(each).getDisplayName(TextStyle.SHORT_STANDALONE, Locale.getDefault()), month == each, { month = each })
            }
        }
        WhoPicker(
            scope, stringResource(R.string.calendar_birthday_person), listOfNotNull(person), stringResource(R.string.calendar_birthday_nobody),
            { person = it.firstOrNull(); if (name.isBlank()) name = scope.member(person)?.name.orEmpty() }, single = true,
        )
    }
}

/** Secret links with which mail and calendar apps subscribe to the household's calendar. */
@Composable
fun Feeds(scope: Scope) {
    var feeds by remember { mutableStateOf<List<FeedInfo>?>(null) }
    var turn by remember { mutableIntStateOf(0) }
    var made by remember { mutableStateOf<FeedInfo?>(null) }
    var making by remember { mutableStateOf(false) }
    val coroutines = rememberCoroutineScope()
    LaunchedEffect(turn) { feeds = scope.model.read { core, space -> core.calendarFeeds(space) } }
    val outside = scope.loaded { core, space -> core.outsideCalendars(space) }
    var following by remember { mutableStateOf<OutsideInfo?>(null) }
    var follow by remember { mutableStateOf(false) }
    val incoming = stringResource(R.string.calendar_outside)
    val outgoing = stringResource(R.string.calendar_feeds_out)
    Page(stringResource(R.string.nav_calendar_feeds)) {
        section(incoming)
        if (outside != null && outside.isEmpty()) {
            item(key = "outside-text") { Text(stringResource(R.string.calendar_outside_text), style = MaterialTheme.typography.bodyLarge, color = Look.tones.inkSoft, modifier = Modifier.padding(bottom = Space.s)) }
        }
        outsideCalendars(scope, outside.orEmpty()) { following = it }
        if (scope.canEdit) {
            item(key = "outside-new") { SideButton(stringResource(R.string.calendar_outside_new), { follow = true }, wide = true, icon = Icons.Filled.Add, modifier = Modifier.padding(top = Space.s)) }
        }
        section(outgoing)
        item(key = "out-text") {
            Text(
                stringResource(if (feeds.isNullOrEmpty()) R.string.calendar_feeds_none else R.string.calendar_feeds_text), style = MaterialTheme.typography.bodyLarge, color = Look.tones.inkSoft,
                modifier = Modifier.padding(bottom = Space.s),
            )
        }
        val shown = feeds ?: return@Page
        group(shown, key = { it.id }) { feed, shape ->
            ListRow(
                feed.name,
                supporting = listOfNotNull(
                    feed.person?.let { scope.firstName(it) } ?: stringResource(R.string.calendar_everybody),
                    stringResource(R.string.calendar_feed_with_tasks).takeIf { feed.tasks },
                ).joinToString(" · "),
                shape = shape,
                leading = { Badge(Icons.Filled.RssFeed) },
                trailing = {
                    QuietButton(stringResource(R.string.calendar_feed_end), {
                        coroutines.launch {
                            scope.model.read { core, space -> core.deleteCalendarFeed(space, feed.id) }
                            turn += 1
                        }
                    }, mood = Mood.Alarm)
                },
            )
        }
        if (scope.canEdit) {
            item(key = "new") { SideButton(stringResource(R.string.calendar_feed_new), { making = true }, wide = true, modifier = Modifier.padding(top = Space.m)) }
        }
    }
    if (making) {
        val everything = stringResource(R.string.calendar_feed_name, scope.household.name)
        var person by rememberSaveable { mutableStateOf<String?>(null) }
        var tasks by rememberSaveable { mutableStateOf(true) }
        var name by rememberSaveable { mutableStateOf(everything) }
        Sheet(
            stringResource(R.string.calendar_feed_new),
            onDismiss = { making = false },
            save = stringResource(R.string.calendar_feed_make),
            canSave = name.isNotBlank(),
            onSave = {
                making = false
                coroutines.launch {
                    made = scope.model.read { core, space -> core.createCalendarFeed(space, name, person, tasks) }
                    turn += 1
                }
            },
        ) {
            Field(name, { name = it.take(80) }, stringResource(R.string.calendar_feed_label))
            WhoPicker(scope, stringResource(R.string.calendar_who), listOfNotNull(person), stringResource(R.string.calendar_everybody), { person = it.firstOrNull() }, single = true)
            SwitchLine(stringResource(R.string.calendar_feed_tasks), tasks, { tasks = it })
        }
    }
    made?.let { feed -> FeedSheet(feed, onDismiss = { made = null }) }
    if (follow) OutsideSheet(scope, null, onDismiss = { follow = false })
    following?.let { OutsideSheet(scope, it, onDismiss = { following = null }) }
}

/** A new link, shown once: to open in a calendar app here, to send, or to scan with a computer's camera. */
@Composable
private fun FeedSheet(feed: FeedInfo, onDismiss: () -> Unit) {
    val context = LocalContext.current
    val url = feed.url ?: return
    Sheet(feed.name, onDismiss) {
        Text(stringResource(R.string.calendar_feed_once), style = MaterialTheme.typography.bodyLarge)
        Box(Modifier.fillMaxWidth(), contentAlignment = Alignment.Center) { CodePicture(url) }
        SelectionContainer { Text(url, style = MaterialTheme.typography.bodySmall, color = Look.tones.inkSoft) }
        MainButton(stringResource(R.string.calendar_feed_share), {
            val send = Intent(Intent.ACTION_SEND).setType("text/plain").putExtra(Intent.EXTRA_TEXT, url)
            context.startActivity(Intent.createChooser(send, feed.name))
        }, icon = Icons.Filled.Share)
        SideButton(stringResource(R.string.calendar_feed_open), {
            runCatching { context.startActivity(Intent(Intent.ACTION_VIEW, Uri.parse(url.replaceFirst("https://", "webcal://")))) }
        }, icon = Icons.Filled.EventAvailable, wide = true)
    }
}
