package io.generalpawz.lafamilia.ui.calendar

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.lazy.LazyListScope
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.BeachAccess
import androidx.compose.material.icons.filled.Church
import androidx.compose.material.icons.filled.ContentPaste
import androidx.compose.material.icons.filled.DeleteSweep
import androidx.compose.material.icons.filled.Event
import androidx.compose.material.icons.filled.School
import androidx.compose.material.icons.filled.SportsSoccer
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.pluralStringResource
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.input.KeyboardType
import io.generalpawz.lafamilia.R
import io.generalpawz.lafamilia.core.OutsideDraft
import io.generalpawz.lafamilia.core.OutsideInfo
import io.generalpawz.lafamilia.core.OutsidePreview
import io.generalpawz.lafamilia.core.OutsideProblem
import io.generalpawz.lafamilia.core.outsideIcons
import io.generalpawz.lafamilia.ui.Scope
import io.generalpawz.lafamilia.ui.SheetProblem
import io.generalpawz.lafamilia.ui.WhoPicker
import io.generalpawz.lafamilia.ui.dayText
import io.generalpawz.lafamilia.ui.kit.Badge
import io.generalpawz.lafamilia.ui.kit.Choice
import io.generalpawz.lafamilia.ui.kit.Choices
import io.generalpawz.lafamilia.ui.kit.Field
import io.generalpawz.lafamilia.ui.kit.ListRow
import io.generalpawz.lafamilia.ui.kit.Look
import io.generalpawz.lafamilia.ui.kit.MainButton
import io.generalpawz.lafamilia.ui.kit.Mood
import io.generalpawz.lafamilia.ui.kit.Pill
import io.generalpawz.lafamilia.ui.kit.Sheet
import io.generalpawz.lafamilia.ui.kit.Space
import io.generalpawz.lafamilia.ui.kit.SwitchLine
import io.generalpawz.lafamilia.ui.kit.group
import kotlinx.coroutines.launch

fun outsideIcon(id: String): ImageVector = when (id) {
    "waste" -> Icons.Filled.DeleteSweep
    "school" -> Icons.Filled.School
    "holidays" -> Icons.Filled.BeachAccess
    "sport" -> Icons.Filled.SportsSoccer
    "church" -> Icons.Filled.Church
    else -> Icons.Filled.Event
}

@Composable
private fun iconName(id: String): String = stringResource(
    when (id) {
        "waste" -> R.string.calendar_outside_waste
        "school" -> R.string.calendar_outside_school
        "holidays" -> R.string.calendar_outside_holidays
        "sport" -> R.string.calendar_outside_sport
        "church" -> R.string.calendar_outside_church
        else -> R.string.calendar_outside_other
    },
)

@Composable
private fun problemText(problem: OutsideProblem): String = when (problem) {
    OutsideProblem.Unreachable -> stringResource(R.string.calendar_outside_unreachable)
    OutsideProblem.NotACalendar -> stringResource(R.string.calendar_outside_no_calendar)
    OutsideProblem.TooLarge, OutsideProblem.TooManyEvents -> stringResource(R.string.calendar_outside_too_large)
    is OutsideProblem.Answered -> stringResource(R.string.calendar_outside_answered, problem.status.toString())
    OutsideProblem.Insecure, OutsideProblem.Refused, OutsideProblem.Redirects -> stringResource(R.string.calendar_outside_refused)
}

/** The calendars of others that the household follows. */
internal fun LazyListScope.outsideCalendars(scope: Scope, calendars: List<OutsideInfo>, onOpen: (OutsideInfo) -> Unit) = group(calendars, key = { it.id }) { each, shape ->
    val problem = each.problem
    ListRow(
        each.name,
        supporting = if (each.fetchedMs == null) null else pluralStringResource(R.plurals.calendar_entries, each.events.toInt(), each.events.toString()),
        shape = shape,
        quiet = each.hidden,
        leading = { Badge(outsideIcon(each.icon)) },
        below = when {
            // What was fetched before still shows; only a calendar without anything is worth an alarm.
            problem != null -> ({ Pill(problemText(problem), if (each.fetchedMs == null) Mood.Alarm else Mood.Warn, Modifier.padding(top = Space.s)) })
            each.hidden -> ({ Pill(stringResource(R.string.calendar_outside_hidden), modifier = Modifier.padding(top = Space.s)) })
            else -> null
        },
        onClick = { onOpen(each) }.takeIf { scope.canEdit },
    )
}

/** Minutes before that make sense for calendars like these; whole days count from 9 o'clock. */
private val Reminds = listOf(900u to R.string.calendar_outside_evening, 0u to R.string.calendar_outside_same_day)

/** Follows a calendar by its address: first a look at what is behind it, then a name, a picture, whom it concerns. */
@Composable
fun OutsideSheet(scope: Scope, calendar: OutsideInfo?, onDismiss: () -> Unit) {
    val context = LocalContext.current
    val coroutines = rememberCoroutineScope()
    var url by rememberSaveable { mutableStateOf(calendar?.url.orEmpty()) }
    var name by rememberSaveable { mutableStateOf(calendar?.name.orEmpty()) }
    var icon by rememberSaveable { mutableStateOf(calendar?.icon ?: "waste") }
    var who by remember { mutableStateOf(calendar?.who.orEmpty()) }
    var remind by remember { mutableStateOf(calendar?.remind ?: emptyList()) }
    var hidden by rememberSaveable { mutableStateOf(calendar?.hidden ?: false) }
    var preview by remember { mutableStateOf<OutsidePreview?>(null) }
    var looking by remember { mutableStateOf(false) }
    val known = calendar != null && url == calendar.url
    val deleted = stringResource(R.string.shell_deleted, calendar?.name.orEmpty())
    fun look() {
        looking = true
        coroutines.launch {
            preview = scope.model.read { core, _ -> core.previewOutsideCalendar(url.trim()) }?.also { if (name.isBlank()) name = it.name }
            looking = false
        }
    }
    Sheet(
        calendar?.name ?: stringResource(R.string.calendar_outside_new),
        onDismiss,
        save = stringResource(R.string.shell_save).takeIf { known || preview != null },
        canSave = name.isNotBlank(),
        onSave = {
            onDismiss()
            val draft = OutsideDraft(calendar?.id.orEmpty(), name.trim(), url.trim(), icon, who, remind, hidden)
            scope.model.follow { core, space ->
                core.saveOutsideCalendar(space, draft)
                core.refreshOutsideCalendars(space, true)
            }
        },
        onDelete = calendar?.let {
            {
                onDismiss()
                scope.model.change(deleted) { core, space -> core.deleteOutsideCalendar(space, it.id) }
            }
        },
    ) {
        SheetProblem(scope)
        Field(
            url,
            {
                url = it
                preview = null
            },
            stringResource(R.string.calendar_outside_address), keyboard = KeyboardType.Uri, first = calendar == null, onEnter = ::look,
            trailing = {
                IconButton(onClick = {
                    val clip = context.getSystemService(android.content.ClipboardManager::class.java).primaryClip
                    clip?.getItemAt(0)?.coerceToText(context)?.toString()?.trim()?.let {
                        url = it
                        look()
                    }
                }) { Icon(Icons.Filled.ContentPaste, contentDescription = stringResource(R.string.kitchen_paste)) }
            },
        )
        val seen = preview
        if (!known && seen == null) {
            Text(stringResource(R.string.calendar_outside_hint), style = MaterialTheme.typography.bodyMedium, color = Look.tones.inkSoft)
            if (looking) CircularProgressIndicator() else MainButton(stringResource(R.string.calendar_outside_look), ::look, enabled = url.isNotBlank())
            return@Sheet
        }
        if (seen != null) {
            Column(Modifier.fillMaxWidth(), verticalArrangement = Arrangement.spacedBy(Space.xs)) {
                Text(pluralStringResource(R.plurals.calendar_entries, seen.count.toInt(), seen.count.toString()), style = MaterialTheme.typography.titleSmall)
                for (entry in seen.next.take(4)) Text("${dayText(entry.firstDay)}: ${entry.title}", style = MaterialTheme.typography.bodyMedium, color = Look.tones.inkSoft, maxLines = 1)
            }
        }
        Field(name, { name = it.take(80) }, stringResource(R.string.calendar_outside_name))
        Choices(null) { for (each in remember { outsideIcons() }) Choice(iconName(each), icon == each, { icon = each }, icon = outsideIcon(each)) }
        Choices(stringResource(R.string.calendar_remind)) {
            for ((minutes, text) in Reminds) Choice(stringResource(text), minutes in remind, { remind = if (minutes in remind) remind - minutes else remind + minutes })
        }
        WhoPicker(scope, stringResource(R.string.calendar_who), who, stringResource(R.string.calendar_everybody), { who = it })
        if (calendar != null) SwitchLine(stringResource(R.string.calendar_outside_hide), hidden, { hidden = it })
        calendar?.simplified?.takeIf { it > 0u }?.let { Text(pluralStringResource(R.plurals.calendar_outside_simplified, it.toInt(), it.toString()), style = MaterialTheme.typography.bodySmall, color = Look.tones.inkSoft) }
    }
}
