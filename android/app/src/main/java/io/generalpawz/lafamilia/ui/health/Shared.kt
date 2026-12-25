package io.generalpawz.lafamilia.ui.health

import android.annotation.SuppressLint
import android.content.Context
import android.text.format.DateUtils
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.Event
import androidx.compose.material.icons.filled.Schedule
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.res.stringResource
import io.generalpawz.lafamilia.R
import io.generalpawz.lafamilia.core.HealthArea
import io.generalpawz.lafamilia.ui.ClockPicker
import io.generalpawz.lafamilia.ui.Scope
import io.generalpawz.lafamilia.ui.dayText
import io.generalpawz.lafamilia.ui.firstName
import io.generalpawz.lafamilia.ui.kit.Choice
import io.generalpawz.lafamilia.ui.kit.Choices
import io.generalpawz.lafamilia.ui.kit.PickLine
import io.generalpawz.lafamilia.ui.kit.Sheet
import io.generalpawz.lafamilia.ui.kit.Space
import io.generalpawz.lafamilia.ui.loaded
import io.generalpawz.lafamilia.ui.stock.DayPicker
import io.generalpawz.lafamilia.ui.timeText
import java.time.Instant
import java.time.LocalDate
import java.time.LocalDateTime
import java.time.LocalTime
import java.time.ZoneId

/** The text of an id the core keeps, such as a sport or a symptom. */
@SuppressLint("DiscouragedApi")
fun healthText(context: Context, group: String, id: String): String {
    val found = context.resources.getIdentifier("health_${group}_$id", "string", context.packageName)
    return if (found == 0) id else context.getString(found)
}

/** The time zone the phone is in. */
internal fun here(): String = ZoneId.systemDefault().id

internal fun momentOf(at: Long): LocalDateTime = Instant.ofEpochMilli(at).atZone(ZoneId.systemDefault()).toLocalDateTime()

internal fun millisOf(moment: LocalDateTime): Long = moment.atZone(ZoneId.systemDefault()).toInstant().toEpochMilli()

/** `heute, 15:30` */
@Composable
internal fun momentText(at: Long): String = momentOf(at).let { "${dayText(it.toLocalDate().toString())}, ${timeText("%02d:%02d".format(it.hour, it.minute))}" }

@Composable
internal fun minutesText(minutes: Int): String =
    if (minutes < 60) stringResource(R.string.health_minutes, minutes.toString())
    else stringResource(R.string.health_hours, (minutes / 60).toString(), "%02d".format(minutes % 60))

@Composable
internal fun agoText(at: Long): String =
    DateUtils.getRelativeTimeSpanString(at, System.currentTimeMillis(), DateUtils.MINUTE_IN_MILLIS, DateUtils.FORMAT_ABBREV_RELATIVE).toString()

/** A day and a time, each a tap away. */
@Composable
internal fun MomentLine(at: Long, onChange: (Long) -> Unit) {
    var picking by remember { mutableStateOf<String?>(null) }
    val moment = momentOf(at)
    val time = "%02d:%02d".format(moment.hour, moment.minute)
    // At large type the two do not fit beside each other: the day would be cut.
    val stacked = LocalDensity.current.fontScale > 1.3f
    val line: @Composable (Modifier) -> Unit = { modifier ->
        PickLine(Icons.Filled.Event, "", dayText(moment.toLocalDate().toString()), { picking = "day" }, modifier)
        PickLine(Icons.Filled.Schedule, "", timeText(time), { picking = "time" }, modifier)
    }
    if (stacked) Column(verticalArrangement = Arrangement.spacedBy(Space.s)) { line(Modifier) } else Row(horizontalArrangement = Arrangement.spacedBy(Space.m)) { line(Modifier.weight(1f)) }
    when (picking) {
        "day" -> DayPicker(moment.toLocalDate().toString(), { picking = null }) { day -> onChange(millisOf(LocalDate.parse(day).atTime(moment.toLocalTime()))) }
        "time" -> ClockPicker(time, { picking = null }) { picked -> onChange(millisOf(moment.toLocalDate().atTime(LocalTime.parse(picked)))) }
    }
}

/** Whose records a screen shows: one's own, a child's, or what somebody shares. */
class Whose(val id: String, val choose: @Composable () -> Unit)

@Composable
internal fun rememberWhose(scope: Scope, area: HealthArea): Whose {
    val me = scope.account.personId
    val chosen = scope.nav.whose ?: me
    val vaults = scope.loaded { core, _ -> core.healthVaults() }.orEmpty()
    val people = vaults.filter { it.problem == null && (it.area == area || (area == HealthArea.CYCLE && it.area == HealthArea.CYCLE_FORECAST)) }
        .map { it.personId }.distinct().sortedByDescending { it == me }
    val whose = if (chosen in people || people.isEmpty()) chosen else me
    return Whose(whose) {
        if (people.any { it != me }) {
            Choices(null, line = true) {
                for (each in people) Choice(if (each == me) stringResource(R.string.health_mine) else scope.firstName(each), whose == each, { scope.nav.whose = each })
            }
        }
    }
}

/**
 * A sheet for one health entry. What is deleted here cannot be brought back
 * by a tap, for nothing readable is kept of it: so it asks.
 */
@Composable
internal fun EntrySheet(
    title: String,
    onDismiss: () -> Unit,
    canSave: Boolean,
    onSave: () -> Unit,
    onDelete: (() -> Unit)?,
    above: (@Composable () -> Unit)? = null,
    content: @Composable androidx.compose.foundation.layout.ColumnScope.() -> Unit,
) {
    var asking by remember { mutableStateOf(false) }
    if (asking && onDelete != null) {
        Sheet(stringResource(R.string.health_delete_question), onDismiss = { asking = false }, save = stringResource(R.string.shell_delete), onSave = {
            onDismiss()
            onDelete()
        }) { Text(stringResource(R.string.health_delete_text), style = MaterialTheme.typography.bodyLarge) }
        return
    }
    Sheet(
        title, onDismiss, save = stringResource(R.string.shell_save), canSave = canSave,
        onSave = {
            onDismiss()
            onSave()
        },
        onDelete = onDelete?.let { { asking = true } }, above = above, content = content,
    )
}
