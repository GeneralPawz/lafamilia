package io.generalpawz.lafamilia.ui.home

import androidx.compose.foundation.Canvas
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.text.selection.SelectionContainer
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.outlined.MenuBook
import androidx.compose.material.icons.filled.Bolt
import androidx.compose.material.icons.filled.DeleteSweep
import androidx.compose.material.icons.filled.Edit
import androidx.compose.material.icons.filled.Emergency
import androidx.compose.material.icons.filled.Info
import androidx.compose.material.icons.filled.LocalFireDepartment
import androidx.compose.material.icons.filled.Thermostat
import androidx.compose.material.icons.filled.WaterDrop
import androidx.compose.material.icons.filled.Wifi
import androidx.compose.material.icons.outlined.Build
import androidx.compose.material.icons.outlined.Speed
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
import androidx.compose.ui.geometry.CornerRadius
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.pluralStringResource
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.unit.dp
import io.generalpawz.lafamilia.R
import io.generalpawz.lafamilia.core.MaintenanceInfo
import io.generalpawz.lafamilia.core.MaintenanceState
import io.generalpawz.lafamilia.core.ManualInfo
import io.generalpawz.lafamilia.core.MeterInfo
import io.generalpawz.lafamilia.core.manualTopics
import io.generalpawz.lafamilia.ui.Scope
import io.generalpawz.lafamilia.ui.family.CodePicture
import io.generalpawz.lafamilia.ui.kit.Badge
import io.generalpawz.lafamilia.ui.kit.Card
import io.generalpawz.lafamilia.ui.kit.CheckRing
import io.generalpawz.lafamilia.ui.kit.Choice
import io.generalpawz.lafamilia.ui.kit.Choices
import io.generalpawz.lafamilia.ui.kit.Empty
import io.generalpawz.lafamilia.ui.kit.Field
import io.generalpawz.lafamilia.ui.kit.ListRow
import io.generalpawz.lafamilia.ui.kit.Look
import io.generalpawz.lafamilia.ui.kit.Mood
import io.generalpawz.lafamilia.ui.kit.Page
import io.generalpawz.lafamilia.ui.kit.Pill
import io.generalpawz.lafamilia.ui.kit.QuietButton
import io.generalpawz.lafamilia.ui.kit.RoundButton
import io.generalpawz.lafamilia.ui.kit.Sheet
import io.generalpawz.lafamilia.ui.kit.SideButton
import io.generalpawz.lafamilia.ui.kit.Space
import io.generalpawz.lafamilia.ui.kit.group
import io.generalpawz.lafamilia.ui.kit.section
import java.text.DateFormat
import java.util.Date

@Composable
private fun dueText(job: MaintenanceInfo): String {
    val days = job.daysLeft
    return when {
        days == null -> stringResource(R.string.home_due_never)
        days == 0 -> stringResource(R.string.home_due_today)
        days < 0 -> pluralStringResource(R.plurals.home_due_overdue, -days, (-days).toString())
        else -> pluralStringResource(R.plurals.home_due_in, days, days.toString())
    }
}

/** What comes round again in the home, the most urgent first. The ring notes that it is done. */
@Composable
fun Maintenance(scope: Scope) {
    val jobs = scope.state.jobs
    var editing by rememberSaveable { mutableStateOf<String?>(null) }
    val headings = mapOf(
        MaintenanceState.DUE to stringResource(R.string.home_state_due),
        MaintenanceState.SOON to stringResource(R.string.home_state_soon),
        MaintenanceState.FINE to stringResource(R.string.home_state_fine),
    )
    Page(stringResource(R.string.nav_home_maintenance)) {
        if (jobs.isEmpty()) {
            item {
                Empty(
                    Icons.Outlined.Build,
                    stringResource(R.string.home_maintenance_empty_title),
                    stringResource(R.string.home_maintenance_empty),
                    action = stringResource(R.string.home_maintenance_add).takeIf { scope.canEdit },
                    onAction = { scope.nav.adding = "job" },
                )
            }
        }
        for ((state, group) in jobs.groupBy { it.state }) {
            section(headings.getValue(state))
            group(group, key = { it.id }) { job, shape ->
                val done = stringResource(R.string.home_done, job.name)
                ListRow(
                    job.name,
                    shape = shape,
                    leading = {
                        CheckRing(
                            done = false,
                            description = stringResource(R.string.home_mark_done),
                            onClick = { scope.model.change(done) { core, space -> core.maintenanceDone(space, job.id) } }.takeIf { scope.canEdit },
                        )
                    },
                    supporting = listOfNotNull(
                        pluralStringResource(R.plurals.home_every, job.everyDays.toInt(), job.everyDays.toString()),
                        job.roomName,
                    ).joinToString(" · "),
                    below = {
                        Pill(
                            dueText(job),
                            when (state) {
                                MaintenanceState.DUE -> Mood.Alarm
                                MaintenanceState.SOON -> Mood.Warn
                                MaintenanceState.FINE -> Mood.Quiet
                            },
                            Modifier.padding(top = 6.dp),
                        )
                    },
                    onClick = { editing = job.id },
                )
            }
        }
    }
    jobs.firstOrNull { it.id == editing }?.let { JobSheet(scope, it, above = null, onDismiss = { editing = null }) }
}

/** Days between, as people say them. */
private val Rhythms = listOf(7 to R.string.home_weekly, 30 to R.string.home_monthly, 90 to R.string.home_quarterly, 182 to R.string.home_half_yearly, 365 to R.string.home_yearly)

@Composable
fun JobSheet(scope: Scope, job: MaintenanceInfo?, above: (@Composable () -> Unit)?, onDismiss: () -> Unit) {
    var name by rememberSaveable { mutableStateOf(job?.name.orEmpty()) }
    var note by rememberSaveable { mutableStateOf(job?.note.orEmpty()) }
    var every by rememberSaveable { mutableStateOf((job?.everyDays ?: 90u).toString()) }
    var room by rememberSaveable { mutableStateOf(job?.room) }
    val deleted = stringResource(R.string.shell_deleted, job?.name.orEmpty())
    Sheet(
        job?.name ?: stringResource(R.string.home_maintenance_add),
        onDismiss,
        save = stringResource(R.string.shell_save).takeIf { scope.canEdit },
        canSave = name.isNotBlank() && (every.toIntOrNull() ?: 0) in 1..3650,
        onSave = {
            onDismiss()
            scope.model.change(onDone = { if (job == null && scope.nav.section != "home_maintenance") scope.nav.open("home_maintenance") }) { core, space ->
                core.saveMaintenance(space, job?.id, name, note, room, every.toUInt())
            }
        },
        onDelete = job?.takeIf { scope.canEdit }?.let {
            {
                onDismiss()
                scope.model.change(deleted) { core, space -> core.deleteRecord(space, it.id) }
            }
        },
        above = above,
    ) {
        Field(name, { name = it }, stringResource(R.string.home_maintenance_name), first = job == null)
        Choices(stringResource(R.string.home_maintenance_rhythm)) {
            for ((days, text) in Rhythms) Choice(stringResource(text), every == days.toString(), { every = days.toString() })
        }
        Whole(every, { every = it }, stringResource(R.string.home_maintenance_every))
        val rooms = scope.state.plan?.rooms.orEmpty()
        if (rooms.isNotEmpty()) {
            Choices(stringResource(R.string.home_room), line = true) {
                Choice(stringResource(R.string.home_no_room), room == null, { room = null })
                for (each in rooms) Choice(each.name, room == each.id, { room = each.id })
            }
        }
        Field(note, { note = it }, stringResource(R.string.home_maintenance_note), lines = 2)
    }
}

private fun day(millis: Long): String = DateFormat.getDateInstance(DateFormat.MEDIUM).format(Date(millis))

/** The home's meters: what they show, and what was used in between. */
@Composable
fun Meters(scope: Scope) {
    val meters = scope.state.meters
    var editing by rememberSaveable { mutableStateOf<String?>(null) }
    var reading by rememberSaveable { mutableStateOf<String?>(null) }
    Page(stringResource(R.string.nav_home_meters)) {
        if (meters.isEmpty()) {
            item {
                Empty(
                    Icons.Outlined.Speed,
                    stringResource(R.string.home_meters_empty_title),
                    stringResource(R.string.home_meters_empty),
                    action = stringResource(R.string.home_meter_add).takeIf { scope.canEdit },
                    onAction = { scope.nav.adding = "meter" },
                )
            }
        }
        for (meter in meters) {
            item(key = meter.id) {
                Card(Modifier.padding(bottom = Space.m), onClick = { editing = meter.id }) {
                    Column(Modifier.padding(Space.l)) {
                        Row(verticalAlignment = Alignment.CenterVertically) {
                            Badge(meterIcon(meter))
                            Column(Modifier.weight(1f).padding(horizontal = 14.dp)) {
                                Text(meter.name, style = MaterialTheme.typography.titleMedium)
                                if (meter.number.isNotEmpty()) {
                                    Text(meter.number, style = MaterialTheme.typography.bodySmall, color = Look.tones.inkSoft)
                                }
                            }
                            if (scope.canEdit) SideButton(stringResource(R.string.home_reading_add), { reading = meter.id })
                        }
                        val latest = meter.readings.firstOrNull()
                        if (latest == null) {
                            Text(
                                stringResource(R.string.home_no_readings),
                                style = MaterialTheme.typography.bodyMedium,
                                color = Look.tones.inkSoft,
                                modifier = Modifier.padding(top = Space.m),
                            )
                        } else {
                            Row(Modifier.padding(top = Space.m), verticalAlignment = Alignment.Bottom) {
                                Text(number(latest.value), style = MaterialTheme.typography.headlineLarge)
                                Text(
                                    " ${meter.unit}",
                                    style = MaterialTheme.typography.titleMedium,
                                    color = Look.tones.inkSoft,
                                    modifier = Modifier.padding(bottom = 4.dp),
                                )
                            }
                            Text(
                                listOfNotNull(day(latest.at), meter.perDay?.let { stringResource(R.string.home_per_day, number(it), meter.unit) })
                                    .joinToString(" · "),
                                style = MaterialTheme.typography.bodyMedium,
                                color = Look.tones.inkSoft,
                            )
                            UseBars(meter)
                        }
                    }
                }
            }
        }
    }
    meters.firstOrNull { it.id == editing }?.let { MeterSheet(scope, it, above = null, onDismiss = { editing = null }) }
    meters.firstOrNull { it.id == reading }?.let { ReadingSheet(scope, it, onDismiss = { reading = null }) }
}

private fun meterIcon(meter: MeterInfo): ImageVector = when {
    meter.unit.contains("kWh", ignoreCase = true) -> Icons.Filled.Bolt
    meter.name.contains("gas", ignoreCase = true) -> Icons.Filled.LocalFireDepartment
    meter.unit.contains("m³") || meter.unit.contains("l", ignoreCase = true) -> Icons.Filled.WaterDrop
    else -> Icons.Outlined.Speed
}

/** Use per day between the readings, oldest first, the latest in the module's colour. */
@Composable
private fun UseBars(meter: MeterInfo) {
    // Each reading against the one before it; readings come newest first.
    val rates = meter.readings.zipWithNext().mapNotNull { (new, old) ->
        val days = (new.at - old.at) / 86_400_000.0
        new.used?.takeIf { days > 0 }?.let { it / days }
    }.take(12).reversed()
    if (rates.size < 2) return
    val tones = Look.tones
    val most = rates.max().coerceAtLeast(1e-9)
    Canvas(Modifier.fillMaxWidth().padding(top = Space.l).height(56.dp)) {
        val gap = 6.dp.toPx()
        val wide = ((size.width - gap * (rates.size - 1)) / rates.size).coerceAtMost(44.dp.toPx())
        rates.forEachIndexed { i, rate ->
            val tall = (size.height * (rate / most).toFloat()).coerceAtLeast(4.dp.toPx())
            drawRoundRect(
                if (i == rates.lastIndex) tones.accent else tones.soft,
                topLeft = Offset(i * (wide + gap), size.height - tall),
                size = Size(wide, tall),
                cornerRadius = CornerRadius(6.dp.toPx()),
            )
        }
    }
}

@Composable
fun MeterSheet(scope: Scope, meter: MeterInfo?, above: (@Composable () -> Unit)?, onDismiss: () -> Unit) {
    var name by rememberSaveable { mutableStateOf(meter?.name.orEmpty()) }
    var unit by rememberSaveable { mutableStateOf(meter?.unit ?: "kWh") }
    var number by rememberSaveable { mutableStateOf(meter?.number.orEmpty()) }
    val deleted = stringResource(R.string.shell_deleted, meter?.name.orEmpty())
    Sheet(
        meter?.name ?: stringResource(R.string.home_meter_add),
        onDismiss,
        save = stringResource(R.string.shell_save).takeIf { scope.canEdit },
        canSave = name.isNotBlank(),
        onSave = {
            onDismiss()
            scope.model.change(onDone = { if (meter == null && scope.nav.section != "home_meters") scope.nav.open("home_meters") }) { core, space ->
                core.saveMeter(space, meter?.id, name, unit, number)
            }
        },
        onDelete = meter?.takeIf { scope.canEdit }?.let {
            {
                onDismiss()
                scope.model.change(deleted) { core, space -> core.deleteMeter(space, it.id) }
            }
        },
        above = above,
    ) {
        Field(name, { name = it }, stringResource(R.string.home_meter_name), first = meter == null)
        Choices(stringResource(R.string.home_meter_unit)) {
            for (each in listOf("kWh", "m³", "l", "MWh")) Choice(each, unit == each, { unit = each })
        }
        Field(number, { number = it.take(40) }, stringResource(R.string.home_meter_number))
        if (meter != null && meter.readings.isNotEmpty()) {
            Text(stringResource(R.string.home_readings), style = MaterialTheme.typography.titleSmall, color = Look.tones.inkSoft, modifier = Modifier.padding(top = Space.s))
            for (each in meter.readings.take(12)) {
                Row(Modifier.fillMaxWidth()) {
                    Text(day(each.at), color = Look.tones.inkSoft, modifier = Modifier.weight(1f))
                    each.used?.let { Text("+${number(it)}", color = Look.tones.inkSoft, modifier = Modifier.padding(end = Space.l)) }
                    Text(number(each.value), style = MaterialTheme.typography.titleMedium)
                }
            }
        }
    }
}

@Composable
private fun ReadingSheet(scope: Scope, meter: MeterInfo, onDismiss: () -> Unit) {
    var value by rememberSaveable { mutableStateOf("") }
    val parsed = value.replace(',', '.').toDoubleOrNull()?.takeIf { it >= 0 }
    val latest = meter.readings.firstOrNull()
    Sheet(
        meter.name,
        onDismiss,
        save = stringResource(R.string.home_reading_add),
        canSave = parsed != null,
        onSave = {
            onDismiss()
            parsed?.let { scope.model.change { core, space -> core.addReading(space, meter.id, it) } }
        },
    ) {
        Field(value, { value = it.take(16) }, stringResource(R.string.home_reading_value), keyboard = KeyboardType.Decimal, suffix = meter.unit, first = true)
        if (latest != null) {
            Text(
                stringResource(R.string.home_reading_before, "${number(latest.value)} ${meter.unit}", day(latest.at)),
                style = MaterialTheme.typography.bodyMedium,
                color = Look.tones.inkSoft,
            )
        }
        if (parsed != null && latest != null && parsed < latest.value) {
            Text(stringResource(R.string.home_reading_less), style = MaterialTheme.typography.bodyMedium, color = Look.states.warn.text)
        }
    }
}

private fun topicIcon(topic: String): ImageVector = when (topic) {
    "emergency" -> Icons.Filled.Emergency
    "wifi" -> Icons.Filled.Wifi
    "water" -> Icons.Filled.WaterDrop
    "power" -> Icons.Filled.Bolt
    "gas" -> Icons.Filled.LocalFireDepartment
    "heating" -> Icons.Filled.Thermostat
    "waste" -> Icons.Filled.DeleteSweep
    else -> Icons.Filled.Info
}

/** What everybody in the house should be able to look up. */
@Composable
fun Manual(scope: Scope) {
    val entries = scope.state.manual
    var reading by rememberSaveable { mutableStateOf<String?>(null) }
    var editing by rememberSaveable { mutableStateOf<String?>(null) }
    Page(stringResource(R.string.nav_home_manual)) {
        if (entries.isEmpty()) {
            item {
                Empty(
                    Icons.AutoMirrored.Outlined.MenuBook,
                    stringResource(R.string.home_manual_empty_title),
                    stringResource(R.string.home_manual_empty),
                    action = stringResource(R.string.home_manual_add).takeIf { scope.canEdit },
                    onAction = { scope.nav.adding = "manual" },
                )
            }
        }
        group(entries, key = { it.id }) { entry, shape ->
            ListRow(
                entry.title,
                supporting = entry.text,
                shape = shape,
                leading = { Badge(topicIcon(entry.topic)) },
                onClick = { reading = entry.id },
            )
        }
    }
    entries.firstOrNull { it.id == reading }?.let { entry ->
        Sheet(entry.title, onDismiss = { reading = null }) {
            Row(verticalAlignment = Alignment.CenterVertically) {
                Pill(homeText(LocalContext.current, "topic", entry.topic), Mood.Accent, icon = topicIcon(entry.topic))
                Box(Modifier.weight(1f))
                if (scope.canEdit) {
                    RoundButton(Icons.Filled.Edit, stringResource(R.string.shell_edit), {
                        reading = null
                        editing = entry.id
                    })
                }
            }
            if (entry.text.isNotEmpty()) SelectionContainer { Text(entry.text, style = MaterialTheme.typography.bodyLarge) }
            entry.wifiCode?.let { code ->
                Box(Modifier.fillMaxWidth(), contentAlignment = Alignment.Center) { CodePicture(code) }
                Text(stringResource(R.string.home_manual_scan), style = MaterialTheme.typography.bodyMedium, color = Look.tones.inkSoft)
                SelectionContainer {
                    Column {
                        Text(entry.network, style = MaterialTheme.typography.titleMedium)
                        Text(entry.password, fontFamily = FontFamily.Monospace, style = MaterialTheme.typography.bodyLarge)
                    }
                }
            }
        }
    }
    entries.firstOrNull { it.id == editing }?.let { ManualSheet(scope, it, above = null, onDismiss = { editing = null }) }
}

@Composable
fun ManualSheet(scope: Scope, entry: ManualInfo?, above: (@Composable () -> Unit)?, onDismiss: () -> Unit) {
    val context = LocalContext.current
    val topics = remember { manualTopics() }
    var topic by rememberSaveable { mutableStateOf(entry?.topic ?: "other") }
    var title by rememberSaveable { mutableStateOf(entry?.title.orEmpty()) }
    var text by rememberSaveable { mutableStateOf(entry?.text.orEmpty()) }
    var network by rememberSaveable { mutableStateOf(entry?.network.orEmpty()) }
    var password by rememberSaveable { mutableStateOf(entry?.password.orEmpty()) }
    val deleted = stringResource(R.string.shell_deleted, entry?.title.orEmpty())
    Sheet(
        entry?.title ?: stringResource(R.string.home_manual_add),
        onDismiss,
        save = stringResource(R.string.shell_save),
        canSave = title.isNotBlank(),
        onSave = {
            onDismiss()
            val saved = ManualInfo(entry?.id.orEmpty(), topic, title, text, network, password, null)
            scope.model.change(onDone = { if (entry == null && scope.nav.section != "home_manual") scope.nav.open("home_manual") }) { core, space ->
                core.saveManual(space, saved)
            }
        },
        onDelete = entry?.let {
            {
                onDismiss()
                scope.model.change(deleted) { core, space -> core.deleteRecord(space, it.id) }
            }
        },
        above = above,
    ) {
        Field(title, { title = it.take(80) }, stringResource(R.string.home_manual_title), first = entry == null)
        Choices(stringResource(R.string.home_manual_topic)) {
            for (each in topics) Choice(homeText(context, "topic", each), topic == each, { topic = each }, icon = topicIcon(each))
        }
        if (topic == "wifi") {
            Field(network, { network = it.take(64) }, stringResource(R.string.home_manual_network), keyboard = KeyboardType.Ascii)
            Field(password, { password = it.take(128) }, stringResource(R.string.home_manual_password), keyboard = KeyboardType.Ascii)
        }
        Field(text, { text = it }, stringResource(R.string.home_manual_text), lines = 3)
    }
}
