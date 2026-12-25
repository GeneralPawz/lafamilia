package io.generalpawz.lafamilia.ui.health

import android.content.Intent
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.filled.DirectionsBike
import androidx.compose.material.icons.automirrored.filled.DirectionsRun
import androidx.compose.material.icons.automirrored.filled.DirectionsWalk
import androidx.compose.material.icons.filled.Bedtime
import androidx.compose.material.icons.filled.FitnessCenter
import androidx.compose.material.icons.filled.Hiking
import androidx.compose.material.icons.filled.LocalFireDepartment
import androidx.compose.material.icons.filled.Pool
import androidx.compose.material.icons.filled.SelfImprovement
import androidx.compose.material.icons.filled.Sports
import androidx.compose.material.icons.filled.SportsSoccer
import androidx.compose.material.icons.filled.Watch
import androidx.compose.material.icons.outlined.FitnessCenter
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableLongStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.pluralStringResource
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.unit.dp
import androidx.health.connect.client.HealthConnectClient
import androidx.health.connect.client.PermissionController
import io.generalpawz.lafamilia.R
import io.generalpawz.lafamilia.core.HealthArea
import io.generalpawz.lafamilia.core.SleepDraft
import io.generalpawz.lafamilia.core.SleepInfo
import io.generalpawz.lafamilia.core.WeightDraft
import io.generalpawz.lafamilia.core.WeightInfo
import io.generalpawz.lafamilia.core.WorkoutDraft
import io.generalpawz.lafamilia.core.WorkoutInfo
import io.generalpawz.lafamilia.core.workoutSports
import io.generalpawz.lafamilia.platform.HealthConnect
import io.generalpawz.lafamilia.today
import io.generalpawz.lafamilia.ui.Scope
import io.generalpawz.lafamilia.ui.dayText
import io.generalpawz.lafamilia.ui.home.number
import io.generalpawz.lafamilia.ui.home.numberToEdit
import io.generalpawz.lafamilia.ui.home.typedNumber
import io.generalpawz.lafamilia.ui.kit.Badge
import io.generalpawz.lafamilia.ui.kit.Card
import io.generalpawz.lafamilia.ui.kit.Choice
import io.generalpawz.lafamilia.ui.kit.Choices
import io.generalpawz.lafamilia.ui.kit.Empty
import io.generalpawz.lafamilia.ui.kit.Field
import io.generalpawz.lafamilia.ui.kit.ListRow
import io.generalpawz.lafamilia.ui.kit.Look
import io.generalpawz.lafamilia.ui.kit.Mood
import io.generalpawz.lafamilia.ui.kit.Page
import io.generalpawz.lafamilia.ui.kit.Pill
import io.generalpawz.lafamilia.ui.kit.Space
import io.generalpawz.lafamilia.ui.kit.group
import io.generalpawz.lafamilia.ui.kit.section
import io.generalpawz.lafamilia.ui.loaded
import io.generalpawz.lafamilia.ui.weekdayText
import java.time.LocalDate
import java.time.LocalDateTime
import kotlin.math.abs
import kotlin.math.roundToInt

private fun sportIcon(sport: String): ImageVector = when (sport) {
    "walk" -> Icons.AutoMirrored.Filled.DirectionsWalk
    "run" -> Icons.AutoMirrored.Filled.DirectionsRun
    "cycle" -> Icons.AutoMirrored.Filled.DirectionsBike
    "swim" -> Icons.Filled.Pool
    "strength" -> Icons.Filled.FitnessCenter
    "yoga" -> Icons.Filled.SelfImprovement
    "ball" -> Icons.Filled.SportsSoccer
    "hike" -> Icons.Filled.Hiking
    else -> Icons.Filled.Sports
}

private fun kilos(grams: Int): String = number(grams / 1000.0, 1)

/** A figure that stands for itself, with a word about it. */
@Composable
internal fun Figure(value: String, unit: String, text: String?, modifier: Modifier = Modifier, side: (@Composable () -> Unit)? = null) {
    Row(modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically) {
        Column(Modifier.weight(1f)) {
            Row(verticalAlignment = Alignment.Bottom, horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                Text(value, style = MaterialTheme.typography.displayMedium)
                Text(unit, style = MaterialTheme.typography.titleMedium, color = Look.tones.inkSoft, modifier = Modifier.padding(bottom = 6.dp))
            }
            if (text != null) Text(text, style = MaterialTheme.typography.bodyMedium, color = Look.tones.inkSoft)
        }
        side?.invoke()
    }
}

/** Exercise, weight, sleep and steps of one person. */
@Composable
fun Fitness(scope: Scope) {
    val context = LocalContext.current
    val whose = rememberWhose(scope, HealthArea.FITNESS)
    val overview = scope.loaded(whose.id) { core, _ -> core.fitnessOverview(whose.id, today(), here()) }
    val workouts = scope.loaded(whose.id) { core, _ -> core.workouts(whose.id, LocalDate.now().minusDays(60).toString(), today(), here()) }
    var workout by remember { mutableStateOf<WorkoutInfo?>(null) }
    var weight by remember { mutableStateOf<WeightInfo?>(null) }
    var sleep by remember { mutableStateOf<SleepInfo?>(null) }
    val latest = stringResource(R.string.health_workouts)
    val connect = rememberConnect(scope, whose.id)
    Page(stringResource(R.string.nav_health_fitness)) {
        item(key = "whose") { whose.choose() }
        overview ?: return@Page
        val steps = overview.stepsPerDay.any { it.count > 0u }
        val lastWeight = overview.weight
        val lastSleep = overview.lastSleep
        if (workouts.isNullOrEmpty() && lastWeight == null && lastSleep == null && !steps) {
            item(key = "empty") {
                Empty(
                    Icons.Outlined.FitnessCenter, stringResource(R.string.health_fitness_empty_title), stringResource(R.string.health_fitness_empty),
                    action = stringResource(R.string.health_workout_new).takeIf { overview.canWrite }, onAction = { scope.nav.adding = "workout" },
                )
            }
            if (connect != null) item(key = "connect") { connect() }
            return@Page
        }
        item(key = "week") {
            Card(Modifier.padding(top = Space.m)) {
                Column(Modifier.padding(Space.l), verticalArrangement = Arrangement.spacedBy(Space.m)) {
                    Figure(
                        overview.weekMinutes.toString(), stringResource(R.string.health_unit_minutes), stringResource(R.string.health_this_week),
                        side = if (overview.streakWeeks > 1u) {
                            { Pill(pluralStringResource(R.plurals.health_streak, overview.streakWeeks.toInt(), overview.streakWeeks.toString()), Mood.Accent, icon = Icons.Filled.LocalFireDepartment) }
                        } else {
                            null
                        },
                    )
                    Bars(
                        overview.minutesPerDay.map { Bar(weekdayText(LocalDate.parse(it.day).dayOfWeek.value), it.minutes.toInt(), minutesText(it.minutes.toInt())) },
                        start = LocalDate.now().dayOfWeek.value - 1,
                    )
                }
            }
        }
        if (steps) {
            item(key = "steps") {
                Card(Modifier.padding(top = Space.m)) {
                    Column(Modifier.padding(Space.l), verticalArrangement = Arrangement.spacedBy(Space.m)) {
                        Figure(number(overview.stepsPerDay.last().count.toDouble()), stringResource(R.string.health_steps), stringResource(R.string.calendar_today))
                        Bars(
                            overview.stepsPerDay.map { Bar(weekdayText(LocalDate.parse(it.day).dayOfWeek.value), it.count.toInt(), number(it.count.toDouble())) },
                            start = overview.stepsPerDay.lastIndex,
                        )
                    }
                }
            }
        }
        if (lastWeight != null) {
            item(key = "weight") {
                Card(Modifier.padding(top = Space.m), onClick = { weight = lastWeight }.takeIf { overview.canWrite }) {
                    Column(Modifier.padding(Space.l), verticalArrangement = Arrangement.spacedBy(Space.m)) {
                        val change = overview.weightChangeGrams
                        Figure(
                            kilos(lastWeight.grams.toInt()), "kg",
                            when {
                                change == null -> momentText(lastWeight.at)
                                abs(change) < 100 -> stringResource(R.string.health_weight_same)
                                else -> stringResource(if (change < 0) R.string.health_weight_less else R.string.health_weight_more, kilos(abs(change)))
                            },
                        )
                        if (overview.weightSeries.size > 1) {
                            Curve(overview.weightSeries.map { Point(it.at, it.grams.toInt() / 1000f, "${kilos(it.grams.toInt())} kg · ${dayText(momentOf(it.at).toLocalDate().toString())}") })
                        }
                    }
                }
            }
        }
        if (lastSleep != null) {
            item(key = "sleep") {
                ListRow(
                    stringResource(R.string.health_slept, minutesText(lastSleep.minutes.toInt())),
                    supporting = overview.sleepAverageMinutes?.let { stringResource(R.string.health_sleep_average, minutesText(it.toInt())) },
                    leading = { Badge(Icons.Filled.Bedtime) },
                    onClick = { sleep = lastSleep }.takeIf { overview.canWrite },
                    modifier = Modifier.padding(top = Space.m),
                )
            }
        }
        if (connect != null) item(key = "connect") { connect() }
        if (!workouts.isNullOrEmpty()) {
            section(latest)
            group(workouts.sortedByDescending { it.at }, key = { it.id }) { each, shape ->
                ListRow(
                    healthText(context, "sport", each.sport),
                    supporting = listOfNotNull(
                        momentText(each.at), minutesText(each.minutes.toInt()),
                        each.metres.toInt().takeIf { it > 0 }?.let { "${number(it / 1000.0, 1)} km" },
                    ).joinToString(" · "),
                    shape = shape,
                    leading = { Badge(sportIcon(each.sport)) },
                    onClick = { workout = each }.takeIf { overview.canWrite },
                )
            }
        }
    }
    workout?.let { WorkoutSheet(scope, whose.id, it, onDismiss = { workout = null }) }
    weight?.let { WeightSheet(scope, whose.id, it, onDismiss = { weight = null }) }
    sleep?.let { SleepSheet(scope, whose.id, it, onDismiss = { sleep = null }) }
}

/**
 * Takes over what other apps have noted, each time the person opens their
 * own fitness; before they have allowed it, a row that offers to. `null`
 * where there is nothing to offer.
 */
@Composable
private fun rememberConnect(scope: Scope, person: String): (@Composable () -> Unit)? {
    val context = LocalContext.current
    val connect = remember { HealthConnect(context.applicationContext) }
    var allowed by remember { mutableStateOf<Boolean?>(null) }
    val mine = person == scope.account.personId && remember { connect.available }
    LaunchedEffect(mine, allowed) {
        if (!mine) return@LaunchedEffect
        // Another app answers here, and it may be missing, asleep or being updated.
        runCatching {
            if (connect.allowed().isEmpty()) {
                allowed = false
                return@runCatching
            }
            allowed = true
            val found = connect.read(30)
            if (found.isNotEmpty()) scope.model.take(person, found)
        }
    }
    // Android stops asking after a few times "no": then only Health Connect's own page can change it.
    var refused by rememberSaveable { mutableStateOf(false) }
    val ask = rememberLauncherForActivityResult(PermissionController.createRequestPermissionResultContract()) { granted ->
        if (granted.isNotEmpty()) allowed = true else refused = true
    }
    val settings = rememberLauncherForActivityResult(ActivityResultContracts.StartActivityForResult()) { allowed = null }
    if (!mine || allowed != false) return null
    return {
        ListRow(
            stringResource(R.string.health_connect), supporting = stringResource(if (refused) R.string.health_connect_refused else R.string.health_connect_text), whole = true,
            leading = { Badge(Icons.Filled.Watch) }, onClick = { if (refused) settings.launch(Intent(HealthConnectClient.ACTION_HEALTH_CONNECT_SETTINGS)) else ask.launch(HealthConnect.PERMISSIONS) }, modifier = Modifier.padding(top = Space.m),
        )
    }
}

@Composable
fun WorkoutSheet(scope: Scope, person: String, workout: WorkoutInfo?, above: (@Composable () -> Unit)? = null, onDismiss: () -> Unit) {
    val context = LocalContext.current
    var sport by rememberSaveable { mutableStateOf(workout?.sport ?: "run") }
    var minutes by rememberSaveable { mutableStateOf(workout?.minutes?.toString().orEmpty()) }
    var at by rememberSaveable { mutableLongStateOf(workout?.at ?: millisOf(LocalDateTime.now().minusHours(1).withMinute(0))) }
    var distance by rememberSaveable { mutableStateOf(workout?.metres?.toInt()?.takeIf { it > 0 }?.let { numberToEdit(it / 1000.0, 2) }.orEmpty()) }
    var effort by rememberSaveable { mutableIntStateOf(workout?.effort?.toInt() ?: 0) }
    var note by rememberSaveable { mutableStateOf(workout?.note.orEmpty()) }
    val long = minutes.toIntOrNull()
    val metres = if (distance.isBlank()) 0 else typedNumber(distance)?.let { (it * 1000).roundToInt() }
    EntrySheet(
        stringResource(if (workout == null) R.string.health_workout_new else R.string.health_workout), onDismiss,
        canSave = long != null && long in 1..1440 && metres != null && metres in 0..1_000_000,
        onSave = {
            val draft = WorkoutDraft(workout?.id.orEmpty(), sport, at, long!!.toUInt(), metres!!.toUInt(), workout?.kcal ?: 0u, effort.toUByte(), note, workout?.source.orEmpty())
            scope.model.change(onDone = { if (workout == null && scope.nav.section != "health_fitness") scope.nav.open("health_fitness") }) { core, _ -> core.saveWorkout(person, draft) }
        },
        onDelete = workout?.let { { scope.model.change { core, _ -> core.deleteWorkout(person, it.id) } } },
        above = above,
    ) {
        Choices(null) { for (each in remember { workoutSports() }) Choice(healthText(context, "sport", each), sport == each, { sport = each }, icon = sportIcon(each)) }
        Row(horizontalArrangement = Arrangement.spacedBy(Space.m)) {
            Field(minutes, { minutes = it.filter(Char::isDigit).take(4) }, stringResource(R.string.health_duration), Modifier.weight(1f), keyboard = KeyboardType.Number, suffix = "min", first = workout == null)
            Field(distance, { distance = it }, stringResource(R.string.health_distance), Modifier.weight(1f), keyboard = KeyboardType.Decimal, suffix = "km")
        }
        MomentLine(at) { at = it }
        Scale(stringResource(R.string.health_effort), effort, 5, stringResource(R.string.health_effort_low), stringResource(R.string.health_effort_high)) { effort = it }
        Field(note, { note = it }, stringResource(R.string.health_note), lines = 2)
    }
}

/** A few steps from little to much; the chosen one again takes the answer back. */
@Composable
internal fun Scale(label: String, value: Int, steps: Int, low: String, high: String, onChange: (Int) -> Unit) {
    Choices(label) {
        for (step in 1..steps) {
            val text = when (step) {
                1 -> "1 · $low"
                steps -> "$steps · $high"
                else -> step.toString()
            }
            Choice(text, value == step, { onChange(if (value == step) 0 else step) })
        }
    }
}

@Composable
fun WeightSheet(scope: Scope, person: String, weight: WeightInfo?, above: (@Composable () -> Unit)? = null, onDismiss: () -> Unit) {
    var kilograms by rememberSaveable { mutableStateOf(weight?.let { kilos(it.grams.toInt()) }.orEmpty()) }
    var at by rememberSaveable { mutableLongStateOf(weight?.at ?: System.currentTimeMillis()) }
    val grams = typedNumber(kilograms)?.let { (it * 1000).roundToInt() }
    EntrySheet(
        stringResource(R.string.health_weight), onDismiss, canSave = grams != null && grams in 1_000..500_000,
        onSave = {
            val draft = WeightDraft(weight?.id.orEmpty(), at, grams!!.toUInt(), weight?.note.orEmpty(), weight?.source.orEmpty())
            scope.model.change(onDone = { if (weight == null && scope.nav.section != "health_fitness") scope.nav.open("health_fitness") }) { core, _ -> core.saveWeight(person, draft) }
        },
        onDelete = weight?.let { { scope.model.change { core, _ -> core.deleteWeight(person, it.id) } } },
        above = above,
    ) {
        Field(kilograms, { kilograms = it }, stringResource(R.string.health_weight), keyboard = KeyboardType.Decimal, suffix = "kg", first = true)
        MomentLine(at) { at = it }
    }
}

@Composable
fun SleepSheet(scope: Scope, person: String, sleep: SleepInfo?, above: (@Composable () -> Unit)? = null, onDismiss: () -> Unit) {
    val morning = LocalDate.now().atTime(7, 0)
    var from by rememberSaveable { mutableLongStateOf(sleep?.from ?: millisOf(morning.minusHours(8))) }
    var to by rememberSaveable { mutableLongStateOf(sleep?.to ?: millisOf(morning)) }
    var quality by rememberSaveable { mutableIntStateOf(sleep?.quality?.toInt() ?: 0) }
    val minutes = ((to - from) / 60_000).toInt()
    EntrySheet(
        stringResource(R.string.health_sleep), onDismiss, canSave = minutes in 1..1440,
        onSave = {
            val draft = SleepDraft(sleep?.id.orEmpty(), from, to, quality.toUByte(), sleep?.source.orEmpty())
            scope.model.change(onDone = { if (sleep == null && scope.nav.section != "health_fitness") scope.nav.open("health_fitness") }) { core, _ -> core.saveSleep(person, draft) }
        },
        onDelete = sleep?.let { { scope.model.change { core, _ -> core.deleteSleep(person, it.id) } } },
        above = above,
    ) {
        Text(stringResource(R.string.health_asleep), style = MaterialTheme.typography.titleSmall, color = Look.tones.inkSoft)
        MomentLine(from) { from = it }
        Text(stringResource(R.string.health_awake), style = MaterialTheme.typography.titleSmall, color = Look.tones.inkSoft)
        MomentLine(to) { to = it }
        if (minutes in 1..1440) Pill(minutesText(minutes), Mood.Accent, icon = Icons.Filled.Bedtime)
        Scale(stringResource(R.string.health_quality), quality, 5, stringResource(R.string.health_quality_low), stringResource(R.string.health_quality_high)) { quality = it }
    }
}
