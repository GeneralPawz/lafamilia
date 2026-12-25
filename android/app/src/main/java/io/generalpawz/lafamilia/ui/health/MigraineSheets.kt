package io.generalpawz.lafamilia.ui.health

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.clickable
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.Medication
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableLongStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.unit.dp
import io.generalpawz.lafamilia.R
import io.generalpawz.lafamilia.core.AttackDraft
import io.generalpawz.lafamilia.core.AttackInfo
import io.generalpawz.lafamilia.core.AttackState
import io.generalpawz.lafamilia.core.Effect
import io.generalpawz.lafamilia.core.MedicineIdea
import io.generalpawz.lafamilia.core.MigraineDoseDraft
import io.generalpawz.lafamilia.core.MigraineDoseInfo
import io.generalpawz.lafamilia.core.MigraineMedicineDraft
import io.generalpawz.lafamilia.core.MigraineMedicineInfo
import io.generalpawz.lafamilia.core.Pain
import io.generalpawz.lafamilia.core.Said
import io.generalpawz.lafamilia.core.Side
import io.generalpawz.lafamilia.core.migraineTriggers
import io.generalpawz.lafamilia.ui.Scope
import io.generalpawz.lafamilia.ui.member
import io.generalpawz.lafamilia.ui.kit.Choice
import io.generalpawz.lafamilia.ui.kit.Choices
import io.generalpawz.lafamilia.ui.kit.Field
import io.generalpawz.lafamilia.ui.kit.Look
import io.generalpawz.lafamilia.ui.kit.Space
import io.generalpawz.lafamilia.ui.kit.SwitchLine
import io.generalpawz.lafamilia.ui.loaded
import java.time.ZoneId

private const val MINUTE = 60_000L

/** An attack may begin or end at most this far ahead of the clock: the core's own tolerance. */
private const val AHEAD = 5 * MINUTE

/** Where a finished sheet leads when it was opened from elsewhere. */
private fun Scope.toMigraine() {
    if (nav.section != "health_migraine") nav.open("health_migraine")
}

/** A choice of one: tapping the chosen one takes it back. */
@Composable
private fun <T> Pick(label: String, value: T, none: T, options: List<Pair<T, String>>, onChange: (T) -> Unit) {
    Choices(label) {
        for ((option, text) in options) Choice(text, value == option, { onChange(if (value == option) none else option) }, Modifier.heightIn(min = 48.dp))
    }
}

/** A question with two answers on one line: the label, and Yes and No at its side. */
@Composable
private fun SaidRow(label: String, value: Said, onChange: (Said) -> Unit) {
    Row(Modifier.heightIn(min = 48.dp), verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(Space.s)) {
        Text(label, style = MaterialTheme.typography.bodyLarge, modifier = Modifier.weight(1f))
        for ((answer, text) in listOf(Said.YES to R.string.health_migraine_yes, Said.NO to R.string.health_migraine_no)) {
            val word = stringResource(text)
            // By touch or by control, "Yes" alone would not say to what.
            val whole = stringResource(R.string.health_quiet_answer_for, label, word)
            Choice(word, value == answer, { onChange(if (value == answer) Said.NOT_SAID else answer) }, Modifier.heightIn(min = 48.dp).semantics { contentDescription = whole })
        }
    }
}

/**
 * An attack, noted afterwards or changed. What is not touched is not
 * written, so that two phones do not undo each other; an answer that was
 * given can be taken back to "not said", which is then written like any
 * other change.
 */
@Composable
fun AttackSheet(
    scope: Scope,
    person: String,
    attack: AttackInfo?,
    startAt: Long?,
    above: (@Composable () -> Unit)? = null,
    onDismiss: () -> Unit,
    onDose: ((MigraineDoseInfo) -> Unit)? = null,
) {
    val context = LocalContext.current
    val now = remember { System.currentTimeMillis() }
    var start by rememberSaveable { mutableLongStateOf(attack?.start ?: startAt ?: now) }
    // `null`: nothing said yet. An attack that nobody ended is not shown as still going.
    var endMode by rememberSaveable {
        mutableStateOf(
            when {
                attack == null -> null
                attack.end != null -> "time"
                attack.endUnknown -> "unknown"
                attack.state == AttackState.RUNNING || attack.state == AttackState.UNSURE -> "open"
                else -> null
            },
        )
    }
    var end by rememberSaveable { mutableLongStateOf(attack?.end ?: minOf(now, start + 120 * MINUTE)) }
    var headache by rememberSaveable { mutableStateOf(attack?.headacheOnly ?: false) }
    var pain by rememberSaveable { mutableStateOf(attack?.pain ?: Pain.NOT_SAID) }
    var side by rememberSaveable { mutableStateOf(attack?.side ?: Side.NOT_SAID) }
    var aura by rememberSaveable { mutableStateOf(attack?.aura ?: Said.NOT_SAID) }
    var nausea by rememberSaveable { mutableStateOf(attack?.nausea ?: Said.NOT_SAID) }
    var light by rememberSaveable { mutableStateOf(attack?.light ?: Said.NOT_SAID) }
    var sound by rememberSaveable { mutableStateOf(attack?.sound ?: Said.NOT_SAID) }
    var triggers by remember { mutableStateOf(attack?.triggers.orEmpty().toSet()) }
    var note by rememberSaveable { mutableStateOf(attack?.note.orEmpty()) }
    val cycle = scope.loaded(person, start) {  core, _ ->
        val day = java.time.Instant.ofEpochMilli(start).atZone(ZoneId.of(attack?.zone ?: here())).toLocalDate().toString()
        core.migraineCycleDays(person, day, day)?.firstOrNull()?.number
    }
    val over = endMode == "time"
    val timesRight = start <= now + AHEAD && (!over || (end > start && end <= now + AHEAD))
    EntrySheet(
        stringResource(if (attack == null) R.string.health_migraine_attack_new else R.string.health_migraine_attack), onDismiss, canSave = timesRight,
        onSave = {
            val had = attack
            // What was changed, taking an answer back ("not said") included; what was not touched is not written.
            fun <T> only(value: T, was: T?, none: T): T? = value.takeIf { it != (was ?: none) }
            val draft = AttackDraft(
                id = had?.id.orEmpty(),
                start = start.takeIf { had == null || it != had.start },
                end = when (endMode) {
                    "time" -> end.takeIf { had == null || it != had.end }
                    // "Not over" is said by a zero, and only where an end was said before.
                    "open", "unknown" -> 0L.takeIf { had?.end != null }
                    else -> null
                },
                endUnknown = (endMode == "unknown").takeIf { it != (had?.endUnknown ?: false) },
                zone = here().takeIf { had == null },
                headacheOnly = headache.takeIf { it != (had?.headacheOnly ?: false) },
                pain = only(pain, had?.pain, Pain.NOT_SAID),
                side = only(side, had?.side, Side.NOT_SAID),
                aura = only(aura, had?.aura, Said.NOT_SAID),
                nausea = only(nausea, had?.nausea, Said.NOT_SAID),
                light = only(light, had?.light, Said.NOT_SAID),
                sound = only(sound, had?.sound, Said.NOT_SAID),
                triggers = triggers.toList().takeIf { triggers != had?.triggers.orEmpty().toSet() },
                note = note.takeIf { it != had?.note.orEmpty() },
            )
            scope.model.change(onDone = { scope.toMigraine() }) { core, _ -> core.saveMigraineAttack(person, draft) }
        },
        onDelete = attack?.let { { scope.model.change { core, _ -> core.deleteMigraineAttack(person, it.id) } } },
        above = above,
    ) {
        MomentLine(start) { start = it }
        Choices(stringResource(R.string.health_migraine_end)) {
            val modes = listOf("open" to R.string.health_migraine_end_open, "time" to R.string.health_migraine_end_time, "unknown" to R.string.health_migraine_end_unknown)
            for ((mode, text) in modes) Choice(stringResource(text), endMode == mode, { endMode = mode }, Modifier.heightIn(min = 48.dp))
        }
        if (over) MomentLine(end) { end = it }
        if (!timesRight) Text(stringResource(R.string.health_migraine_times_wrong), style = MaterialTheme.typography.bodyMedium, color = Look.states.alarm.text)
        cycle?.let { Text(stringResource(R.string.health_migraine_cycle_day, it.toString()), style = MaterialTheme.typography.bodyMedium, color = Look.tones.inkSoft) }
        Pick(
            stringResource(R.string.health_migraine_pain), pain, Pain.NOT_SAID,
            listOf(
                Pain.NONE to stringResource(R.string.health_migraine_pain_none), Pain.MILD to stringResource(R.string.health_migraine_pain_mild),
                Pain.MODERATE to stringResource(R.string.health_migraine_pain_moderate), Pain.SEVERE to stringResource(R.string.health_migraine_pain_severe),
            ),
        ) { pain = it }
        Pick(
            stringResource(R.string.health_migraine_side), side, Side.NOT_SAID,
            listOf(Side.LEFT to stringResource(R.string.health_migraine_side_left), Side.RIGHT to stringResource(R.string.health_migraine_side_right), Side.BOTH to stringResource(R.string.health_migraine_side_both)),
        ) { side = it }
        SaidRow(stringResource(R.string.health_migraine_aura), aura) { aura = it }
        SaidRow(stringResource(R.string.health_migraine_nausea), nausea) { nausea = it }
        SaidRow(stringResource(R.string.health_migraine_light), light) { light = it }
        SaidRow(stringResource(R.string.health_migraine_sound), sound) { sound = it }
        Choices(stringResource(R.string.health_migraine_triggers_title)) {
            for (each in remember { migraineTriggers() }) {
                Choice(healthText(context, "migraine_trigger", each), each in triggers, { triggers = if (each in triggers) triggers - each else triggers + each }, Modifier.heightIn(min = 48.dp))
            }
        }
        Text(stringResource(R.string.health_migraine_triggers_text), style = MaterialTheme.typography.bodySmall, color = Look.tones.inkSoft)
        SwitchLine(stringResource(R.string.health_migraine_headache_only), headache, { headache = it })
        Field(note, { note = it }, stringResource(R.string.health_note), lines = 2)
        if (attack != null && attack.doses.isNotEmpty()) {
            Text(stringResource(R.string.health_migraine_doses_in), style = MaterialTheme.typography.titleSmall, color = Look.tones.inkSoft)
            for (dose in attack.doses) {
                Row(
                    Modifier.clickable(enabled = onDose != null, role = Role.Button) {
                        onDismiss()
                        onDose?.invoke(dose)
                    }.heightIn(min = 48.dp),
                    verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(Space.s),
                ) {
                    androidx.compose.material3.Icon(Icons.Filled.Medication, contentDescription = null, tint = Look.tones.inkSoft, modifier = Modifier.size(20.dp))
                    Text(doseText(dose), style = MaterialTheme.typography.bodyLarge)
                }
            }
        }
    }
}

/** `Ibuprofen 400 mg · Besser`: what a dose is, for a row that already has its time. */
@Composable
internal fun doseLine(dose: MigraineDoseInfo): String = listOfNotNull(
    // A dose noted without a name says so: its name is still to be added.
    listOf(dose.name, dose.dose).filter { it.isNotEmpty() }.joinToString(" ").ifEmpty { stringResource(R.string.health_migraine_paper_no_name) }, effectText(dose.effect),
).joinToString(" · ")

/** `heute, 14:30 · Ibuprofen 400 mg · Besser` */
@Composable
private fun doseText(dose: MigraineDoseInfo): String = listOfNotNull(
    momentText(dose.at), listOf(dose.name, dose.dose).filter { it.isNotEmpty() }.joinToString(" ").ifEmpty { stringResource(R.string.health_migraine_paper_no_name) }, effectText(dose.effect),
).joinToString(" · ")

@Composable
internal fun effectText(effect: Effect): String? = when (effect) {
    Effect.NOT_SAID -> null
    Effect.FREE -> stringResource(R.string.health_migraine_effect_free)
    Effect.BETTER -> stringResource(R.string.health_migraine_effect_better)
    Effect.NONE -> stringResource(R.string.health_migraine_effect_none)
}

/** A medicine taken, in an attack or without one: its time says which attack it belongs to. */
@Composable
fun DoseSheet(scope: Scope, person: String, dose: MigraineDoseInfo?, above: (@Composable () -> Unit)? = null, onDismiss: () -> Unit) {
    val medicines = scope.loaded(person) { core, _ -> core.migraineMedicines(person) }.orEmpty()
    var chosen by rememberSaveable { mutableStateOf(dose?.medicine.orEmpty()) }
    var name by rememberSaveable { mutableStateOf(if (dose?.medicine.isNullOrEmpty()) dose?.name.orEmpty() else "") }
    var amount by rememberSaveable { mutableStateOf(if (dose?.medicine.isNullOrEmpty()) dose?.dose.orEmpty() else "") }
    var counts by rememberSaveable { mutableStateOf(dose?.counts ?: true) }
    var at by rememberSaveable { mutableLongStateOf(dose?.at ?: System.currentTimeMillis()) }
    var effect by rememberSaveable { mutableStateOf(dose?.effect ?: Effect.NOT_SAID) }
    // A new dose starts with the first medicine, so that one tap on Save is enough.
    LaunchedEffect(medicines) { if (dose == null && chosen.isEmpty() && medicines.isNotEmpty()) chosen = medicines.first().id }
    val known = chosen.isNotEmpty() && medicines.any { it.id == chosen }
    // A medicine that was taken away leaves its name on the old dose.
    val other = !known
    val ready = if (other) name.isNotBlank() else true
    EntrySheet(
        stringResource(R.string.health_migraine_taken), onDismiss, canSave = ready && at <= System.currentTimeMillis() + AHEAD,
        onSave = {
            val draft = MigraineDoseDraft(dose?.id.orEmpty(), if (known) chosen else "", name.trim(), amount.trim(), counts, at, dose?.zone ?: here(), effect)
            scope.model.change(onDone = { scope.toMigraine() }) { core, _ -> core.saveMigraineDose(person, draft) }
        },
        onDelete = dose?.let { { scope.model.change { core, _ -> core.deleteMigraineDose(person, it.id) } } },
        above = above,
    ) {
        Choices(stringResource(R.string.health_migraine_medicines)) {
            for (each in medicines) Choice(each.name, known && chosen == each.id, { chosen = each.id }, Modifier.heightIn(min = 48.dp))
            Choice(stringResource(R.string.health_migraine_other_medicine), other, { chosen = "" }, Modifier.heightIn(min = 48.dp))
        }
        if (other) {
            Field(name, { name = it }, stringResource(R.string.health_medication_name), first = dose == null)
            Field(amount, { amount = it }, stringResource(R.string.health_dose))
            SwitchLine(stringResource(R.string.health_migraine_counts), counts, { counts = it })
        }
        MomentLine(at) { at = it }
        Pick(
            stringResource(R.string.health_migraine_effect), effect, Effect.NOT_SAID,
            listOf(
                Effect.FREE to stringResource(R.string.health_migraine_effect_free), Effect.BETTER to stringResource(R.string.health_migraine_effect_better),
                Effect.NONE to stringResource(R.string.health_migraine_effect_none),
            ),
        ) { effect = it }
    }
}

/** A medicine of the diary. Whether it counts changes the days of old doses too. */
@Composable
fun MedicineSheet(scope: Scope, person: String, medicine: MigraineMedicineInfo?, above: (@Composable () -> Unit)? = null, onDismiss: () -> Unit) {
    val ideas: List<MedicineIdea> = if (medicine == null) scope.loaded(person) { core, _ -> core.migraineMedicineIdeas(person) }.orEmpty() else emptyList()
    var name by rememberSaveable { mutableStateOf(medicine?.name.orEmpty()) }
    var amount by rememberSaveable { mutableStateOf(medicine?.dose.orEmpty()) }
    var counts by rememberSaveable { mutableStateOf(medicine?.counts ?: true) }
    EntrySheet(
        stringResource(R.string.health_medication), onDismiss, canSave = name.isNotBlank(),
        onSave = {
            val draft = MigraineMedicineDraft(medicine?.id.orEmpty(), name.trim(), amount.trim(), counts)
            scope.model.change(onDone = { scope.toMigraine() }) { core, _ -> core.saveMigraineMedicine(person, draft) }
        },
        onDelete = medicine?.let { { scope.model.change { core, _ -> core.deleteMigraineMedicine(person, it.id) } } },
        above = above,
    ) {
        Field(name, { name = it }, stringResource(R.string.health_medication_name), first = medicine == null)
        Field(amount, { amount = it }, stringResource(R.string.health_dose))
        SwitchLine(stringResource(R.string.health_migraine_counts), counts, { counts = it })
        if (ideas.isNotEmpty()) {
            Choices(stringResource(R.string.health_migraine_ideas)) {
                for (idea in ideas) Choice(idea.name, name == idea.name, { name = idea.name; amount = idea.dose }, Modifier.heightIn(min = 48.dp))
            }
            Text(stringResource(R.string.health_migraine_ideas_text), style = MaterialTheme.typography.bodySmall, color = Look.tones.inkSoft)
        }
    }
}
