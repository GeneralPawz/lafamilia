package io.generalpawz.lafamilia.ui.health

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.aspectRatio
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.filled.KeyboardArrowLeft
import androidx.compose.material.icons.automirrored.filled.KeyboardArrowRight
import androidx.compose.material.icons.filled.WaterDrop
import androidx.compose.material.icons.outlined.WaterDrop
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.pluralStringResource
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.unit.dp
import io.generalpawz.lafamilia.R
import io.generalpawz.lafamilia.core.CycleAccess
import io.generalpawz.lafamilia.core.CycleDayDraft
import io.generalpawz.lafamilia.core.CycleDayInfo
import io.generalpawz.lafamilia.core.CycleForecastInfo
import io.generalpawz.lafamilia.core.CycleOverview
import io.generalpawz.lafamilia.core.CycleSettings
import io.generalpawz.lafamilia.core.HealthArea
import io.generalpawz.lafamilia.core.PastCycle
import io.generalpawz.lafamilia.core.cycleSymptoms
import io.generalpawz.lafamilia.today
import io.generalpawz.lafamilia.ui.Scope
import io.generalpawz.lafamilia.ui.dayText
import io.generalpawz.lafamilia.ui.home.numberToEdit
import io.generalpawz.lafamilia.ui.home.typedNumber
import io.generalpawz.lafamilia.ui.kit.Card
import io.generalpawz.lafamilia.ui.kit.Choice
import io.generalpawz.lafamilia.ui.kit.Choices
import io.generalpawz.lafamilia.ui.kit.Empty
import io.generalpawz.lafamilia.ui.kit.Field
import io.generalpawz.lafamilia.ui.kit.Look
import io.generalpawz.lafamilia.ui.kit.Mood
import io.generalpawz.lafamilia.ui.kit.Page
import io.generalpawz.lafamilia.ui.kit.Pill
import io.generalpawz.lafamilia.ui.kit.QuietButton
import io.generalpawz.lafamilia.ui.kit.RoundButton
import io.generalpawz.lafamilia.ui.kit.SideButton
import io.generalpawz.lafamilia.ui.kit.Space
import io.generalpawz.lafamilia.ui.kit.section
import io.generalpawz.lafamilia.ui.loaded
import io.generalpawz.lafamilia.ui.longDay
import io.generalpawz.lafamilia.ui.weekdayText
import java.time.LocalDate
import java.time.YearMonth
import java.time.format.DateTimeFormatter
import java.time.format.TextStyle
import java.util.Locale
import kotlin.math.roundToInt

private val Flows = listOf(R.string.health_flow_0, R.string.health_flow_1, R.string.health_flow_2, R.string.health_flow_3, R.string.health_flow_4)

/** An answer about one day; what is not named stays as it is. */
private fun dayDraft(day: String, flow: Int? = null) = CycleDayDraft(day, flow?.toUByte(), null, null, null, null, null, null)

/** What the coming days are likely to bring, in a sentence. */
@Composable
internal fun forecastText(overview: CycleOverview): String {
    val forecast = overview.forecast
    val current = overview.currentPeriod
    return when {
        current != null -> stringResource(R.string.health_period_day, (LocalDate.now().toEpochDay() - LocalDate.parse(current.start).toEpochDay() + 1).toString())
        forecast == null -> stringResource(R.string.health_forecast_none)
        forecast.lateDays > 0u -> pluralStringResource(R.plurals.health_late, forecast.lateDays.toInt(), forecast.lateDays.toString())
        else -> stringResource(R.string.health_forecast, dayText(forecast.earliest), dayText(forecast.latest))
    }
}

/** A diary of the cycle, and what it says about the coming weeks. */
@Composable
fun Cycle(scope: Scope) {
    val whose = rememberWhose(scope, HealthArea.CYCLE)
    val overview = scope.loaded(whose.id) { core, _ -> core.cycleOverview(whose.id, today()) }
    var month by remember { mutableStateOf(YearMonth.now()) }
    var open by remember { mutableStateOf<String?>(null) }
    var stopping by remember { mutableStateOf(false) }
    val past = stringResource(R.string.health_cycles)
    val how = stringResource(R.string.health_today_how)
    Page(stringResource(R.string.nav_health_cycle)) {
        item(key = "whose") { whose.choose() }
        overview ?: return@Page
        val write = overview.access == CycleAccess.OWNER
        if (!overview.enabled) {
            item(key = "off") {
                Empty(
                    Icons.Outlined.WaterDrop, stringResource(R.string.health_cycle_off_title), stringResource(R.string.health_cycle_off),
                    action = stringResource(R.string.health_cycle_on).takeIf { write },
                    onAction = { scope.model.change { core, _ -> core.saveCycleSettings(whose.id, CycleSettings(true)) } },
                )
            }
            return@Page
        }
        item(key = "now") {
            Card(Modifier.padding(top = Space.m)) {
                Column(Modifier.padding(Space.l), verticalArrangement = Arrangement.spacedBy(Space.s)) {
                    val day = overview.dayOfCycle
                    if (day != null) Figure(day.toString(), stringResource(R.string.health_day_of_cycle), null)
                    Text(forecastText(overview), style = MaterialTheme.typography.titleMedium)
                    overview.forecast?.let { forecast ->
                        if (overview.currentPeriod == null && forecast.lateDays == 0u) {
                            Text(stringResource(R.string.health_likely, dayText(forecast.likely)), style = MaterialTheme.typography.bodyMedium, color = Look.tones.inkSoft)
                        }
                        if (forecast.irregular) Text(stringResource(R.string.health_irregular), style = MaterialTheme.typography.bodyMedium, color = Look.tones.inkSoft)
                    }
                }
            }
        }
        if (write) {
            section(how, key = "how")
            item(key = "today") {
                Column(verticalArrangement = Arrangement.spacedBy(Space.m)) {
                    val flow = overview.today?.flow?.toInt()
                    Choices(null, line = true) {
                        Flows.forEachIndexed { index, text ->
                            Choice(stringResource(text), flow == index && overview.today != null, { scope.model.change { core, _ -> core.saveCycleDay(whose.id, dayDraft(today(), index)) } })
                        }
                    }
                    SideButton(stringResource(R.string.health_day_more), { open = today() }, wide = true)
                }
            }
        }
        if (overview.access != CycleAccess.FORECAST_READER) {
            item(key = "month") {
                MonthOfCycle(scope, whose.id, month, overview.forecast, onMonth = { month = it }, onDay = if (write) ({ day: String -> open = day }) else null)
            }
            if (overview.cycles.any { it.days != null }) {
                section(past)
                item(key = "cycles") { Card { Column(Modifier.padding(Space.l), verticalArrangement = Arrangement.spacedBy(Space.m)) { PastCycles(overview) } } }
            }
        }
        if (overview.forecast != null) {
            item(key = "notice") {
                Text(stringResource(R.string.health_cycle_notice), style = MaterialTheme.typography.bodyMedium, color = Look.tones.inkSoft, modifier = Modifier.padding(top = Space.l))
            }
        }
        if (write) {
            item(key = "stop") {
                Box(Modifier.fillMaxWidth().padding(top = Space.l), contentAlignment = Alignment.Center) { QuietButton(stringResource(R.string.health_cycle_stop), { stopping = true }, mood = Mood.Quiet) }
            }
        }
    }
    open?.let { day -> CycleDaySheet(scope, whose.id, day, onDismiss = { open = null }) }
    if (stopping) {
        io.generalpawz.lafamilia.ui.kit.Sheet(stringResource(R.string.health_cycle_stop), onDismiss = { stopping = false }, save = stringResource(R.string.health_cycle_stop), onSave = {
            stopping = false
            scope.model.change { core, _ -> core.saveCycleSettings(whose.id, CycleSettings(false)) }
        }) { Text(stringResource(R.string.health_cycle_stop_text), style = MaterialTheme.typography.bodyLarge) }
    }
}

private fun CycleForecastInfo.expects(day: String) = day in earliest..latest

private fun CycleForecastInfo.fertile(day: String) = fertile?.let { day in it.start..it.end } == true

/** A month of the diary: the stronger the flow the deeper the colour; a ring where the next period is expected. */
@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun MonthOfCycle(scope: Scope, person: String, month: YearMonth, forecast: CycleForecastInfo?, onMonth: (YearMonth) -> Unit, onDay: ((String) -> Unit)?) {
    val first = month.atDay(1).minusDays((month.atDay(1).dayOfWeek.value - 1).toLong())
    val weeks = if (first.plusDays(35).month == month.month) 6 else 5
    val days = scope.loaded(person, month) { core, _ -> core.cycleDays(person, first.toString(), first.plusDays(41).toString()) }.orEmpty().associateBy { it.day }
    val now = LocalDate.now()
    Column(Modifier.padding(top = Space.l)) {
        Row(verticalAlignment = Alignment.CenterVertically) {
            Text(month.format(DateTimeFormatter.ofPattern("LLLL y")).replaceFirstChar { it.titlecase() }, style = MaterialTheme.typography.titleLarge, modifier = Modifier.weight(1f))
            RoundButton(Icons.AutoMirrored.Filled.KeyboardArrowLeft, stringResource(R.string.health_month_before), { onMonth(month.minusMonths(1)) })
            Box(Modifier.width(Space.s))
            RoundButton(Icons.AutoMirrored.Filled.KeyboardArrowRight, stringResource(R.string.health_month_after), { onMonth(month.plusMonths(1)) })
        }
        Row(Modifier.fillMaxWidth().padding(top = Space.s)) {
            for (day in 1..7) Text(weekdayText(day, TextStyle.SHORT), style = MaterialTheme.typography.labelMedium, color = Look.tones.inkSoft, textAlign = androidx.compose.ui.text.style.TextAlign.Center, modifier = Modifier.weight(1f))
        }
        for (week in 0 until weeks) {
            Row(Modifier.fillMaxWidth()) {
                for (weekday in 0 until 7) {
                    val date = first.plusDays((week * 7 + weekday).toLong())
                    val day = date.toString()
                    val entry = days[day]
                    val flow = entry?.flow?.toInt() ?: 0
                    val expected = forecast?.expects(day) == true && date >= now && flow < 2
                    val fertile = forecast?.fertile(day) == true
                    val words = listOfNotNull(
                        longDay(date), stringResource(Flows[flow]).takeIf { flow > 0 },
                        stringResource(R.string.health_legend_expected).takeIf { expected }, stringResource(R.string.health_legend_fertile).takeIf { fertile },
                    ).joinToString(", ")
                    val ground = if (flow >= 2) Look.tones.accent.copy(alpha = listOf(0.42f, 0.8f, 1f)[flow - 2]) else if (YearMonth.from(date) == month) Look.tones.surface else Color.Transparent
                    Box(
                        Modifier.weight(1f).aspectRatio(1f).padding(2.dp).clip(RoundedCornerShape(14.dp)).background(ground)
                            .then(if (expected) Modifier.border(2.dp, Look.tones.accent, RoundedCornerShape(14.dp)) else Modifier)
                            .clickable(enabled = onDay != null && date <= now, role = Role.Button) { onDay?.invoke(day) }
                            .semantics { contentDescription = words },
                    ) {
                        Text(
                            date.dayOfMonth.toString(), style = MaterialTheme.typography.labelLarge,
                            color = if (flow >= 3) Look.tones.onAccent else if (YearMonth.from(date) == month) Look.tones.ink else Look.tones.inkSoft.copy(alpha = 0.6f),
                            modifier = Modifier.align(Alignment.Center),
                        )
                        Row(Modifier.align(Alignment.BottomCenter).padding(bottom = 5.dp), horizontalArrangement = Arrangement.spacedBy(3.dp)) {
                            if (flow == 1) Box(Modifier.size(5.dp).clip(CircleShape).background(Look.tones.accent))
                            if (fertile) Box(Modifier.size(width = 14.dp, height = 3.dp).clip(CircleShape).background(Look.of("inventory").accent))
                        }
                        if (date == now) Box(Modifier.align(Alignment.TopCenter).padding(top = 4.dp).size(5.dp).clip(CircleShape).background(if (flow >= 3) Look.tones.onAccent else Look.tones.ink))
                    }
                }
            }
        }
        FlowRow(Modifier.padding(top = Space.m), horizontalArrangement = Arrangement.spacedBy(Space.l), verticalArrangement = Arrangement.spacedBy(Space.s)) {
            Legend(stringResource(R.string.health_legend_period)) { Box(Modifier.size(14.dp).clip(RoundedCornerShape(4.dp)).background(Look.tones.accent)) }
            if (forecast != null) Legend(stringResource(R.string.health_legend_expected)) { Box(Modifier.size(14.dp).border(2.dp, Look.tones.accent, RoundedCornerShape(4.dp))) }
            if (forecast?.fertile != null) Legend(stringResource(R.string.health_legend_fertile)) { Box(Modifier.size(width = 14.dp, height = 3.dp).clip(CircleShape).background(Look.of("inventory").accent)) }
        }
    }
}

@Composable
private fun Legend(text: String, mark: @Composable () -> Unit) {
    Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(6.dp)) {
        mark()
        Text(text, style = MaterialTheme.typography.labelMedium, color = Look.tones.inkSoft)
    }
}

/** The lengths of the latest cycles, the newest first; the deep part is the period. */
@Composable
private fun PastCycles(overview: CycleOverview) {
    overview.rhythm?.let {
        Text(stringResource(R.string.health_rhythm, it.typical.toString(), it.periodDays.toString()), style = MaterialTheme.typography.bodyLarge)
    }
    val over = overview.cycles.filter { it.days != null && it.counted }.take(8)
    val most = over.maxOfOrNull { it.days!!.toInt() } ?: return
    for (cycle in over) CycleBar(cycle, most)
}

@Composable
private fun CycleBar(cycle: PastCycle, most: Int) {
    val days = cycle.days!!.toInt()
    Row(verticalAlignment = Alignment.CenterVertically, modifier = Modifier.semantics(mergeDescendants = true) {}) {
        Text(dayText(cycle.start), style = MaterialTheme.typography.labelMedium, color = Look.tones.inkSoft, modifier = Modifier.width(96.dp), maxLines = 1)
        Box(Modifier.weight(1f).height(16.dp)) {
            Box(Modifier.fillMaxWidth(days / most.toFloat()).height(16.dp).clip(RoundedCornerShape(topEnd = 5.dp, bottomEnd = 5.dp)).background(Look.tones.soft)) {
                Box(Modifier.fillMaxSize().fillMaxWidth(cycle.periodDays.toInt() / days.toFloat()).background(Look.tones.accent))
            }
        }
        Text(days.toString(), style = MaterialTheme.typography.labelLarge, modifier = Modifier.padding(start = Space.m))
    }
}

/** Everything about one day. Only what was touched is written, so two phones do not undo each other. */
@Composable
fun CycleDaySheet(scope: Scope, person: String, day: String, onDismiss: () -> Unit) {
    val held = scope.loaded(day) { core, _ -> core.cycleDays(person, day, day) } ?: return
    val entry: CycleDayInfo? = held.firstOrNull()
    val context = LocalContext.current
    var flow by rememberSaveable { mutableIntStateOf(entry?.flow?.toInt() ?: 0) }
    var symptoms by remember { mutableStateOf(entry?.symptoms.orEmpty().toSet()) }
    var mood by rememberSaveable { mutableIntStateOf(entry?.mood?.toInt() ?: 0) }
    var warm by rememberSaveable { mutableStateOf(entry?.centi?.toInt()?.takeIf { it > 0 }?.let { numberToEdit(it / 100.0, 2) }.orEmpty()) }
    var lh by rememberSaveable { mutableStateOf(entry?.lh.orEmpty()) }
    var pregnancy by rememberSaveable { mutableStateOf(entry?.pregnancy.orEmpty()) }
    var note by rememberSaveable { mutableStateOf(entry?.note.orEmpty()) }
    val centi = if (warm.isBlank()) 0 else typedNumber(warm)?.let { (it * 100).roundToInt() }
    EntrySheet(
        dayText(day), onDismiss, canSave = centi != null && (centi == 0 || centi in 3000..4500),
        onSave = {
            val draft = CycleDayDraft(
                day,
                flow.takeIf { it != (entry?.flow?.toInt() ?: 0) || entry == null }?.toUByte(),
                symptoms.toList().takeIf { symptoms != entry?.symptoms.orEmpty().toSet() },
                mood.takeIf { it != (entry?.mood?.toInt() ?: 0) }?.toUByte(),
                centi!!.takeIf { it != (entry?.centi?.toInt() ?: 0) }?.toUInt(),
                lh.takeIf { it != entry?.lh.orEmpty() }, pregnancy.takeIf { it != entry?.pregnancy.orEmpty() }, note.takeIf { it != entry?.note.orEmpty() },
            )
            val touched = listOf(draft.flow, draft.symptoms, draft.mood, draft.centi, draft.lh, draft.pregnancy, draft.note).any { it != null }
            if (touched) scope.model.change { core, _ -> core.saveCycleDay(person, draft) }
        },
        onDelete = entry?.let { { scope.model.change { core, _ -> core.deleteCycleDay(person, day) } } },
    ) {
        Choices(stringResource(R.string.health_flow)) { Flows.forEachIndexed { index, text -> Choice(stringResource(text), flow == index, { flow = index }, icon = Icons.Filled.WaterDrop.takeIf { index > 1 }) } }
        Choices(stringResource(R.string.health_feeling)) {
            for (each in remember { cycleSymptoms() }) Choice(healthText(context, "cycle", each), each in symptoms, { symptoms = if (each in symptoms) symptoms - each else symptoms + each })
        }
        Scale(stringResource(R.string.health_mood), mood, 5, stringResource(R.string.health_mood_low), stringResource(R.string.health_mood_high)) { mood = it }
        Field(warm, { warm = it }, stringResource(R.string.health_waking_temperature), keyboard = KeyboardType.Decimal, suffix = "°C")
        Test(stringResource(R.string.health_lh), lh) { lh = it }
        Test(stringResource(R.string.health_pregnancy), pregnancy) { pregnancy = it }
        Field(note, { note = it }, stringResource(R.string.health_note), lines = 2)
    }
}

@Composable
private fun Test(label: String, value: String, onChange: (String) -> Unit) {
    Choices(label) {
        for ((id, text) in listOf("positive" to R.string.health_positive, "negative" to R.string.health_negative)) Choice(stringResource(text), value == id, { onChange(if (value == id) "" else id) })
    }
}
