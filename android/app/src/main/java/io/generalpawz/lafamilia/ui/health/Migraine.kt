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
import androidx.compose.runtime.LaunchedEffect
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
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextDecoration
import androidx.compose.ui.unit.dp
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.compose.LifecycleEventEffect
import io.generalpawz.lafamilia.QuietActivity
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
import io.generalpawz.lafamilia.core.MigrainePerson
import io.generalpawz.lafamilia.core.EffectSummary
import io.generalpawz.lafamilia.core.Pain
import io.generalpawz.lafamilia.core.RunningAttack
import io.generalpawz.lafamilia.today
import io.generalpawz.lafamilia.ui.Scope
import io.generalpawz.lafamilia.ui.dayText
import io.generalpawz.lafamilia.ui.firstName
import io.generalpawz.lafamilia.ui.home.number
import io.generalpawz.lafamilia.ui.kit.Badge
import io.generalpawz.lafamilia.ui.kit.Card
import io.generalpawz.lafamilia.ui.kit.Choice
import io.generalpawz.lafamilia.ui.kit.Choices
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

/**
 * How the page reads a diary. A test stands a reader's view in for it: nobody
 * who only reads is in the demo family.
 */
internal var diaryReader: (Core, String) -> Diary = { core, person -> core.diaryOf(person) }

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
    /** A day of the calendar: what is on it decides what opens. */
    data class Day(val day: LocalDate) : Open
    data class Medicine(val medicine: MigraineMedicineInfo?) : Open
    data object Print : Open
    data object TurnOff : Open
}

/** The last attacks, the days they and the medicine fell on, and what is running now. */
@OptIn(ExperimentalLayoutApi::class)
@Composable
fun Migraine(scope: Scope, at: String?) {
    if (at == "help") {
        HelpAtOnce()
        return
    }
    val context = LocalContext.current
    val me = scope.account.personId
    val chosen = rememberMigraineWhose(scope)
    val whose = chosen.whose
    // A running attack is looked at on its own screen: when that closes, the page asks again.
    var back by remember { mutableIntStateOf(0) }
    LifecycleEventEffect(Lifecycle.Event.ON_RESUME) { back++ }
    val diary = scope.loaded(whose.id, back) { core, _ -> diaryReader(core, whose.id) }
    // This phone shows a child's running attack only for keys it has checked.
    val unchecked = whose.id != me && scope.loaded(whose.id, back) { core, _ ->
        core.healthVaults().any { it.personId == whose.id && it.area == HealthArea.MIGRAINE && it.problem == null && !it.rings }
    } == true
    var month by remember { mutableStateOf(YearMonth.now()) }
    var open by remember { mutableStateOf<Open?>(null) }
    var older by remember { mutableStateOf(false) }
    val kept = (diary as? Diary.Kept)?.overview
    val write = kept?.canWrite ?: (chosen.person?.canTurnOn ?: (whose.id == me))
    val titles = listOf(if (write) R.string.health_migraine_unended else R.string.health_migraine_unended_read, R.string.health_migraine_attacks_month, R.string.health_migraine_pills_month, R.string.health_migraine_triggers_title, R.string.health_migraine_latest, R.string.health_migraine_medicines).map { stringResource(it) }
    val begin = {
        var key: String? = null
        scope.model.change(onDone = { QuietActivity.open(context, key) }) { core, _ -> key = core.migraineStart(whose.id, System.currentTimeMillis(), here(), false) }
    }
    Page(stringResource(R.string.nav_health_migraine)) {
        item(key = "whose") { whose.choose() }
        diary ?: return@Page
        if (kept == null || !kept.enabled) {
            val own = whose.id == me
            val turnOn = chosen.person?.canTurnOn ?: own
            item(key = "off") {
                Empty(
                    Icons.Outlined.Psychology, stringResource(R.string.health_migraine_off_title),
                    if (own) stringResource(R.string.health_migraine_off) else stringResource(R.string.health_migraine_child_off, scope.firstName(whose.id)) + "\n\n" + keepersText(chosen.person?.keepers.orEmpty()),
                    action = stringResource(R.string.health_migraine_on).takeIf { turnOn },
                    onAction = { scope.model.change { core, _ -> core.migraineTurnOn(whose.id, today()) } },
                )
            }
            item(key = "notice") { Notice(stringResource(if (turnOn) R.string.health_migraine_notice else R.string.health_migraine_not_on)) }
            return@Page
        }
        if (unchecked) {
            item(key = "unchecked") {
                Text(
                    stringResource(R.string.health_migraine_rings_unchecked, scope.firstName(whose.id)),
                    style = MaterialTheme.typography.bodySmall, color = Look.states.alarm.text, modifier = Modifier.padding(top = Space.s, start = Space.xs, end = Space.xs),
                )
            }
        }
        val empty = kept.attacks.isEmpty() && kept.running.isEmpty() && kept.unended.isEmpty() && kept.months.all { it.painkillerDays == 0u }
        for (each in kept.running) {
            item(key = "running-${each.key}") { Running(each, onOpen = if (write) ({ QuietActivity.open(context, each.key) }) else null) }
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
            item(key = "unended-text") { Text(stringResource(if (write) R.string.health_migraine_unended_text else R.string.health_migraine_unended_read_text), style = MaterialTheme.typography.bodyMedium, color = Look.tones.inkSoft, modifier = Modifier.fillMaxWidth().padding(bottom = Space.s, start = Space.xs)) }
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
                        MigraineMonthGrid(scope, whose.id, month, back, onMonth = { month = it }, onDay = if (write) ({ day: LocalDate -> open = Open.Day(day) }) else null)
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
            if (kept.effects.answered > 0u) item(key = "effects") { Effects(kept.effects) }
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
                QuietButton(stringResource(R.string.health_quiet_help), { scope.nav.open("health_migraine", "help") }, mood = Mood.Quiet, modifier = Touch)
            }
        }
        item(key = "notice") { Notice(stringResource(R.string.health_migraine_notice) + " " + stringResource(R.string.health_migraine_counted) + " " + stringResource(R.string.health_unreviewed)) }
        if (write) {
            item(key = "stop") {
                Box(Modifier.fillMaxWidth().padding(top = Space.s), contentAlignment = Alignment.Center) { QuietButton(stringResource(R.string.health_migraine_off_do), { open = Open.TurnOff }, mood = Mood.Quiet, modifier = Touch) }
            }
        }
    }
    when (val sheet = open) {
        is Open.Attack -> AttackSheet(scope, whose.id, sheet.attack, sheet.start, null, { open = null }, onDose = { open = Open.Dose(it) })
        is Open.Dose -> DoseSheet(scope, whose.id, sheet.dose, null) { open = null }
        is Open.Day -> if (kept != null) DayResolve(scope, whose.id, kept, sheet.day, onOpen = { open = it }, onDismiss = { open = null })
        is Open.Medicine -> MedicineSheet(scope, whose.id, sheet.medicine, null) { open = null }
        Open.Print -> PrintSheet(scope, whose.id) { open = null }
        Open.TurnOff -> Sheet(stringResource(R.string.health_migraine_off_do), onDismiss = { open = null }, save = stringResource(R.string.health_migraine_off_do), onSave = {
            open = null
            scope.model.change { core, _ -> core.migraineTurnOff(whose.id) }
        }) { Text(stringResource(R.string.health_migraine_off_text), style = MaterialTheme.typography.bodyLarge) }
        null -> {}
    }
}

/**
 * What a tap on a day of the calendar opens: the one thing that is on it (an
 * attack, or a dose that belongs to none), a new attack when there is nothing,
 * and a small sheet to choose from when there are several.
 */
@Composable
private fun DayResolve(scope: Scope, person: String, overview: MigraineOverview, day: LocalDate, onOpen: (Open) -> Unit, onDismiss: () -> Unit) {
    val doses = scope.loaded(person, day) { core, _ -> core.migraineDoses(person, day.toString(), day.toString()) } ?: return
    val attacks = (overview.attacks + overview.unended).filter { day.toString() in it.firstDay..it.lastDay }.distinctBy { it.id }
    // A dose of an attack is part of that attack's sheet.
    val inAttacks = attacks.flatMap { it.doses }.map { it.id }.toSet()
    val alone = doses.filter { it.id !in inAttacks }
    val things = attacks.size + alone.size
    if (things > 1) {
        // The sheet's title is the day: a row says the time, and what it is.
        Sheet(longDay(day), onDismiss = onDismiss) {
            val clock = { at: Long -> momentOf(at).let { timeText("%02d:%02d".format(it.hour, it.minute)) } }
            val rows = attacks.map { each -> Triple(each.start, Open.Attack(each, null), @Composable { ListRow(clock(each.start), supporting = attackLine(each), leading = { Badge(Icons.Filled.Psychology) }, onClick = { onOpen(Open.Attack(each, null)) }) }) } +
                alone.map { each -> Triple(each.at, Open.Dose(each), @Composable { ListRow(clock(each.at), supporting = doseLine(each).ifEmpty { null }, leading = { Badge(Icons.Filled.Medication) }, onClick = { onOpen(Open.Dose(each)) }) }) }
            for ((_, _, row) in rows.sortedBy { it.first }) row()
        }
    } else {
        LaunchedEffect(Unit) {
            onOpen(
                when {
                    attacks.isNotEmpty() -> Open.Attack(attacks.single(), null)
                    alone.isNotEmpty() -> Open.Dose(alone.single())
                    else -> Open.Attack(null, if (day == LocalDate.now()) System.currentTimeMillis() else millisOf(day.atTime(12, 0)))
                },
            )
        }
    }
}

@Composable
private fun Notice(text: String) {
    Text(text, style = MaterialTheme.typography.bodySmall, color = Look.tones.inkSoft, modifier = Modifier.fillMaxWidth().padding(vertical = Space.m, horizontal = Space.xs))
}

/** An attack that runs or may run: it opens the quiet screen. */
@Composable
private fun Running(running: RunningAttack, onOpen: (() -> Unit)?) {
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
            if (onOpen != null) MainButton(stringResource(R.string.health_migraine_open), onOpen)
        }
    }
}

/** One attack: when, how long, how strong. */
@Composable
private fun AttackRow(attack: AttackInfo, shape: androidx.compose.ui.graphics.Shape, onClick: (() -> Unit)?) {
    ListRow(
        momentText(attack.start), shape = shape, leading = { Badge(Icons.Filled.Psychology) }, onClick = onClick,
        supporting = attackLine(attack),
        trailing = if (attack.headacheOnly) ({ Pill(stringResource(R.string.health_migraine_legend_headache)) }) else null,
    )
}

/** How long, and how strong. */
@Composable
private fun attackLine(attack: AttackInfo): String = listOfNotNull(
    attack.minutes?.let { minutesText(it.toInt()) }
        ?: stringResource(if (attack.endUnknown) R.string.health_migraine_end_unknown_row else R.string.health_migraine_end_missing_row),
    painText(attack.pain),
).joinToString(" · ")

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

/**
 * Ticks as plain counts: ticks on attacks alone allow no comparison, so none
 * is claimed. A row is the name and "5 of 16"; a screen reader hears the
 * whole sentence.
 */
@Composable
private fun Triggers(overview: MigraineOverview) {
    val context = LocalContext.current
    Card {
        Column(Modifier.padding(Space.l), verticalArrangement = Arrangement.spacedBy(Space.s)) {
            Text(stringResource(R.string.health_migraine_triggers_text), style = MaterialTheme.typography.bodyMedium, color = Look.tones.inkSoft)
            Column {
                for (each in overview.triggers.sortedByDescending { it.attacks }) {
                    val name = healthText(context, "migraine_trigger", each.id)
                    val sentence = stringResource(R.string.health_migraine_trigger_count, name, each.attacks.toString(), overview.triggerAttacks.toString())
                    Row(
                        Modifier.fillMaxWidth().heightIn(min = 40.dp).semantics(mergeDescendants = true) { contentDescription = sentence },
                        verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(Space.m),
                    ) {
                        Text(name, style = MaterialTheme.typography.bodyLarge, modifier = Modifier.weight(1f))
                        Text(stringResource(R.string.health_migraine_trigger_of, each.attacks.toString(), overview.triggerAttacks.toString()), style = MaterialTheme.typography.bodyLarge, color = Look.tones.inkSoft)
                    }
                }
            }
            Text(stringResource(R.string.health_migraine_trigger_none), style = MaterialTheme.typography.bodyMedium, color = Look.tones.inkSoft)
        }
    }
}

/** Did the medicine help? Three numbers, and one quiet line about what is counted. Never a percentage. */
@Composable
private fun Effects(effects: EffectSummary) {
    val answers = listOf(
        R.string.health_migraine_effect_free to effects.free, R.string.health_migraine_effect_better to effects.better, R.string.health_migraine_effect_none to effects.none,
    )
    Card(Modifier.padding(top = Space.s)) {
        Column(Modifier.padding(Space.l), verticalArrangement = Arrangement.spacedBy(Space.m)) {
            Text(stringResource(R.string.health_migraine_effects_title), style = MaterialTheme.typography.titleSmall, color = Look.tones.inkSoft)
            Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(Space.s)) {
                for ((text, count) in answers) {
                    val label = stringResource(text)
                    Column(
                        Modifier.weight(1f).semantics(mergeDescendants = true) { contentDescription = "$label: $count" },
                        horizontalAlignment = Alignment.CenterHorizontally,
                    ) {
                        Text(number(count.toDouble(), 0), style = MaterialTheme.typography.displayMedium)
                        Text(label, style = MaterialTheme.typography.bodyMedium, color = Look.tones.inkSoft, textAlign = TextAlign.Center)
                    }
                }
            }
            val total = effects.answered.toInt()
            Text(pluralStringResource(R.plurals.health_migraine_effects_note, total, number(total.toDouble(), 0)), style = MaterialTheme.typography.bodySmall, color = Look.tones.inkSoft)
        }
    }
}

/** For a child whose diary is not on yet: who will look after it. */
@Composable
private fun keepersText(keepers: List<String>): String =
    if (keepers.isEmpty()) stringResource(R.string.health_migraine_child_alone)
    else pluralStringResource(R.plurals.health_migraine_child_keepers, keepers.size, keepers.joinToString(", "))

/** The people the page opens for, as the core says: oneself first, then those it can be opened or turned on for. */
private class MigraineWhose(val whose: Whose, val person: MigrainePerson?)

@Composable
private fun rememberMigraineWhose(scope: Scope): MigraineWhose {
    val me = scope.account.personId
    val asked = scope.loaded { core, _ -> core.migrainePeople() }.orEmpty()
    val people = asked.filter { it.personId == me || it.usable || it.canTurnOn }
    val wanted = scope.nav.whose ?: me
    val whose = if (people.any { it.personId == wanted } || people.isEmpty()) wanted else me
    return MigraineWhose(
        Whose(whose) {
            if (people.size > 1) {
                Choices(null, line = true) {
                    for (each in people) {
                        val label = if (each.personId == me) stringResource(R.string.health_mine) else scope.firstName(each.personId).ifEmpty { each.name }
                        Choice(label, whose == each.personId, { scope.nav.whose = each.personId })
                    }
                }
            }
        },
        people.firstOrNull { it.personId == whose },
    )
}
