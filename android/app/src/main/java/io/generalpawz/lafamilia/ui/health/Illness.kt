package io.generalpawz.lafamilia.ui.health

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.lazy.LazyListScope
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.AddAlarm
import androidx.compose.material.icons.filled.DeviceThermostat
import androidx.compose.material.icons.filled.Edit
import androidx.compose.material.icons.filled.Event
import androidx.compose.material.icons.filled.Healing
import androidx.compose.material.icons.filled.History
import androidx.compose.material.icons.filled.MedicalServices
import androidx.compose.material.icons.filled.Medication
import androidx.compose.material.icons.filled.Schedule
import androidx.compose.material.icons.filled.Sick
import androidx.compose.material.icons.filled.SkipNext
import androidx.compose.material.icons.filled.Vaccines
import androidx.compose.material.icons.outlined.HealthAndSafety
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableLongStateOf
import androidx.compose.runtime.mutableStateListOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.pluralStringResource
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.unit.dp
import io.generalpawz.lafamilia.R
import io.generalpawz.lafamilia.core.DoseInfo
import io.generalpawz.lafamilia.core.DoseState
import io.generalpawz.lafamilia.core.EpisodeDraft
import io.generalpawz.lafamilia.core.EpisodeInfo
import io.generalpawz.lafamilia.core.HealthArea
import io.generalpawz.lafamilia.core.MedicationDraft
import io.generalpawz.lafamilia.core.MedicationInfo
import io.generalpawz.lafamilia.core.RepeatRule
import io.generalpawz.lafamilia.core.SymptomDraft
import io.generalpawz.lafamilia.core.SymptomInfo
import io.generalpawz.lafamilia.core.TemperatureDraft
import io.generalpawz.lafamilia.core.TemperatureInfo
import io.generalpawz.lafamilia.core.TimelineItem
import io.generalpawz.lafamilia.core.VaccinationDraft
import io.generalpawz.lafamilia.core.VaccinationInfo
import io.generalpawz.lafamilia.core.VaccinationState
import io.generalpawz.lafamilia.core.VisitDraft
import io.generalpawz.lafamilia.core.VisitInfo
import io.generalpawz.lafamilia.core.illnessSymptoms
import io.generalpawz.lafamilia.today
import io.generalpawz.lafamilia.ui.ClockPicker
import io.generalpawz.lafamilia.ui.RepeatPicker
import io.generalpawz.lafamilia.ui.Scope
import io.generalpawz.lafamilia.ui.WhoPicker
import io.generalpawz.lafamilia.ui.dayText
import io.generalpawz.lafamilia.ui.firstName
import io.generalpawz.lafamilia.ui.home.number
import io.generalpawz.lafamilia.ui.home.numberToEdit
import io.generalpawz.lafamilia.ui.home.typedNumber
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
import io.generalpawz.lafamilia.ui.kit.PickLine
import io.generalpawz.lafamilia.ui.kit.Pill
import io.generalpawz.lafamilia.ui.kit.RoundButton
import io.generalpawz.lafamilia.ui.kit.SideButton
import io.generalpawz.lafamilia.ui.kit.Space
import io.generalpawz.lafamilia.ui.kit.SwitchLine
import io.generalpawz.lafamilia.ui.kit.group
import io.generalpawz.lafamilia.ui.kit.section
import io.generalpawz.lafamilia.ui.loaded
import io.generalpawz.lafamilia.ui.repeatText
import io.generalpawz.lafamilia.ui.stock.DayPicker
import io.generalpawz.lafamilia.ui.timeText
import java.time.LocalDate
import java.time.LocalDateTime
import kotlin.math.roundToInt

private fun degrees(centi: Int): String = "${number(centi / 100.0, 1)} °C"

/** Today's doses, each done or left out with a tap. */
internal fun LazyListScope.doses(scope: Scope, doses: List<DoseInfo>, canWrite: Boolean) = group(doses, key = { it.key + it.intake }) { dose, shape ->
    val taken = dose.state == DoseState.TAKEN
    ListRow(
        dose.name,
        supporting = listOf(dose.time.ifEmpty { null }?.let { timeText(it) }, dose.dose.ifEmpty { null }, dose.by.ifEmpty { null }?.let { by -> "${scope.firstName(by)}, ${timeText("%02d:%02d".format(momentOf(dose.at).hour, momentOf(dose.at).minute))}" })
            .filterNotNull().joinToString(" · "),
        shape = shape,
        quiet = dose.state != DoseState.OPEN,
        leading = {
            CheckRing(
                taken, stringResource(R.string.health_dose_taken),
                onClick = { scope.model.change { core, _ -> core.answerDose(dose.key, true) } }.takeIf { canWrite && dose.state == DoseState.OPEN },
                module = "health",
            )
        },
        trailing = when {
            dose.state == DoseState.SKIPPED -> ({ Pill(stringResource(R.string.health_dose_skipped)) })
            dose.state == DoseState.OPEN && canWrite -> ({ RoundButton(Icons.Filled.SkipNext, stringResource(R.string.health_dose_skip), { scope.model.change { core, _ -> core.answerDose(dose.key, false) } }) })
            else -> null
        },
    )
}

/** An illness that goes on, medicines, vaccinations and visits of one person. */
@OptIn(ExperimentalLayoutApi::class)
@Composable
fun Illness(scope: Scope, at: String?) {
    val context = LocalContext.current
    val whose = rememberWhose(scope, HealthArea.ILLNESS)
    if (at != null) {
        EpisodePage(scope, whose.id, at)
        return
    }
    val overview = scope.loaded(whose.id) { core, _ -> core.illnessOverview(whose.id, today(), here()) }
    val episodes = scope.loaded(whose.id) { core, _ -> core.episodes(whose.id) }.orEmpty()
    // What is open in a sheet: a new entry of a kind, or one there is.
    var adding by remember { mutableStateOf<String?>(null) }
    var medication by remember { mutableStateOf<MedicationInfo?>(null) }
    var vaccination by remember { mutableStateOf<VaccinationInfo?>(null) }
    var visit by remember { mutableStateOf<VisitInfo?>(null) }
    val texts = listOf(R.string.health_doses, R.string.health_medications, R.string.health_visits, R.string.health_vaccinations, R.string.health_before).map { stringResource(it) }
    Page(stringResource(R.string.nav_health_illness)) {
        item(key = "whose") { whose.choose() }
        overview ?: return@Page
        val write = overview.canWrite
        val episode = overview.episode
        if (overview.doses.isNotEmpty()) section(texts[0])
        doses(scope, overview.doses, write)
        if (episode != null) {
            item(key = "episode") {
                Card(Modifier.padding(top = Space.m), onClick = { scope.nav.open("health_illness", episode.id) }) {
                    Column(Modifier.padding(Space.l), verticalArrangement = Arrangement.spacedBy(Space.m)) {
                        val days = (LocalDate.now().toEpochDay() - LocalDate.parse(episode.from).toEpochDay()).toInt() + 1
                        Column {
                            Text(episode.name, style = MaterialTheme.typography.headlineSmall)
                            Text(stringResource(R.string.health_day_of_illness, days.toString()), style = MaterialTheme.typography.bodyMedium, color = Look.tones.inkSoft)
                        }
                        FeverCurve(overview.temperatures)
                        if (overview.symptoms.isNotEmpty()) {
                            FlowRow(horizontalArrangement = Arrangement.spacedBy(6.dp), verticalArrangement = Arrangement.spacedBy(6.dp)) {
                                // The latest word on each symptom.
                                for (symptom in overview.symptoms.groupBy { it.name }.map { it.value.last() }) {
                                    Pill(healthText(context, "symptom", symptom.name), if (symptom.severity.toInt() == 3) Mood.Alarm else if (symptom.severity.toInt() == 2) Mood.Warn else Mood.Quiet)
                                }
                            }
                        }
                        if (write) {
                            FlowRow(horizontalArrangement = Arrangement.spacedBy(Space.s), verticalArrangement = Arrangement.spacedBy(Space.s)) {
                                SideButton(stringResource(R.string.health_temperature), { adding = "temperature" }, icon = Icons.Filled.DeviceThermostat)
                                SideButton(stringResource(R.string.health_symptom), { adding = "symptom" }, icon = Icons.Filled.Sick)
                            }
                        }
                    }
                }
            }
        } else if (write) {
            item(key = "well") {
                if (overview.medications.isEmpty() && overview.vaccinations.isEmpty() && overview.visits.isEmpty() && episodes.isEmpty()) {
                    Empty(
                        Icons.Outlined.HealthAndSafety, stringResource(R.string.health_well_title), stringResource(R.string.health_well),
                        action = stringResource(R.string.health_episode_new), onAction = { adding = "episode" },
                    )
                } else {
                    SideButton(stringResource(R.string.health_episode_new), { adding = "episode" }, icon = Icons.Filled.Sick, wide = true, modifier = Modifier.padding(top = Space.m))
                }
            }
        }
        if (overview.medications.isNotEmpty() || write) {
            section(texts[1])
            group(overview.medications, key = { it.id }) { each, shape ->
                ListRow(
                    each.name,
                    supporting = listOfNotNull(
                        each.dose.ifEmpty { null },
                        if (each.times.isEmpty()) stringResource(R.string.health_as_needed) else each.times.map { timeText(it) }.joinToString(", "),
                        repeatText(each.repeat).takeIf { each.repeat != RepeatRule.Days(1u) },
                    ).joinToString(" · "),
                    shape = shape,
                    leading = { Badge(Icons.Filled.Medication) },
                    trailing = when {
                        each.paused -> ({ Pill(stringResource(R.string.health_paused)) })
                        each.times.isEmpty() && write -> ({ SideButton(stringResource(R.string.health_take), { scope.model.change { core, _ -> core.takeAsNeeded(whose.id, each.id, here()) } }) })
                        else -> null
                    },
                    onClick = { medication = each }.takeIf { write },
                )
            }
            if (write) item(key = "medication") { SideButton(stringResource(R.string.health_medication_new), { adding = "medication" }, icon = Icons.Filled.Medication, wide = true, modifier = Modifier.padding(top = Space.s)) }
        }
        if (overview.visits.isNotEmpty()) section(texts[2])
        group(overview.visits, key = { it.id }) { each, shape ->
            ListRow(each.doctor, supporting = listOf(momentText(each.at), each.reason).filter { it.isNotEmpty() }.joinToString(" · "), shape = shape, leading = { Badge(Icons.Filled.MedicalServices) }, onClick = { visit = each }.takeIf { write })
        }
        if (write) item(key = "visit") { SideButton(stringResource(R.string.health_visit_new), { adding = "visit" }, icon = Icons.Filled.MedicalServices, wide = true, modifier = Modifier.padding(top = Space.s)) }
        section(texts[3])
        group(overview.vaccinations, key = { it.id }) { each, shape ->
            ListRow(
                each.name, supporting = listOf(dayText(each.day), each.doctor).filter { it.isNotEmpty() }.joinToString(" · "), shape = shape, leading = { Badge(Icons.Filled.Vaccines) },
                below = if (each.state != VaccinationState.DONE) {
                    {
                        Pill(
                            stringResource(if (each.state == VaccinationState.OVERDUE) R.string.health_shot_overdue else R.string.health_shot_next, dayText(each.next)),
                            when (each.state) { VaccinationState.OVERDUE -> Mood.Alarm; VaccinationState.SOON -> Mood.Warn; else -> Mood.Quiet },
                            Modifier.padding(top = 6.dp),
                        )
                    }
                } else {
                    null
                },
                onClick = { vaccination = each }.takeIf { write },
            )
        }
        if (write) item(key = "vaccination") { SideButton(stringResource(R.string.health_vaccination_new), { adding = "vaccination" }, icon = Icons.Filled.Vaccines, wide = true, modifier = Modifier.padding(top = Space.s)) }
        val past = episodes.filter { it.to.isNotEmpty() }
        if (past.isNotEmpty()) {
            section(texts[4])
            group(past, key = { it.id }) { each, shape ->
                ListRow(each.name, supporting = "${dayText(each.from)} – ${dayText(each.to)}", shape = shape, leading = { Badge(Icons.Filled.History) }, onClick = { scope.nav.open("health_illness", each.id) })
            }
        }
    }
    val close = { adding = null }
    val running = overview?.episode?.id.orEmpty()
    when (adding) {
        "episode" -> EpisodeSheet(scope, whose.id, null, onDismiss = close)
        "temperature" -> TemperatureSheet(scope, whose.id, running, null, close)
        "symptom" -> SymptomSheet(scope, whose.id, running, null, close)
        "medication" -> MedicationSheet(scope, whose.id, null, onDismiss = close)
        "visit" -> VisitSheet(scope, whose.id, running, null, onDismiss = close)
        "vaccination" -> VaccinationSheet(scope, whose.id, null, onDismiss = close)
    }
    medication?.let { MedicationSheet(scope, whose.id, it, onDismiss = { medication = null }) }
    vaccination?.let { VaccinationSheet(scope, whose.id, it, onDismiss = { vaccination = null }) }
    visit?.let { VisitSheet(scope, whose.id, it.episode, it, onDismiss = { visit = null }) }
}

/** Temperatures over time, with the line where fever starts. */
@Composable
private fun FeverCurve(temperatures: List<TemperatureInfo>) {
    if (temperatures.isEmpty()) return
    Curve(
        temperatures.map { Point(it.at, it.centi.toInt() / 100f, "${degrees(it.centi.toInt())} · ${momentText(it.at)}") },
        least = 36.5f, most = 39f, mark = 38f to stringResource(R.string.health_fever_from, "38 °C"), dots = true,
    )
}

/** One illness from its first day to its last. */
@Composable
private fun EpisodePage(scope: Scope, person: String, id: String) {
    val context = LocalContext.current
    val detail = scope.loaded(id) { core, _ -> core.episode(person, id) } ?: return
    val write = scope.loaded(person) { core, _ -> core.illnessOverview(person, today(), here()).canWrite } ?: false
    var editing by remember { mutableStateOf(false) }
    var symptom by remember { mutableStateOf<SymptomInfo?>(null) }
    var temperature by remember { mutableStateOf<TemperatureInfo?>(null) }
    var visit by remember { mutableStateOf<VisitInfo?>(null) }
    val episode = detail.episode
    val goesOn = episode.to.isEmpty()
    val course = stringResource(R.string.health_course)
    Page(
        episode.name,
        subtitle = if (goesOn) stringResource(R.string.health_since, dayText(episode.from)) else "${dayText(episode.from)} – ${dayText(episode.to)}",
        actions = { if (write) RoundButton(Icons.Filled.Edit, stringResource(R.string.shell_edit), { editing = true }) },
    ) {
        if (episode.note.isNotEmpty()) item(key = "note") { Text(episode.note, style = MaterialTheme.typography.bodyLarge, modifier = Modifier.padding(bottom = Space.m)) }
        val temperatures = detail.timeline.mapNotNull { (it.item as? TimelineItem.Temperature)?.temperature }.sortedBy { it.at }
        if (temperatures.isNotEmpty()) item(key = "curve") { Card { Column(Modifier.padding(Space.l)) { FeverCurve(temperatures) } } }
        if (goesOn && write) {
            item(key = "over") {
                SideButton(stringResource(R.string.health_well_again), {
                    scope.model.change { core, _ -> core.saveEpisode(person, EpisodeDraft(episode.id, episode.name, episode.from, today(), episode.note)) }
                }, icon = Icons.Filled.Healing, wide = true, modifier = Modifier.padding(top = Space.m))
            }
        }
        if (detail.timeline.isNotEmpty()) section(course)
        group(detail.timeline.sortedByDescending { it.at }, key = { "${it.at}${it.item.hashCode()}" }) { entry, shape ->
            when (val item = entry.item) {
                is TimelineItem.Temperature -> ListRow(degrees(item.temperature.centi.toInt()), supporting = momentText(entry.at), shape = shape, leading = { Badge(Icons.Filled.DeviceThermostat) }, onClick = { temperature = item.temperature }.takeIf { write })
                is TimelineItem.Symptom -> ListRow(
                    healthText(context, "symptom", item.symptom.name), supporting = listOf(momentText(entry.at), severityText(item.symptom.severity.toInt()), item.symptom.note).filter { it.isNotEmpty() }.joinToString(" · "),
                    shape = shape, leading = { Badge(Icons.Filled.Sick) }, onClick = { symptom = item.symptom }.takeIf { write },
                )
                is TimelineItem.Visit -> ListRow(item.visit.doctor, supporting = listOf(momentText(entry.at), item.visit.reason).filter { it.isNotEmpty() }.joinToString(" · "), shape = shape, leading = { Badge(Icons.Filled.MedicalServices) }, onClick = { visit = item.visit }.takeIf { write })
                is TimelineItem.Intake -> ListRow(
                    item.intake.name, supporting = listOf(momentText(entry.at), item.intake.dose, scope.firstName(item.intake.by)).filter { it.isNotEmpty() }.joinToString(" · "), shape = shape,
                    leading = { Badge(Icons.Filled.Medication) }, trailing = if (item.intake.taken) null else ({ Pill(stringResource(R.string.health_dose_skipped)) }),
                )
            }
        }
    }
    if (editing) EpisodeSheet(scope, person, episode, onDismiss = { editing = false })
    symptom?.let { SymptomSheet(scope, person, id, it) { symptom = null } }
    temperature?.let { TemperatureSheet(scope, person, id, it) { temperature = null } }
    visit?.let { VisitSheet(scope, person, id, it, onDismiss = { visit = null }) }
}

@Composable
private fun severityText(severity: Int): String = stringResource(
    when (severity) {
        1 -> R.string.health_mild
        2 -> R.string.health_moderate
        else -> R.string.health_severe
    },
)

@Composable
fun EpisodeSheet(scope: Scope, person: String, episode: EpisodeInfo?, above: (@Composable () -> Unit)? = null, onDismiss: () -> Unit) {
    var name by rememberSaveable { mutableStateOf(episode?.name.orEmpty()) }
    var from by rememberSaveable { mutableStateOf(episode?.from ?: today()) }
    var to by rememberSaveable { mutableStateOf(episode?.to?.ifEmpty { null }) }
    var note by rememberSaveable { mutableStateOf(episode?.note.orEmpty()) }
    var picking by remember { mutableStateOf<String?>(null) }
    EntrySheet(
        stringResource(if (episode == null) R.string.health_episode_new else R.string.health_episode), onDismiss, canSave = name.isNotBlank(),
        onSave = {
            val draft = EpisodeDraft(episode?.id.orEmpty(), name.trim(), from, to.orEmpty(), note)
            scope.model.change(onDone = { if (episode == null && scope.nav.section != "health_illness") scope.nav.open("health_illness") }) { core, _ -> core.saveEpisode(person, draft) }
        },
        onDelete = episode?.let {
            {
                scope.nav.back()
                scope.model.change { core, _ -> core.deleteEpisode(person, it.id) }
            }
        },
        above = above,
    ) {
        Field(name, { name = it }, stringResource(R.string.health_episode_name), first = episode == null)
        PickLine(Icons.Filled.Event, stringResource(R.string.health_from), dayText(from), { picking = "from" })
        PickLine(Icons.Filled.Event, stringResource(R.string.health_to), to?.let { dayText(it) }, { picking = "to" }, onClear = { to = null })
        Field(note, { note = it }, stringResource(R.string.health_note), lines = 2)
    }
    when (picking) {
        "from" -> DayPicker(from, { picking = null }) { from = it }
        "to" -> DayPicker(to, { picking = null }) { to = it }
    }
}

@Composable
private fun TemperatureSheet(scope: Scope, person: String, episode: String, temperature: TemperatureInfo?, onDismiss: () -> Unit) {
    var text by rememberSaveable { mutableStateOf(temperature?.let { numberToEdit(it.centi.toInt() / 100.0, 1) }.orEmpty()) }
    var at by rememberSaveable { mutableLongStateOf(temperature?.at ?: System.currentTimeMillis()) }
    val centi = typedNumber(text)?.let { (it * 100).roundToInt() }
    EntrySheet(
        stringResource(R.string.health_temperature), onDismiss, canSave = centi != null && centi in 3000..4500,
        onSave = {
            val draft = TemperatureDraft(temperature?.id.orEmpty(), episode, at, centi!!.toUInt(), temperature?.note.orEmpty())
            scope.model.change { core, _ -> core.saveTemperature(person, draft) }
        },
        onDelete = temperature?.let { { scope.model.change { core, _ -> core.deleteTemperature(person, it.id) } } },
    ) {
        Field(text, { text = it }, stringResource(R.string.health_temperature), keyboard = KeyboardType.Decimal, suffix = "°C", first = true)
        MomentLine(at) { at = it }
    }
}

@Composable
private fun SymptomSheet(scope: Scope, person: String, episode: String, symptom: SymptomInfo?, onDismiss: () -> Unit) {
    val context = LocalContext.current
    var name by rememberSaveable { mutableStateOf(symptom?.name.orEmpty()) }
    var severity by rememberSaveable { mutableIntStateOf(symptom?.severity?.toInt() ?: 2) }
    var at by rememberSaveable { mutableLongStateOf(symptom?.at ?: System.currentTimeMillis()) }
    var note by rememberSaveable { mutableStateOf(symptom?.note.orEmpty()) }
    EntrySheet(
        stringResource(R.string.health_symptom), onDismiss, canSave = name.isNotEmpty(),
        onSave = {
            val draft = SymptomDraft(symptom?.id.orEmpty(), episode, at, name, severity.toUByte(), note)
            scope.model.change { core, _ -> core.saveSymptom(person, draft) }
        },
        onDelete = symptom?.let { { scope.model.change { core, _ -> core.deleteSymptom(person, it.id) } } },
    ) {
        Choices(null) { for (each in remember { illnessSymptoms() }) Choice(healthText(context, "symptom", each), name == each, { name = each }) }
        Choices(stringResource(R.string.health_severity)) { for (each in 1..3) Choice(severityText(each), severity == each, { severity = each }) }
        MomentLine(at) { at = it }
        Field(note, { note = it }, stringResource(R.string.health_note))
    }
}

@Composable
fun MedicationSheet(scope: Scope, person: String, medication: MedicationInfo?, above: (@Composable () -> Unit)? = null, onDismiss: () -> Unit) {
    var name by rememberSaveable { mutableStateOf(medication?.name.orEmpty()) }
    var dose by rememberSaveable { mutableStateOf(medication?.dose.orEmpty()) }
    val times = remember { mutableStateListOf<String>().apply { addAll(medication?.times ?: listOf("08:00")) } }
    var repeat by remember { mutableStateOf(medication?.repeat ?: RepeatRule.Days(1u)) }
    var from by rememberSaveable { mutableStateOf(medication?.from ?: today()) }
    var to by rememberSaveable { mutableStateOf(medication?.to?.ifEmpty { null }) }
    var paused by rememberSaveable { mutableStateOf(medication?.paused ?: false) }
    var remind by remember { mutableStateOf(medication?.remind ?: listOf(scope.account.personId)) }
    var note by rememberSaveable { mutableStateOf(medication?.note.orEmpty()) }
    var picking by remember { mutableStateOf<String?>(null) }
    // Until the keepers' keys are checked, this phone does not ring on the server's word.
    val silent = scope.loaded(person) { core, _ -> core.healthVaults() }.orEmpty()
        .any { it.personId == person && it.area == HealthArea.ILLNESS && it.problem == null && !it.rings }
    EntrySheet(
        stringResource(if (medication == null) R.string.health_medication_new else R.string.health_medication), onDismiss, canSave = name.isNotBlank(),
        onSave = {
            val draft = MedicationDraft(medication?.id.orEmpty(), name.trim(), dose.trim(), times.sorted(), repeat, from, to.orEmpty(), paused, remind, note)
            scope.model.change(onDone = { if (medication == null && scope.nav.section != "health_illness") scope.nav.open("health_illness") }) { core, _ -> core.saveMedication(person, draft) }
        },
        onDelete = medication?.let { { scope.model.change { core, _ -> core.deleteMedication(person, it.id) } } },
        above = above,
    ) {
        Field(name, { name = it }, stringResource(R.string.health_medication_name), first = medication == null)
        Field(dose, { dose = it }, stringResource(R.string.health_dose))
        Choices(stringResource(R.string.health_when)) {
            for (time in times.sorted()) Choice(timeText(time), true, { times.remove(time) }, icon = Icons.Filled.Schedule)
            if (times.size < 8) SideButton(stringResource(if (times.isEmpty()) R.string.health_time_first else R.string.health_time_add), { picking = "time" }, icon = Icons.Filled.AddAlarm)
        }
        Text(stringResource(if (times.isEmpty()) R.string.health_as_needed_text else R.string.health_times_text), style = MaterialTheme.typography.bodySmall, color = Look.tones.inkSoft)
        if (times.isNotEmpty()) {
            RepeatPicker(repeat, LocalDate.parse(from), afterDone = false) { repeat = it }
            WhoPicker(scope, stringResource(R.string.health_remind_whom), remind, null, { remind = it })
            if (silent && scope.account.personId in remind) {
                Text(stringResource(R.string.health_remind_unchecked, scope.firstName(person)), style = MaterialTheme.typography.bodySmall, color = Look.states.alarm.text)
            }
        }
        Row(horizontalArrangement = Arrangement.spacedBy(Space.m)) {
            PickLine(Icons.Filled.Event, stringResource(R.string.health_from), dayText(from), { picking = "from" }, Modifier.weight(1f))
            PickLine(Icons.Filled.Event, stringResource(R.string.health_to), to?.let { dayText(it) }, { picking = "to" }, Modifier.weight(1f))
        }
        if (medication != null) SwitchLine(stringResource(R.string.health_pause), paused, { paused = it })
        Field(note, { note = it }, stringResource(R.string.health_note), lines = 2)
    }
    when (picking) {
        "time" -> ClockPicker(null, { picking = null }) { if (it !in times) times += it }
        "from" -> DayPicker(from, { picking = null }) { from = it }
        "to" -> DayPicker(to, { picking = null }) { to = it }
    }
}

@Composable
fun VaccinationSheet(scope: Scope, person: String, vaccination: VaccinationInfo?, above: (@Composable () -> Unit)? = null, onDismiss: () -> Unit) {
    var name by rememberSaveable { mutableStateOf(vaccination?.name.orEmpty()) }
    var day by rememberSaveable { mutableStateOf(vaccination?.day ?: today()) }
    var next by rememberSaveable { mutableStateOf(vaccination?.next?.ifEmpty { null }) }
    var doctor by rememberSaveable { mutableStateOf(vaccination?.doctor.orEmpty()) }
    var batch by rememberSaveable { mutableStateOf(vaccination?.batch.orEmpty()) }
    var picking by remember { mutableStateOf<String?>(null) }
    EntrySheet(
        stringResource(if (vaccination == null) R.string.health_vaccination_new else R.string.health_vaccination), onDismiss, canSave = name.isNotBlank(),
        onSave = {
            val draft = VaccinationDraft(vaccination?.id.orEmpty(), name.trim(), day, batch.trim(), doctor.trim(), next.orEmpty())
            scope.model.change { core, _ -> core.saveVaccination(person, draft) }
        },
        onDelete = vaccination?.let { { scope.model.change { core, _ -> core.deleteVaccination(person, it.id) } } },
        above = above,
    ) {
        Field(name, { name = it }, stringResource(R.string.health_vaccination_name), first = vaccination == null)
        PickLine(Icons.Filled.Event, stringResource(R.string.health_given), dayText(day), { picking = "day" })
        PickLine(Icons.Filled.Event, stringResource(R.string.health_next_shot), next?.let { dayText(it) }, { picking = "next" }, onClear = { next = null })
        Row(horizontalArrangement = Arrangement.spacedBy(Space.m)) {
            Field(doctor, { doctor = it }, stringResource(R.string.health_doctor), Modifier.weight(1f))
            Field(batch, { batch = it }, stringResource(R.string.health_batch), Modifier.weight(1f))
        }
    }
    when (picking) {
        "day" -> DayPicker(day, { picking = null }) { day = it }
        "next" -> DayPicker(next, { picking = null }) { next = it }
    }
}

@Composable
fun VisitSheet(scope: Scope, person: String, episode: String, visit: VisitInfo?, above: (@Composable () -> Unit)? = null, onDismiss: () -> Unit) {
    var doctor by rememberSaveable { mutableStateOf(visit?.doctor.orEmpty()) }
    var reason by rememberSaveable { mutableStateOf(visit?.reason.orEmpty()) }
    var at by rememberSaveable { mutableLongStateOf(visit?.at ?: millisOf(LocalDateTime.now().plusDays(1).withHour(10).withMinute(0))) }
    var note by rememberSaveable { mutableStateOf(visit?.note.orEmpty()) }
    EntrySheet(
        stringResource(if (visit == null) R.string.health_visit_new else R.string.health_visit), onDismiss, canSave = doctor.isNotBlank(),
        onSave = {
            val draft = VisitDraft(visit?.id.orEmpty(), episode, at, doctor.trim(), reason.trim(), note)
            scope.model.change { core, _ -> core.saveVisit(person, draft) }
        },
        onDelete = visit?.let { { scope.model.change { core, _ -> core.deleteVisit(person, it.id) } } },
        above = above,
    ) {
        Field(doctor, { doctor = it }, stringResource(R.string.health_doctor), first = visit == null)
        Field(reason, { reason = it }, stringResource(R.string.health_reason))
        MomentLine(at) { at = it }
        Field(note, { note = it }, stringResource(R.string.health_visit_note), lines = 3)
    }
}
