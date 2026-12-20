package io.generalpawz.lafamilia.ui.home

import androidx.compose.foundation.Image
import androidx.compose.foundation.clickable
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.text.selection.SelectionContainer
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Button
import androidx.compose.material3.Card
import androidx.compose.material3.FilledTonalButton
import androidx.compose.material3.FilterChip
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.unit.dp
import com.google.zxing.BarcodeFormat
import com.journeyapps.barcodescanner.BarcodeEncoder
import io.generalpawz.lafamilia.AppModel
import io.generalpawz.lafamilia.R
import io.generalpawz.lafamilia.core.HomePlan
import io.generalpawz.lafamilia.core.MaintenanceInfo
import io.generalpawz.lafamilia.core.MaintenanceState
import io.generalpawz.lafamilia.core.ManualInfo
import io.generalpawz.lafamilia.core.MeterInfo
import io.generalpawz.lafamilia.core.manualTopics
import java.text.DateFormat
import java.util.Date

@Composable
private fun Title(text: String) = Text(text, style = MaterialTheme.typography.headlineMedium)

@Composable
private fun Quiet(text: String) = Text(text, color = MaterialTheme.colorScheme.onSurfaceVariant)

/** Room for the menu's orb below a list's last entry. */
@Composable
private fun ForTheOrb() = Spacer(Modifier.height(88.dp))

@Composable
private fun EditDialog(
    title: String,
    canSave: Boolean,
    onDismiss: () -> Unit,
    onSave: () -> Unit,
    onDelete: (() -> Unit)?,
    content: @Composable () -> Unit,
) {
    AlertDialog(
        onDismissRequest = onDismiss,
        title = { Text(title) },
        text = {
            Column(Modifier.verticalScroll(rememberScrollState()), verticalArrangement = Arrangement.spacedBy(8.dp)) {
                content()
                if (onDelete != null) {
                    TextButton(onClick = onDelete) {
                        Text(stringResource(R.string.shell_delete), color = MaterialTheme.colorScheme.error)
                    }
                }
            }
        },
        confirmButton = { TextButton(onClick = onSave, enabled = canSave) { Text(stringResource(R.string.shell_save)) } },
        dismissButton = { TextButton(onClick = onDismiss) { Text(stringResource(R.string.shell_cancel)) } },
    )
}

@Composable
private fun dueText(job: MaintenanceInfo): String {
    val days = job.daysLeft
    return when {
        days == null -> stringResource(R.string.home_due_never)
        days == 0 -> stringResource(R.string.home_due_today)
        days < 0 -> stringResource(R.string.home_due_overdue, (-days).toString())
        else -> stringResource(R.string.home_due_in, days.toString())
    }
}

/** What comes round again in the home, the most urgent first. */
@Composable
fun Maintenance(model: AppModel, jobs: List<MaintenanceInfo>, plan: HomePlan?, canEdit: Boolean) {
    // The id of the job in the dialog; empty for a new one.
    var editing by rememberSaveable { mutableStateOf<String?>(null) }
    Title(stringResource(R.string.nav_home_maintenance))
    LazyColumn(verticalArrangement = Arrangement.spacedBy(8.dp)) {
        if (jobs.isEmpty()) item { Quiet(stringResource(R.string.home_maintenance_empty)) }
        items(jobs, key = { it.id }) { job ->
            Card(Modifier.fillMaxWidth().clickable(enabled = canEdit) { editing = job.id }) {
                Row(Modifier.padding(16.dp), verticalAlignment = Alignment.CenterVertically) {
                    Column(Modifier.weight(1f)) {
                        Text(job.name, style = MaterialTheme.typography.titleMedium)
                        Text(
                            dueText(job),
                            color = when (job.state) {
                                MaintenanceState.DUE -> MaterialTheme.colorScheme.error
                                MaintenanceState.SOON -> MaterialTheme.colorScheme.tertiary
                                MaintenanceState.FINE -> MaterialTheme.colorScheme.onSurfaceVariant
                            },
                        )
                        Text(
                            listOfNotNull(stringResource(R.string.home_every, job.everyDays.toString()), job.roomName)
                                .joinToString(" · "),
                            style = MaterialTheme.typography.bodySmall,
                            color = MaterialTheme.colorScheme.onSurfaceVariant,
                        )
                        if (job.note.isNotEmpty()) Text(job.note, style = MaterialTheme.typography.bodySmall)
                    }
                    if (canEdit) {
                        FilledTonalButton(onClick = { model.home { core, space -> core.maintenanceDone(space, job.id) } }) {
                            Text(stringResource(R.string.home_mark_done))
                        }
                    }
                }
            }
        }
        if (canEdit) item { Button(onClick = { editing = "" }) { Text(stringResource(R.string.home_maintenance_add)) } }
        item { ForTheOrb() }
    }

    editing?.let { id ->
        val job = jobs.firstOrNull { it.id == id }
        var name by rememberSaveable(id) { mutableStateOf(job?.name.orEmpty()) }
        var note by rememberSaveable(id) { mutableStateOf(job?.note.orEmpty()) }
        var every by rememberSaveable(id) { mutableStateOf((job?.everyDays ?: 90u).toString()) }
        var room by rememberSaveable(id) { mutableStateOf(job?.room) }
        EditDialog(
            title = job?.name ?: stringResource(R.string.home_maintenance_add),
            canSave = name.isNotBlank() && (every.toIntOrNull() ?: 0) in 1..3650,
            onDismiss = { editing = null },
            onSave = {
                editing = null
                model.home { core, space -> core.saveMaintenance(space, job?.id, name, note, room, every.toUInt()) }
            },
            onDelete = job?.let { { editing = null; model.home { core, space -> core.deleteRecord(space, it.id) } } },
        ) {
            OutlinedTextField(name, { name = it }, label = { Text(stringResource(R.string.home_maintenance_name)) }, singleLine = true)
            Whole(every, { every = it }, stringResource(R.string.home_maintenance_every))
            OutlinedTextField(note, { note = it }, label = { Text(stringResource(R.string.home_maintenance_note)) }, minLines = 2)
            Row(Modifier.horizontalScroll(rememberScrollState()), horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                FilterChip(room == null, { room = null }, { Text(stringResource(R.string.home_no_room)) })
                for (each in plan?.rooms.orEmpty()) FilterChip(room == each.id, { room = each.id }, { Text(each.name) })
            }
        }
    }
}

private fun day(millis: Long): String = DateFormat.getDateInstance(DateFormat.MEDIUM).format(Date(millis))

/** The home's meters: what they showed, and what was used in between. */
@Composable
fun Meters(model: AppModel, meters: List<MeterInfo>, canEdit: Boolean) {
    var editing by rememberSaveable { mutableStateOf<String?>(null) }
    var reading by rememberSaveable { mutableStateOf<String?>(null) }
    Title(stringResource(R.string.nav_home_meters))
    LazyColumn(verticalArrangement = Arrangement.spacedBy(8.dp)) {
        if (meters.isEmpty()) item { Quiet(stringResource(R.string.home_meters_empty)) }
        items(meters, key = { it.id }) { meter ->
            Card(Modifier.fillMaxWidth().clickable(enabled = canEdit) { editing = meter.id }) {
                Column(Modifier.padding(16.dp), verticalArrangement = Arrangement.spacedBy(2.dp)) {
                    Row(verticalAlignment = Alignment.CenterVertically) {
                        Column(Modifier.weight(1f)) {
                            Text(meter.name, style = MaterialTheme.typography.titleMedium)
                            if (meter.number.isNotEmpty()) {
                                Text(meter.number, style = MaterialTheme.typography.bodySmall, fontFamily = FontFamily.Monospace)
                            }
                        }
                        if (canEdit) {
                            FilledTonalButton(onClick = { reading = meter.id }) { Text(stringResource(R.string.home_reading_add)) }
                        }
                    }
                    val latest = meter.readings.firstOrNull()
                    if (latest == null) {
                        Quiet(stringResource(R.string.home_no_readings))
                    } else {
                        Text("${number(latest.value)} ${meter.unit}", style = MaterialTheme.typography.headlineSmall)
                        meter.perDay?.let { Quiet(stringResource(R.string.home_per_day, number(it), meter.unit)) }
                        for (each in meter.readings.take(4)) {
                            val used = each.used?.let { "  +${number(it)}" }.orEmpty()
                            Text(
                                "${day(each.at)}  ·  ${number(each.value)}$used",
                                style = MaterialTheme.typography.bodySmall,
                                color = MaterialTheme.colorScheme.onSurfaceVariant,
                            )
                        }
                    }
                }
            }
        }
        if (canEdit) item { Button(onClick = { editing = "" }) { Text(stringResource(R.string.home_meter_add)) } }
        item { ForTheOrb() }
    }

    editing?.let { id ->
        val meter = meters.firstOrNull { it.id == id }
        var name by rememberSaveable(id) { mutableStateOf(meter?.name.orEmpty()) }
        var unit by rememberSaveable(id) { mutableStateOf(meter?.unit ?: "kWh") }
        var number by rememberSaveable(id) { mutableStateOf(meter?.number.orEmpty()) }
        EditDialog(
            title = meter?.name ?: stringResource(R.string.home_meter_add),
            canSave = name.isNotBlank(),
            onDismiss = { editing = null },
            onSave = {
                editing = null
                model.home { core, space -> core.saveMeter(space, meter?.id, name, unit, number) }
            },
            onDelete = meter?.let { { editing = null; model.home { core, space -> core.deleteMeter(space, it.id) } } },
        ) {
            OutlinedTextField(name, { name = it }, label = { Text(stringResource(R.string.home_meter_name)) }, singleLine = true)
            OutlinedTextField(unit, { unit = it.take(12) }, label = { Text(stringResource(R.string.home_meter_unit)) }, singleLine = true)
            OutlinedTextField(number, { number = it.take(40) }, label = { Text(stringResource(R.string.home_meter_number)) }, singleLine = true)
        }
    }
    meters.firstOrNull { it.id == reading }?.let { meter ->
        var value by rememberSaveable(meter.id) { mutableStateOf("") }
        val parsed = value.replace(',', '.').toDoubleOrNull()?.takeIf { it >= 0 }
        EditDialog(
            title = meter.name,
            canSave = parsed != null,
            onDismiss = { reading = null },
            onSave = {
                reading = null
                parsed?.let { model.home { core, space -> core.addReading(space, meter.id, it) } }
            },
            onDelete = null,
        ) {
            OutlinedTextField(
                value = value,
                onValueChange = { value = it.take(16) },
                label = { Text(stringResource(R.string.home_reading_value)) },
                suffix = { Text(meter.unit) },
                singleLine = true,
                keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Decimal),
            )
        }
    }
}

/** What everybody in the house should be able to look up. */
@Composable
fun Manual(model: AppModel, entries: List<ManualInfo>, canEdit: Boolean) {
    val context = LocalContext.current
    var editing by rememberSaveable { mutableStateOf<String?>(null) }
    Title(stringResource(R.string.nav_home_manual))
    LazyColumn(verticalArrangement = Arrangement.spacedBy(8.dp)) {
        if (entries.isEmpty()) item { Quiet(stringResource(R.string.home_manual_empty)) }
        entries.groupBy { it.topic }.forEach { (topic, group) ->
            item(key = "topic $topic") {
                Text(
                    homeText(context, "topic", topic),
                    style = MaterialTheme.typography.titleSmall,
                    color = MaterialTheme.colorScheme.primary,
                    modifier = Modifier.padding(top = 8.dp),
                )
            }
            items(group, key = { it.id }) { entry ->
                Card(Modifier.fillMaxWidth().clickable(enabled = canEdit) { editing = entry.id }) {
                    Column(Modifier.padding(16.dp), verticalArrangement = Arrangement.spacedBy(4.dp)) {
                        Text(entry.title, style = MaterialTheme.typography.titleMedium)
                        if (entry.text.isNotEmpty()) Text(entry.text)
                        entry.wifiCode?.let { code ->
                            val picture = remember(code) { BarcodeEncoder().encodeBitmap(code, BarcodeFormat.QR_CODE, 480, 480) }
                            SelectionContainer {
                                Text("${entry.network}\n${entry.password}", fontFamily = FontFamily.Monospace)
                            }
                            Image(picture.asImageBitmap(), contentDescription = stringResource(R.string.home_manual_scan), Modifier.size(180.dp))
                            Quiet(stringResource(R.string.home_manual_scan))
                        }
                    }
                }
            }
        }
        if (canEdit) item { Button(onClick = { editing = "" }) { Text(stringResource(R.string.home_manual_add)) } }
        item { ForTheOrb() }
    }

    editing?.let { id ->
        val entry = entries.firstOrNull { it.id == id }
        val topics = remember { manualTopics() }
        var topic by rememberSaveable(id) { mutableStateOf(entry?.topic ?: "other") }
        var title by rememberSaveable(id) { mutableStateOf(entry?.title.orEmpty()) }
        var text by rememberSaveable(id) { mutableStateOf(entry?.text.orEmpty()) }
        var network by rememberSaveable(id) { mutableStateOf(entry?.network.orEmpty()) }
        var password by rememberSaveable(id) { mutableStateOf(entry?.password.orEmpty()) }
        EditDialog(
            title = entry?.title ?: stringResource(R.string.home_manual_add),
            canSave = title.isNotBlank(),
            onDismiss = { editing = null },
            onSave = {
                editing = null
                val saved = ManualInfo(entry?.id.orEmpty(), topic, title, text, network, password, null)
                model.home { core, space -> core.saveManual(space, saved) }
            },
            onDelete = entry?.let { { editing = null; model.home { core, space -> core.deleteRecord(space, it.id) } } },
        ) {
            Row(Modifier.horizontalScroll(rememberScrollState()), horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                for (each in topics) FilterChip(topic == each, { topic = each }, { Text(homeText(context, "topic", each)) })
            }
            OutlinedTextField(title, { title = it.take(80) }, label = { Text(stringResource(R.string.home_manual_title)) }, singleLine = true)
            OutlinedTextField(text, { text = it }, label = { Text(stringResource(R.string.home_manual_text)) }, minLines = 3)
            if (topic == "wifi") {
                OutlinedTextField(network, { network = it.take(64) }, label = { Text(stringResource(R.string.home_manual_network)) }, singleLine = true)
                OutlinedTextField(password, { password = it.take(128) }, label = { Text(stringResource(R.string.home_manual_password)) }, singleLine = true)
            }
        }
    }
}
