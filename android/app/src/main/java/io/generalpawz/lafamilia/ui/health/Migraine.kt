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
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.Add
import androidx.compose.material.icons.filled.Info
import androidx.compose.material.icons.filled.Medication
import androidx.compose.material.icons.filled.Print
import androidx.compose.material.icons.filled.Psychology
import androidx.compose.material.icons.filled.Warning
import androidx.compose.material.icons.outlined.Psychology
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.pluralStringResource
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.style.TextDecoration
import androidx.compose.ui.unit.dp
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.compose.LifecycleEventEffect
import io.generalpawz.lafamilia.R
import io.generalpawz.lafamilia.core.AttackInfo
import io.generalpawz.lafamilia.core.AttackState
import io.generalpawz.lafamilia.core.Core
import io.generalpawz.lafamilia.core.CoreException
import io.generalpawz.lafamilia.core.HealthArea
import io.generalpawz.lafamilia.core.HealthProblem
import io.generalpawz.lafamilia.core.MigraineDoseInfo
import io.generalpawz.lafamilia.core.MigraineMedicineInfo
import io.generalpawz.lafamilia.core.MigraineMonth
import io.generalpawz.lafamilia.core.MigraineOverview
import io.generalpawz.lafamilia.core.Pain
import io.generalpawz.lafamilia.core.RunningAttack
import io.generalpawz.lafamilia.today
import io.generalpawz.lafamilia.ui.Scope
import io.generalpawz.lafamilia.ui.dayText
import io.generalpawz.lafamilia.ui.home.number
import io.generalpawz.lafamilia.ui.kit.Badge
import io.generalpawz.lafamilia.ui.kit.Card
import io.generalpawz.lafamilia.ui.kit.Empty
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
import io.generalpawz.lafamilia.ui.kit.group
import io.generalpawz.lafamilia.ui.kit.section
import io.generalpawz.lafamilia.ui.loaded
import io.generalpawz.lafamilia.ui.longDay
import io.generalpawz.lafamilia.ui.timeText
import java.time.LocalDate
import java.time.Month
import java.time.YearMonth
import java.time.format.TextStyle
import java.util.Locale

/** What the page knows of a diary: it may not even exist yet. */
internal sealed interface Diary {
    /** There is no migraine vault yet: turning the diary on makes it. */
    data object Absent : Diary

    data class Kept(val overview: MigraineOverview) : Diary
}

internal fun Core.diaryOf(person: String): Diary = try {
    Diary.Kept(migraineOverview(person, System.currentTimeMillis(), here()))
} catch (e: CoreException.Health) {
    if (e.problem == HealthProblem.NOT_ALLOWED) Diary.Absent else throw e
}

/** Every control is at least this high. */
private val Touch = Modifier.heightIn(min = 48.dp)

/** What is open in a sheet on the page. */
private sealed interface Open {
    data class Attack(val attack: AttackInfo?, val start: Long?) : Open
    data class Dose(val dose: MigraineDoseInfo?) : Open
    data class Medicine(val medicine: MigraineMedicineInfo?) : Open
    data object Print : Open
    data object TurnOff : Open
}

/** The first line of a running attack: since when, as a time of day when it is today. */
@Composable
internal fun sinceText(at: Long): String {
    val moment = momentOf(at)
    val time = timeText("%02d:%02d".format(moment.hour, moment.minute))
    return stringResource(R.string.health_migraine_since, if (moment.toLocalDate() == LocalDate.now()) time else momentText(at))
}

/** The last attacks, the days they and the medicine fell on, and what is running now. */
@OptIn(ExperimentalLayoutApi::class)
@Composable
fun Migraine(scope: Scope, at: String?) {
    if (at == "help") {
        MigraineHelp()
        return
    }
    val context = LocalContext.current
    val me = scope.account.personId
    val whose = rememberWhose(scope, HealthArea.MIGRAINE)
    // A running attack is looked at on its own screen: when that closes, the page asks again.
    var back by remember { mutableIntStateOf(0) }
    LifecycleEventEffect(Lifecycle.Event.ON_RESUME) { back++ }
    val diary = scope.loaded(whose.id, back) { core, _ -> core.diaryOf(whose.id) }
    var month by remember { mutableStateOf(YearMonth.now()) }
    var open by remember { mutableStateOf<Open?>(null) }
    var older by remember { mutableStateOf(false) }
    val kept = (diary as? Diary.Kept)?.overview
    val write = kept?.canWrite ?: (whose.id == me)
    val titles = listOf(R.string.health_migraine_unended, R.string.health_migraine_attacks_month, R.string.health_migraine_pills_month, R.string.health_migraine_triggers_title, R.string.health_migraine_latest, R.string.health_migraine_medicines).map { stringResource(it) }
    val begin = {
        var key: String? = null
        scope.model.change(onDone = { QuietDoor.open(context, key) }) { core, _ -> key = core.migraineStart(whose.id, System.currentTimeMillis(), here(), false) }
    }
    Page(stringResource(R.string.nav_health_migraine)) {
        item(key = "whose") { whose.choose() }
        diary ?: return@Page
        if (kept == null || !kept.enabled) {
            item(key = "off") {
                Empty(
                    Icons.Outlined.Psychology, stringResource(R.string.health_migraine_off_title), stringResource(R.string.health_migraine_off),
                    action = stringResource(R.string.health_migraine_on).takeIf { write },
                    onAction = { scope.model.change { core, _ -> core.migraineTurnOn(whose.id, today()) } },
                )
            }
            item(key = "notice") { Notice(stringResource(if (write) R.string.health_migraine_notice else R.string.health_migraine_not_on)) }
            return@Page
        }
        val empty = kept.attacks.isEmpty() && kept.running.isEmpty() && kept.unended.isEmpty() && kept.months.all { it.painkillerDays == 0u }
        for (each in kept.running) {
            item(key = "running-${each.key}") { Running(each, onOpen = { QuietDoor.open(context, each.key) }) }
        }
        if (empty) {
            item(key = "empty") {
                Empty(
                    Icons.Outlined.Psychology, stringResource(R.string.health_migraine_empty_title), stringResource(R.string.health_migraine_empty),
                    action = stringResource(R.string.health_migraine_start).takeIf { write }, onAction = { begin() },
                )
            }
            if (write) {
                item(key = "late") { SideButton(stringResource(R.string.health_migraine_attack_new), { open = Open.Attack(null, null) }, wide = true, icon = Icons.Filled.Add, modifier = Touch) }
            }
        } else if (write && kept.running.isEmpty()) {
            item(key = "begin") {
                Column(Modifier.padding(top = Space.m), verticalArrangement = Arrangement.spacedBy(Space.s)) {
                    MainButton(stringResource(R.string.health_migraine_start), { begin() }, icon = Icons.Filled.Psychology)
                    Text(stringResource(R.string.health_migraine_start_text), style = MaterialTheme.typography.bodyMedium, color = Look.tones.inkSoft, modifier = Modifier.padding(horizontal = Space.xs))
                }
            }
        }
        if (kept.unended.isNotEmpty()) {
            section(titles[0])
            item(key = "unended-text") { Text(stringResource(R.string.health_migraine_unended_text), style = MaterialTheme.typography.bodyMedium, color = Look.tones.inkSoft, modifier = Modifier.fillMaxWidth().padding(bottom = Space.s, start = Space.xs)) }
            group(kept.unended, key = { "unended-${it.id}" }) { each, shape ->
                AttackRow(each, shape, onClick = if (write) ({ open = Open.Attack(each, null) }) else null)
            }
        }
        val latest = kept.months.lastOrNull()
        if (latest != null && latest.headacheNote) {
            item(key = "headaches") {
                ListRow(
                    stringResource(R.string.health_migraine_many_headaches, number(latest.headacheDays.toDouble(), 0)), whole = true, leading = { Badge(Icons.Filled.Info) },
                    modifier = Modifier.padding(top = Space.m),
                )
            }
        }
        if (!empty) {
            item(key = "calendar") {
                Card(Modifier.padding(top = Space.l)) {
                    Column(Modifier.padding(Space.l)) {
                        MigraineMonthGrid(scope, whose.id, month, back, onMonth = { month = it }, onDay = if (write) ({ day: LocalDate -> open = dayOpening(kept, day) }) else null)
                    }
                }
            }
            if (kept.painkillerDaysLately > 0u) {
                item(key = "lately") { Lately(kept) }
            }
            val shownMonths = kept.months.dropWhile { it.attacks == 0u && it.painkillerDays == 0u }
            if (kept.months.sumOf { it.attacks.toInt() } >= 3 && shownMonths.size >= 2) {
                section(titles[1])
                item(key = "attack-bars") { Card { Column(Modifier.padding(Space.l)) { MonthBars(shownMonths, pills = false) } } }
                if (shownMonths.any { it.painkillerDays > 0u }) {
                    section(titles[2])
                    item(key = "pill-bars") { Card { Column(Modifier.padding(Space.l)) { MonthBars(shownMonths, pills = true) } } }
                }
            }
            if (kept.triggerAttacks >= 3u && kept.triggers.isNotEmpty()) {
                section(titles[3])
                item(key = "triggers") { Triggers(kept) }
            }
            if (kept.attacks.isNotEmpty()) {
                section(titles[4])
                val shown = if (older) kept.attacks else kept.attacks.take(5)
                group(shown, key = { "attack-${it.id}" }) { each, shape ->
                    AttackRow(each, shape, onClick = if (write) ({ open = Open.Attack(each, null) }) else null)
                }
                if (!older && kept.attacks.size > 5) {
                    item(key = "older") { SideButton(stringResource(R.string.health_migraine_older), { older = true }, wide = true, modifier = Touch.padding(top = Space.s)) }
                }
            }
        }
        if (kept.medicines.isNotEmpty() || write) {
            section(titles[5])
            group(kept.medicines, key = { "medicine-${it.id}" }) { each, shape ->
                ListRow(
                    each.name, shape = shape, leading = { Badge(Icons.Filled.Medication) },
                    supporting = listOfNotNull(each.dose.ifEmpty { null }, stringResource(R.string.health_migraine_not_counted).takeIf { !each.counts }).joinToString(" · ").ifEmpty { null },
                    onClick = if (write) ({ open = Open.Medicine(each) }) else null,
                )
            }
            if (kept.effects.answered > 0u) {
                item(key = "effects") {
                    val effects = kept.effects
                    Text(
                        stringResource(
                            R.string.health_migraine_effects, effects.answered.toString(), effects.alone.toString(), effects.free.toString(), effects.better.toString(), effects.none.toString(),
                        ),
                        style = MaterialTheme.typography.bodyMedium, color = Look.tones.inkSoft, modifier = Modifier.fillMaxWidth().padding(top = Space.s, start = Space.xs),
                    )
                }
            }
            if (write) {
                item(key = "medicine-buttons") {
                    Column(Modifier.padding(top = Space.s), verticalArrangement = Arrangement.spacedBy(Space.s)) {
                        SideButton(stringResource(R.string.health_migraine_taken), { open = Open.Dose(null) }, wide = true, icon = Icons.Filled.Medication, modifier = Touch)
                        SideButton(stringResource(R.string.health_migraine_medicine_new), { open = Open.Medicine(null) }, wide = true, icon = Icons.Filled.Add, modifier = Touch)
                    }
                }
            }
        }
        if (!empty) {
            item(key = "print") { SideButton(stringResource(R.string.health_migraine_print), { open = Open.Print }, wide = true, icon = Icons.Filled.Print, modifier = Touch.padding(top = Space.l)) }
        }
        item(key = "help") {
            Box(Modifier.fillMaxWidth(), contentAlignment = Alignment.Center) {
                QuietButton(stringResource(R.string.health_migraine_help_line), { scope.nav.open("health_migraine", "help") }, mood = Mood.Quiet, modifier = Touch)
            }
        }
        item(key = "notice") { Notice(stringResource(R.string.health_migraine_notice) + " " + stringResource(R.string.health_migraine_counted)) }
        if (write) {
            item(key = "stop") {
                Box(Modifier.fillMaxWidth().padding(top = Space.s), contentAlignment = Alignment.Center) { QuietButton(stringResource(R.string.health_migraine_off_do), { open = Open.TurnOff }, mood = Mood.Quiet, modifier = Touch) }
            }
        }
    }
    when (val sheet = open) {
        is Open.Attack -> AttackSheet(scope, whose.id, sheet.attack, sheet.start, null, { open = null }, onDose = { open = Open.Dose(it) })
        is Open.Dose -> DoseSheet(scope, whose.id, sheet.dose, null) { open = null }
        is Open.Medicine -> MedicineSheet(scope, whose.id, sheet.medicine, null) { open = null }
        Open.Print -> PrintSheet(scope, whose.id) { open = null }
        Open.TurnOff -> Sheet(stringResource(R.string.health_migraine_off_do), onDismiss = { open = null }, save = stringResource(R.string.health_migraine_off_do), onSave = {
            open = null
            scope.model.change { core, _ -> core.migraineTurnOff(whose.id) }
        }) { Text(stringResource(R.string.health_migraine_off_text), style = MaterialTheme.typography.bodyLarge) }
        null -> {}
    }
}

/** What a tap on a day of the calendar opens: the attack that covers it, or a new one on that day. */
private fun dayOpening(overview: MigraineOverview, day: LocalDate): Open.Attack {
    val found = (overview.attacks + overview.unended).firstOrNull { day.toString() in it.firstDay..it.lastDay }
    if (found != null) return Open.Attack(found, null)
    val noon = if (day == LocalDate.now()) System.currentTimeMillis() else millisOf(day.atTime(12, 0))
    return Open.Attack(null, noon)
}

@Composable
private fun Notice(text: String) {
    Text(text, style = MaterialTheme.typography.bodySmall, color = Look.tones.inkSoft, modifier = Modifier.fillMaxWidth().padding(vertical = Space.m, horizontal = Space.xs))
}

/** An attack that runs or may run: it opens the quiet screen. */
@Composable
private fun Running(running: RunningAttack, onOpen: () -> Unit) {
    val attack = running.attack
    val unsure = attack.state == AttackState.UNSURE
    Card(Modifier.padding(top = Space.m)) {
        Column(Modifier.padding(Space.l), verticalArrangement = Arrangement.spacedBy(Space.m)) {
            Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(Space.m)) {
                Badge(Icons.Filled.Psychology, size = 48.dp)
                Column(Modifier.weight(1f)) {
                    Text(if (unsure) stringResource(R.string.health_migraine_unsure) else sinceText(attack.start), style = MaterialTheme.typography.titleLarge)
                    if (unsure) Text(stringResource(R.string.health_migraine_began, momentText(attack.start)), style = MaterialTheme.typography.bodyMedium, color = Look.tones.inkSoft)
                }
            }
            if (running.long) {
                Row(horizontalArrangement = Arrangement.spacedBy(Space.s)) {
                    Icon(Icons.Filled.Warning, contentDescription = null, tint = Look.states.warn.text, modifier = Modifier.size(20.dp))
                    Text(stringResource(R.string.health_migraine_long), style = MaterialTheme.typography.bodyMedium)
                }
            }
            MainButton(stringResource(R.string.health_migraine_open), onOpen)
        }
    }
}

/** One attack: when, how long, how strong. */
@Composable
private fun AttackRow(attack: AttackInfo, shape: androidx.compose.ui.graphics.Shape, onClick: (() -> Unit)?) {
    ListRow(
        momentText(attack.start), shape = shape, leading = { Badge(Icons.Filled.Psychology) }, onClick = onClick,
        supporting = listOfNotNull(
            attack.minutes?.let { minutesText(it.toInt()) }
                ?: stringResource(if (attack.endUnknown) R.string.health_migraine_end_unknown_row else R.string.health_migraine_end_missing_row),
            painText(attack.pain),
        ).joinToString(" · "),
        trailing = if (attack.headacheOnly) ({ Pill(stringResource(R.string.health_migraine_legend_headache)) }) else null,
    )
}

@Composable
internal fun painText(pain: Pain): String? = when (pain) {
    Pain.NOT_SAID -> null
    Pain.NONE -> stringResource(R.string.health_migraine_pain_none)
    Pain.MILD -> stringResource(R.string.health_migraine_pain_mild)
    Pain.MODERATE -> stringResource(R.string.health_migraine_pain_moderate)
    Pain.SEVERE -> stringResource(R.string.health_migraine_pain_severe)
}

/**
 * A month where an attack is a filled tile, another headache an outlined
 * one and a day with medicine carries a pill: each by its shape, so that
 * the colour alone tells nothing.
 */
@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun MigraineMonthGrid(scope: Scope, person: String, month: YearMonth, back: Int, onMonth: (YearMonth) -> Unit, onDay: ((LocalDate) -> Unit)?) {
    val first = gridStart(month)
    val days = scope.loaded(person, month, back) { core, _ -> core.migraineDays(person, first.toString(), first.plusDays((GRID_DAYS - 1).toLong()).toString()) }.orEmpty().associateBy { it.day }
    val now = LocalDate.now()
    val legend = listOf(R.string.health_migraine_legend_attack, R.string.health_migraine_legend_headache, R.string.health_migraine_legend_pill).map { stringResource(it) }
    MonthGrid(month, onMonth) { date ->
        val entry = days[date.toString()]
        val inMonth = YearMonth.from(date) == month
        val migraine = entry?.migraine == true
        val headache = entry?.headache == true && !migraine
        val pill = entry?.painkiller == true
        val words = listOfNotNull(longDay(date), legend[0].takeIf { migraine }, legend[1].takeIf { headache }, legend[2].takeIf { pill }).joinToString(", ")
        val shape = RoundedCornerShape(14.dp)
        val ink = if (migraine) Look.tones.onAccent else if (inMonth) Look.tones.ink else Look.tones.inkSoft.copy(alpha = 0.6f)
        // The number, and under it a pill on days with medicine; today's number is underlined.
        Column(
            Modifier.weight(1f).heightIn(min = 48.dp).padding(2.dp).clip(shape)
                .background(if (migraine) Look.tones.accent else if (inMonth) Look.tones.surface else androidx.compose.ui.graphics.Color.Transparent)
                .then(if (headache) Modifier.border(2.dp, Look.tones.accent, shape) else Modifier)
                .clickable(enabled = onDay != null && date <= now, role = Role.Button) { onDay?.invoke(date) }
                .semantics { contentDescription = words },
            horizontalAlignment = Alignment.CenterHorizontally, verticalArrangement = Arrangement.Center,
        ) {
            Text(date.dayOfMonth.toString(), style = MaterialTheme.typography.labelLarge, color = ink, textDecoration = if (date == now) TextDecoration.Underline else null)
            if (pill) Icon(Icons.Filled.Medication, contentDescription = null, tint = ink, modifier = Modifier.size(13.dp))
        }
    }
    FlowRow(Modifier.padding(top = Space.m), horizontalArrangement = Arrangement.spacedBy(Space.l), verticalArrangement = Arrangement.spacedBy(Space.s)) {
        LegendMark(legend[0]) { Box(Modifier.size(14.dp).clip(RoundedCornerShape(4.dp)).background(Look.tones.accent)) }
        LegendMark(legend[1]) { Box(Modifier.size(14.dp).border(2.dp, Look.tones.accent, RoundedCornerShape(4.dp))) }
        LegendMark(legend[2]) { Icon(Icons.Filled.Medication, contentDescription = null, tint = Look.tones.ink, modifier = Modifier.size(15.dp)) }
    }
}

@Composable
private fun LegendMark(text: String, mark: @Composable () -> Unit) {
    Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(6.dp)) {
        mark()
        Text(text, style = MaterialTheme.typography.labelMedium, color = Look.tones.inkSoft)
    }
}

/** The days with painkillers or migraine medicine of the last 30 days, and the sentence from ten of them. */
@Composable
private fun Lately(overview: MigraineOverview) {
    val days = overview.painkillerDaysLately.toInt()
    Card(Modifier.padding(top = Space.l)) {
        Column(Modifier.padding(Space.l), verticalArrangement = Arrangement.spacedBy(Space.m)) {
            Text(stringResource(R.string.health_migraine_lately_title), style = MaterialTheme.typography.titleSmall, color = Look.tones.inkSoft)
            Figure(number(days.toDouble(), 0), pluralStringResource(R.plurals.health_migraine_lately_unit, days), stringResource(R.string.health_migraine_lately_text))
            if (overview.painkillerNote) {
                Row(horizontalArrangement = Arrangement.spacedBy(Space.s)) {
                    Icon(Icons.Filled.Info, contentDescription = null, tint = Look.tones.ink, modifier = Modifier.size(20.dp))
                    Text(stringResource(R.string.health_migraine_frequent, number(days.toDouble(), 0)), style = MaterialTheme.typography.bodyLarge)
                }
                Text(stringResource(R.string.health_migraine_thresholds), style = MaterialTheme.typography.bodyMedium, color = Look.tones.inkSoft)
            }
        }
    }
}

@Composable
private fun MonthBars(months: List<MigraineMonth>, pills: Boolean) {
    val last = months.lastIndex
    val bars = months.map { each ->
        val amount = (if (pills) each.painkillerDays else each.attacks).toInt()
        val count = if (pills) pluralStringResource(R.plurals.health_migraine_days_count, amount, number(amount.toDouble(), 0)) else pluralStringResource(R.plurals.health_migraine_attacks_count, amount, number(amount.toDouble(), 0))
        val name = Month.of(each.month.toInt()).getDisplayName(TextStyle.SHORT_STANDALONE, Locale.getDefault())
        val from = each.sinceDay?.let { stringResource(R.string.health_migraine_from_day, it.toString()) }
        Bar(name, amount, listOfNotNull(count, from).joinToString(", "))
    }
    Bars(bars, start = last)
}

/** Ticks as plain counts: ticks on attacks alone allow no comparison, so none is claimed. */
@Composable
private fun Triggers(overview: MigraineOverview) {
    val context = LocalContext.current
    Card {
        Column(Modifier.padding(Space.l), verticalArrangement = Arrangement.spacedBy(Space.s)) {
            Text(stringResource(R.string.health_migraine_triggers_text), style = MaterialTheme.typography.bodyMedium, color = Look.tones.inkSoft)
            for (each in overview.triggers.sortedByDescending { it.attacks }) {
                Text(
                    stringResource(R.string.health_migraine_trigger_count, healthText(context, "migraine_trigger", each.id), each.attacks.toString(), overview.triggerAttacks.toString()),
                    style = MaterialTheme.typography.bodyLarge,
                )
            }
            Text(stringResource(R.string.health_migraine_trigger_none), style = MaterialTheme.typography.bodyMedium, color = Look.tones.inkSoft)
        }
    }
}

/** One still page: what to do at once, and who to call. It dials nothing and does not guess the country. */
@Composable
fun MigraineHelp() {
    Page(stringResource(R.string.health_migraine_help_title)) {
        item(key = "help") {
            Card {
                Row(Modifier.padding(Space.l), horizontalArrangement = Arrangement.spacedBy(Space.m)) {
                    Icon(Icons.Filled.Warning, contentDescription = null, tint = Look.states.alarm.text, modifier = Modifier.size(28.dp))
                    Text(stringResource(R.string.health_migraine_help), style = MaterialTheme.typography.bodyLarge)
                }
            }
        }
        item(key = "urgent") { Text(stringResource(R.string.health_migraine_help_urgent), style = MaterialTheme.typography.bodyLarge, modifier = Modifier.padding(top = Space.l, start = Space.xs)) }
        item(key = "notice") { Notice(stringResource(R.string.health_migraine_notice)) }
    }
}
