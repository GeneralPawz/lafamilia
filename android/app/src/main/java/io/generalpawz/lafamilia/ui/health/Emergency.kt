package io.generalpawz.lafamilia.ui.health

import android.Manifest
import android.os.Build
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.text.selection.SelectionContainer
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.Add
import androidx.compose.material.icons.filled.Bloodtype
import androidx.compose.material.icons.filled.Call
import androidx.compose.material.icons.filled.Edit
import androidx.compose.material.icons.filled.MedicalInformation
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateListOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.saveable.listSaver
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.runtime.toMutableStateList
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.input.KeyboardType
import io.generalpawz.lafamilia.LaFamiliaApp
import io.generalpawz.lafamilia.R
import io.generalpawz.lafamilia.core.EmergencyCard
import io.generalpawz.lafamilia.core.EmergencyDraft
import io.generalpawz.lafamilia.core.EmergencyPerson
import io.generalpawz.lafamilia.core.PhoneNumber
import io.generalpawz.lafamilia.core.bloodGroups
import io.generalpawz.lafamilia.platform.EmergencyLock
import io.generalpawz.lafamilia.platform.Reminders
import io.generalpawz.lafamilia.platform.bloodText
import io.generalpawz.lafamilia.ui.Scope
import io.generalpawz.lafamilia.ui.family.dial
import io.generalpawz.lafamilia.ui.kit.Avatar
import io.generalpawz.lafamilia.ui.kit.Badge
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
import io.generalpawz.lafamilia.ui.kit.Sheet
import io.generalpawz.lafamilia.ui.kit.SideButton
import io.generalpawz.lafamilia.ui.kit.Space
import io.generalpawz.lafamilia.ui.kit.SwitchLine
import io.generalpawz.lafamilia.ui.kit.group
import io.generalpawz.lafamilia.ui.kit.section
import io.generalpawz.lafamilia.ui.loaded
import io.generalpawz.lafamilia.ui.shellProblem
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext

/**
 * The household's emergency cards. They are not sealed, so this page opens
 * without the health keys, for everybody in the family.
 */
@Composable
fun EmergencyCards(scope: Scope) {
    val context = LocalContext.current
    val people = scope.loaded { core, space -> core.emergencyCards(space) }
    var open by rememberSaveable { mutableStateOf<String?>(null) }
    var editing by rememberSaveable { mutableStateOf<String?>(null) }
    val me = scope.account.personId
    val without = stringResource(R.string.emergency_without)
    Page(stringResource(R.string.nav_health_emergency)) {
        people ?: return@Page
        val own = people.firstOrNull { it.person == me }
        val (made, missing) = people.partition { it.card != null }
        val asks = own != null && own.card == null && own.canEdit
        if (asks && made.isEmpty()) {
            item(key = "own") {
                Empty(
                    Icons.Filled.MedicalInformation, stringResource(R.string.emergency_empty_title), stringResource(R.string.emergency_empty),
                    action = stringResource(R.string.emergency_new), onAction = { editing = me },
                )
            }
        }
        group(made, key = { it.person }) { each, shape ->
            val card = each.card ?: return@group
            val first = card.contacts.firstOrNull()
            ListRow(
                each.name, shape = shape, leading = { Avatar(each.name, each.person) },
                supporting = listOf(card.allergies, card.medication, card.conditions).filter { it.isNotEmpty() }.joinToString(" · ").ifEmpty { null },
                below = bloodText(context, card.blood).ifEmpty { null }?.let { { Pill(it, Mood.Alarm, Modifier.padding(top = Space.s), icon = Icons.Filled.Bloodtype) } },
                trailing = first?.let { { RoundButton(Icons.Filled.Call, stringResource(R.string.folks_call, it.label.ifEmpty { it.number }), { dial(context, it.dial) }) } },
                onClick = { open = each.person },
            )
        }
        // Whoever looks for somebody's card finds it first; one's own can wait.
        if (asks && made.isNotEmpty()) {
            item(key = "own-later") {
                ListRow(
                    stringResource(R.string.emergency_empty_title), supporting = stringResource(R.string.emergency_empty), whole = true,
                    leading = { Badge(Icons.Filled.MedicalInformation) },
                    below = { SideButton(stringResource(R.string.emergency_new), { editing = me }, modifier = Modifier.padding(top = Space.s)) },
                    modifier = Modifier.padding(top = Space.m),
                )
            }
        }
        val rest = missing.filter { it.person != me || !it.canEdit }
        if (rest.isNotEmpty()) section(without)
        group(rest, key = { it.person }) { each, shape ->
            ListRow(
                each.name, shape = shape, leading = { Avatar(each.name, each.person) }, quiet = !each.canEdit,
                trailing = if (each.canEdit) ({ RoundButton(Icons.Filled.Add, stringResource(R.string.emergency_new_for, each.name), { editing = each.person }) }) else null,
                onClick = if (each.canEdit) ({ editing = each.person }) else null,
            )
        }
        item(key = "who") { Readers() }
    }
    val shown = people?.firstOrNull { it.person == open }
    shown?.card?.let { card -> CardSheet(shown, card, own = shown.person == me, onEdit = { editing = shown.person; open = null }) { open = null } }
    people?.firstOrNull { it.person == editing }?.let { EditSheet(scope, it) { editing = null } }
}

/** Who can read a card. It stands wherever one is made. */
@Composable
private fun Readers() = Text(
    stringResource(R.string.emergency_readers), style = MaterialTheme.typography.bodySmall, color = Look.tones.inkSoft,
    modifier = Modifier.fillMaxWidth().padding(vertical = Space.m, horizontal = Space.xs),
)

@Composable
private fun CardSheet(whose: EmergencyPerson, card: EmergencyCard, own: Boolean, onEdit: () -> Unit, onDismiss: () -> Unit) {
    val context = LocalContext.current
    Sheet(
        whose.name, onDismiss,
        tool = if (whose.canEdit) ({ RoundButton(Icons.Filled.Edit, stringResource(R.string.shell_edit), onEdit) }) else null,
    ) {
        val blood = bloodText(context, card.blood)
        if (blood.isNotEmpty()) Pill("${stringResource(R.string.emergency_blood)} $blood", Mood.Alarm, icon = Icons.Filled.Bloodtype)
        Said(R.string.emergency_allergies, card.allergies)
        Said(R.string.emergency_medication, card.medication)
        Said(R.string.emergency_conditions, card.conditions)
        for (each in card.contacts) PickLine(Icons.Filled.Call, each.label.ifEmpty { stringResource(R.string.emergency_call) }, each.number, { dial(context, each.dial) })
        Said(R.string.emergency_doctor, card.doctor)
        Said(R.string.emergency_note, card.note)
        if (own) LockScreen()
    }
}

/** A part of the card, large enough to read at arm's length. What is not filled in is not mentioned. */
@Composable
private fun Said(label: Int, text: String) {
    if (text.isEmpty()) return
    Column {
        Text(stringResource(label), style = MaterialTheme.typography.labelLarge, color = Look.tones.inkSoft)
        SelectionContainer { Text(text, style = MaterialTheme.typography.titleLarge, color = Look.tones.ink) }
    }
}

/** The second choice: the card on the lock screen of this phone. */
@Composable
private fun LockScreen() {
    val context = LocalContext.current
    val work = rememberCoroutineScope()
    var on by remember { mutableStateOf(EmergencyLock.isOn(context) && Reminders.allowed(context)) }
    var refused by remember { mutableStateOf(false) }
    fun turn(to: Boolean) {
        val app = context.applicationContext as LaFamiliaApp
        refused = to && !Reminders.allowed(context)
        on = to && !refused
        val now = on
        work.launch { withContext(Dispatchers.IO) { EmergencyLock.set(app, app.core, now) } }
    }
    val ask = rememberLauncherForActivityResult(ActivityResultContracts.RequestPermission()) { turn(true) }
    SwitchLine(
        stringResource(R.string.emergency_lock), on,
        { to -> if (to && Build.VERSION.SDK_INT >= 33 && !Reminders.allowed(context)) ask.launch(Manifest.permission.POST_NOTIFICATIONS) else turn(to) },
        supporting = stringResource(R.string.emergency_lock_text),
    )
    if (refused) Text(stringResource(R.string.emergency_lock_refused), style = MaterialTheme.typography.bodyMedium, color = Look.states.alarm.text)
}

@Composable
private fun EditSheet(scope: Scope, whose: EmergencyPerson, onDismiss: () -> Unit) {
    val context = LocalContext.current
    // As it was when the sheet opened: the core writes what was changed since.
    val card = remember { whose.card }
    var tried by remember { mutableStateOf(false) }
    var blood by rememberSaveable { mutableStateOf(card?.blood.orEmpty()) }
    var allergies by rememberSaveable { mutableStateOf(card?.allergies.orEmpty()) }
    var medication by rememberSaveable { mutableStateOf(card?.medication.orEmpty()) }
    var conditions by rememberSaveable { mutableStateOf(card?.conditions.orEmpty()) }
    var doctor by rememberSaveable { mutableStateOf(card?.doctor.orEmpty()) }
    var note by rememberSaveable { mutableStateOf(card?.note.orEmpty()) }
    val contacts = rememberSaveable(
        saver = listSaver(save = { list -> list.flatMap { listOf(it.label, it.number) } }, restore = { kept -> kept.chunked(2).map { PhoneNumber(it[0], it[1]) }.toMutableStateList() }),
    ) {
        mutableStateListOf<PhoneNumber>().apply {
            card?.contacts?.forEach { add(PhoneNumber(it.label, it.number)) }
            if (isEmpty()) add(PhoneNumber("", ""))
        }
    }
    val numbers = contacts.filter { it.number.isNotBlank() }
    // A name without a number would be lost without a word.
    val complete = contacts.none { it.number.isBlank() && it.label.isNotBlank() }
    val says = blood.isNotEmpty() || numbers.isNotEmpty() || listOf(allergies, medication, conditions, doctor, note).any { it.isNotBlank() }
    val gone = stringResource(R.string.emergency_gone)
    Sheet(
        whose.name, onDismiss,
        save = stringResource(if (card == null) R.string.emergency_turn_on else R.string.shell_save),
        canSave = says && complete,
        onSave = {
            // What the core refuses stays on the sheet: a card is long to write again.
            tried = true
            val draft = EmergencyDraft(whose.person, blood, allergies, conditions, medication, numbers, doctor, note)
            scope.model.change(onDone = onDismiss) { core, space -> core.saveEmergencyCard(space, draft, card) }
        },
    ) {
        Text(stringResource(R.string.emergency_readers), style = MaterialTheme.typography.bodyLarge, color = Look.tones.ink)
        Field(allergies, { allergies = it }, stringResource(R.string.emergency_allergies), lines = 2)
        Field(medication, { medication = it }, stringResource(R.string.emergency_medication), lines = 2)
        Field(conditions, { conditions = it }, stringResource(R.string.emergency_conditions), lines = 2)
        Choices(stringResource(R.string.emergency_blood)) {
            for (each in remember { bloodGroups() }) Choice(bloodText(context, each), blood == each, { blood = if (blood == each) "" else each })
        }
        for (index in contacts.indices) {
            Column(verticalArrangement = Arrangement.spacedBy(Space.s)) {
                Field(contacts[index].label, { contacts[index] = contacts[index].copy(label = it) }, stringResource(R.string.emergency_call))
                Field(
                    contacts[index].number, { contacts[index] = contacts[index].copy(number = it) }, stringResource(R.string.folks_phone),
                    keyboard = KeyboardType.Phone, leading = Icons.Filled.Call,
                )
            }
        }
        if (contacts.size < 4 && contacts.all { it.number.isNotBlank() }) SideButton(stringResource(R.string.emergency_call_add), { contacts += PhoneNumber("", "") }, wide = true)
        Field(doctor, { doctor = it }, stringResource(R.string.emergency_doctor))
        Field(note, { note = it }, stringResource(R.string.emergency_note), lines = 2)
        if (tried) shellProblem(scope.state)?.let { Text(it, style = MaterialTheme.typography.bodyMedium, color = Look.states.alarm.text) }
        if (card != null) {
            SideButton(
                stringResource(R.string.emergency_turn_off),
                {
                    onDismiss()
                    scope.model.change(gone) { core, space -> core.deleteEmergencyCard(space, whose.person) }
                },
                wide = true,
            )
            Text(stringResource(R.string.emergency_turn_off_text), style = MaterialTheme.typography.bodySmall, color = Look.tones.inkSoft)
        }
    }
}
