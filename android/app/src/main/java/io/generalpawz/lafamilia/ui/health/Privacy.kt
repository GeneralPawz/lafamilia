package io.generalpawz.lafamilia.ui.health

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.DeleteForever
import androidx.compose.material.icons.filled.FamilyRestroom
import androidx.compose.material.icons.filled.FavoriteBorder
import androidx.compose.material.icons.filled.FitnessCenter
import androidx.compose.material.icons.filled.Healing
import androidx.compose.material.icons.filled.Psychology
import androidx.compose.material.icons.filled.Key
import androidx.compose.material.icons.filled.PhonelinkSetup
import androidx.compose.material.icons.filled.VerifiedUser
import androidx.compose.material.icons.filled.WaterDrop
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.unit.dp
import io.generalpawz.lafamilia.R
import io.generalpawz.lafamilia.core.HealthArea
import io.generalpawz.lafamilia.core.HealthMember
import io.generalpawz.lafamilia.core.HealthPrefs
import io.generalpawz.lafamilia.core.HealthProblem
import io.generalpawz.lafamilia.core.HealthVault
import io.generalpawz.lafamilia.core.KeyTrust
import io.generalpawz.lafamilia.core.MemberInfo
import io.generalpawz.lafamilia.core.MemberRole
import io.generalpawz.lafamilia.ui.Scope
import io.generalpawz.lafamilia.ui.SheetProblem
import io.generalpawz.lafamilia.ui.family.CodePicture
import io.generalpawz.lafamilia.ui.kit.Avatar
import io.generalpawz.lafamilia.ui.kit.Badge
import io.generalpawz.lafamilia.ui.kit.Choice
import io.generalpawz.lafamilia.ui.kit.Choices
import io.generalpawz.lafamilia.ui.kit.ListRow
import io.generalpawz.lafamilia.ui.kit.Look
import io.generalpawz.lafamilia.ui.kit.Mood
import io.generalpawz.lafamilia.ui.kit.Page
import io.generalpawz.lafamilia.ui.kit.Pill
import io.generalpawz.lafamilia.ui.kit.QuietButton
import io.generalpawz.lafamilia.ui.kit.Sheet
import io.generalpawz.lafamilia.ui.kit.SideButton
import io.generalpawz.lafamilia.ui.kit.Space
import io.generalpawz.lafamilia.ui.kit.SwitchLine
import io.generalpawz.lafamilia.ui.kit.group
import io.generalpawz.lafamilia.ui.kit.groupShape
import io.generalpawz.lafamilia.ui.kit.rememberScanner
import io.generalpawz.lafamilia.ui.kit.section
import io.generalpawz.lafamilia.ui.loaded
import io.generalpawz.lafamilia.ui.member
import kotlinx.coroutines.launch

/** The areas a person shares one by one. The forecast belongs to the cycle. */
internal val Areas = listOf(HealthArea.FITNESS, HealthArea.ILLNESS, HealthArea.CYCLE, HealthArea.MIGRAINE)

@Composable
internal fun areaName(area: HealthArea): String = stringResource(
    when (area) {
        HealthArea.FITNESS -> R.string.nav_health_fitness
        HealthArea.ILLNESS -> R.string.nav_health_illness
        HealthArea.CYCLE, HealthArea.CYCLE_FORECAST -> R.string.nav_health_cycle
        HealthArea.MIGRAINE -> R.string.nav_health_migraine
    },
)

internal fun areaIcon(area: HealthArea): ImageVector = when (area) {
    HealthArea.FITNESS -> Icons.Filled.FitnessCenter
    HealthArea.ILLNESS -> Icons.Filled.Healing
    HealthArea.CYCLE, HealthArea.CYCLE_FORECAST -> Icons.Filled.WaterDrop
    HealthArea.MIGRAINE -> Icons.Filled.Psychology
}

/** How much of an area somebody sees. */
private enum class Sees { Nothing, Forecast, Everything }

private fun sees(vaults: List<HealthVault>, owner: String, area: HealthArea, who: String): Sees {
    fun reads(area: HealthArea) = vaults.any { it.personId == owner && it.area == area && it.readers.any { reader -> reader.personId == who } }
    return when {
        reads(area) -> Sees.Everything
        area == HealthArea.CYCLE && reads(HealthArea.CYCLE_FORECAST) -> Sees.Forecast
        else -> Sees.Nothing
    }
}

/** Somebody who could see an area, or does. */
private class Seer(val personId: String, val name: String, val trust: KeyTrust, val key: String?, val sees: Sees, val known: Boolean = true)

/**
 * Everybody the area is about: those who hold its key first, whether or not
 * the server still names them in the household, then the other members. The
 * vault's own list decides who reads; the server could leave somebody out.
 */
private fun seers(vaults: List<HealthVault>, members: List<HealthMember>, owner: String, area: HealthArea, me: String): List<Seer> {
    val areas = if (area == HealthArea.CYCLE) setOf(area, HealthArea.CYCLE_FORECAST) else setOf(area)
    val holders = vaults.filter { it.personId == owner && it.area in areas }.flatMap { it.readers }.distinctBy { it.personId }
    val known = members.associateBy { it.personId }
    return holders.map { Seer(it.personId, it.name, known[it.personId]?.trust ?: it.trust, known[it.personId]?.key, sees(vaults, owner, area, it.personId), it.known) } +
        members.filter { member -> holders.none { it.personId == member.personId } }.map { Seer(it.personId, it.name, it.trust, it.key, Sees.Nothing) }
            .filter { it.personId != owner && it.personId != me }
}

/** Who may read what, and the keys that make it so. */
@Composable
fun Privacy(scope: Scope, readersChecked: Boolean) {
    val me = scope.account.personId
    val coroutines = rememberCoroutineScope()
    var changes by remember { mutableStateOf(0) }
    val vaults = scope.loaded(changes) { core, _ -> core.healthVaults() }
    val members = scope.loaded(changes) { core, _ -> core.healthMembers() }.orEmpty()
    var sharing by remember { mutableStateOf<Pair<String, HealthArea>?>(null) }
    var checking by remember { mutableStateOf(false) }
    // A child whose records are to be begun, or to be looked after by one more.
    var beginning by remember { mutableStateOf<MemberInfo?>(null) }
    var joining by remember { mutableStateOf<String?>(null) }
    var forgetting by remember { mutableStateOf<HealthVault?>(null) }
    var tidying by remember { mutableStateOf<HealthVault?>(null) }
    var newKey by remember { mutableStateOf(false) }
    var scanned by remember { mutableStateOf<String?>(null) }
    val scanPhone = rememberScanner(stringResource(R.string.health_link_scan), onlyQr = true) { scanned = it }
    val prefs = scope.loaded(changes) { core, _ -> core.healthPrefs() }
    fun prefer(new: HealthPrefs) {
        scope.model.change(onDone = { changes++ }) { core, _ -> core.setHealthPrefs(new) }
    }
    val here = stringResource(R.string.health_this_phone)
    val keys = stringResource(R.string.health_keys)
    val yours = stringResource(R.string.health_yours_section)
    val odd = stringResource(R.string.health_odd)
    val children = stringResource(R.string.health_children)
    val grownUp = scope.household.role == MemberRole.ADMIN || scope.household.role == MemberRole.ADULT
    Page(stringResource(R.string.health_privacy), subtitle = stringResource(R.string.health_privacy_text)) {
        vaults ?: return@Page
        if (!readersChecked) {
            item(key = "look") {
                ListRow(
                    stringResource(R.string.health_look_title), supporting = stringResource(R.string.health_readers_check), whole = true, leading = { Badge(Icons.Filled.VerifiedUser) },
                    below = {
                        SideButton(stringResource(R.string.health_looked), { scope.model.change { core, _ -> core.healthReadersChecked() } }, modifier = Modifier.padding(top = Space.s))
                    },
                    modifier = Modifier.padding(top = Space.s),
                )
            }
        }
        val strange = vaults.filter { it.odd(me) }.distinctBy { Triple(it.personId, it.problem, it.signer?.personId) }
        if (strange.isNotEmpty()) section(odd)
        group(strange, key = { "odd${it.personId}${it.problem}${it.signer?.personId}" }) { vault, shape ->
            // Which entries it is about, as far as this phone has ever opened them.
            val about = vaults.filter { it.personId == vault.personId && it.problem == vault.problem }.mapNotNull { it.area }.distinct().sorted().map { areaName(it) }.joinToString(", ")
            ListRow(
                listOf(if (vault.personId == me && about.isNotEmpty()) "" else vault.name, about).filter { it.isNotEmpty() }.joinToString(" · "),
                supporting = vault.signer?.let { signer ->
                    stringResource(if (signer.compareFirst) R.string.health_signer_compare else R.string.health_signer_ask, signer.name.substringBefore(' '), vault.name.substringBefore(' '))
                } ?: stringResource(oddText(vault, me)),
                whole = true, shape = shape, leading = { Avatar(vault.name, vault.personId) },
                below = {
                    FlowRow(Modifier.padding(top = Space.s), horizontalArrangement = Arrangement.spacedBy(Space.s)) {
                        // Another who looks after them may have erased it on purpose: so only on command.
                        if ((vault.problem == HealthProblem.MISSING || vault.problem == HealthProblem.WENT_BACK) && vault.canWrite) {
                            SideButton(stringResource(R.string.health_restore), { scope.model.follow { core, _ -> core.healthRestoreVaults(vault.personId) } })
                        }
                        // Before anything is deleted: whose entries are these?
                        vault.signer?.let { signer ->
                            if (signer.compareFirst) {
                                SideButton(stringResource(R.string.health_check), { checking = true })
                            } else {
                                SideButton(stringResource(R.string.health_signer_yes), { scope.model.change(onDone = { changes++ }) { core, _ -> core.healthAcceptKeeper(vault.personId, signer.personId) } })
                                if (!vault.erasable) QuietButton(stringResource(R.string.health_signer_no), { scope.model.change(onDone = { changes++ }) { core, _ -> core.healthDeclineKeeper(vault.personId, signer.personId) } })
                            }
                        }
                        if (vault.problem == HealthProblem.KEY_CHANGED && vault.signer == null) SideButton(stringResource(R.string.health_check), { checking = true })
                        // A key that is only on its way is no reason to delete anything.
                        if ((vault.problem in Leaves || vault.problem == HealthProblem.KEY_CHANGED) && !vault.erasable && vault.signer == null) QuietButton(stringResource(R.string.health_forget), { forgetting = vault }, mood = Mood.Alarm)
                        // The last way out for a child: gone for everybody, then set up anew.
                        if (vault.erasable) QuietButton(stringResource(R.string.health_stranded_erase), { tidying = vault }, mood = Mood.Alarm)
                    }
                },
            )
        }
        // Whoever looked after them has left the household: the admin may tidy up.
        val alone = if (scope.household.role == MemberRole.ADMIN) vaults.filter { it.stranded }.distinctBy { it.personId } else emptyList()
        if (alone.isNotEmpty() && strange.isEmpty()) section(odd)
        group(alone, key = { "alone${it.personId}" }) { vault, shape ->
            ListRow(
                vault.name, supporting = stringResource(R.string.health_stranded), whole = true, shape = shape, leading = { Avatar(vault.name, vault.personId) },
                below = { QuietButton(stringResource(R.string.health_stranded_erase), { tidying = vault }, mood = Mood.Alarm) },
            )
        }
        // Oneself first, then the children one looks after.
        val owners = vaults.filter { it.canWrite && it.area != null }.map { it.personId }.distinct().sortedByDescending { it == me }
        for (owner in owners) {
            section(if (owner == me) yours else vaults.first { it.personId == owner }.name, key = owner)
            // A person set up before the diary came may not have its vault yet; turning it on on its page makes it.
            group(Areas.filter { area -> area != HealthArea.MIGRAINE || vaults.any { it.personId == owner && it.area == area } }, key = { "$owner$it" }) { area, shape ->
                val readers = seers(vaults, members, owner, area, me).filter { it.sees != Sees.Nothing && it.personId != owner }
                // One's own areas make themselves; a child's that was erased waits for a word.
                // A row without an area may be the one that seems to be missing.
                val lacks = owner != me && vaults.none { it.personId == owner && !it.stranded && (it.area == area || it.area == null) }
                ListRow(
                    areaName(area),
                    supporting = when {
                        lacks -> stringResource(R.string.health_area_lacks)
                        readers.isNotEmpty() -> stringResource(R.string.health_also, readers.joinToString(", ") { it.name.substringBefore(' ') })
                        owner == me -> stringResource(R.string.health_only_you)
                        else -> stringResource(R.string.health_nobody_else)
                    },
                    shape = shape,
                    leading = { Badge(areaIcon(area)) },
                    trailing = { Row(horizontalArrangement = Arrangement.spacedBy((-8).dp)) { for (each in readers.take(3)) Avatar(each.name, each.personId, size = 34.dp) } },
                    onClick = {
                        if (lacks) {
                            // With whoever looks after the child's other areas, as far as their key is believed.
                            val with = vaults.filter { it.personId == owner && it.problem == null }.flatMap { it.readers }
                                .filter { it.manages && it.trust.believed }.map { it.personId }.distinct()
                            scope.model.follow { core, _ -> core.healthSetUpChild(owner, with) }
                        } else {
                            sharing = owner to area
                        }
                    },
                )
            }
            if (owner != me) {
                item(key = "guardian$owner") {
                    val keepers = vaults.filter { it.personId == owner }.flatMap { it.readers }.filter { it.manages }.distinctBy { it.personId }
                    SideButton(
                        if (keepers.isEmpty()) stringResource(R.string.health_guardian_add) else stringResource(R.string.health_guardians, keepers.joinToString(", ") { it.name.substringBefore(' ') }),
                        { joining = owner }, wide = true, icon = Icons.Filled.FamilyRestroom, modifier = Modifier.padding(top = Space.s),
                    )
                }
            }
        }
        // Children whose health the grown-ups keep: begun here, once.
        val without = scope.household.members.filter { it.role == MemberRole.CHILD && it.personId != me && vaults.none { vault -> vault.personId == it.personId && !vault.stranded } }
        if (grownUp && without.isNotEmpty()) {
            section(children)
            group(without, key = { "child${it.personId}" }) { child, shape ->
                ListRow(child.name, supporting = stringResource(R.string.health_child_begin), shape = shape, leading = { Avatar(child.name, child.personId) }, onClick = { beginning = child })
            }
        }
        if (prefs != null) {
            section(here)
            item(key = "prefs") {
                Column(verticalArrangement = Arrangement.spacedBy(Space.s)) {
                    SwitchLine(stringResource(R.string.health_ask), prefs.askToUnlock, { prefer(prefs.copy(askToUnlock = it)) }, supporting = stringResource(R.string.health_ask_text))
                    SwitchLine(stringResource(R.string.health_discreet), prefs.discreet, { prefer(prefs.copy(discreet = it)) }, supporting = stringResource(R.string.health_discreet_text))
                }
            }
        }
        section(keys)
        item(key = "check") {
            ListRow(stringResource(R.string.health_check), supporting = stringResource(R.string.health_check_text), shape = groupShape(0, 3), leading = { Badge(Icons.Filled.VerifiedUser) }, whole = true, onClick = { checking = true })
        }
        item(key = "phone") {
            ListRow(
                stringResource(R.string.health_link), supporting = stringResource(R.string.health_link_own), shape = groupShape(1, 3),
                leading = { Badge(Icons.Filled.PhonelinkSetup) }, whole = true, onClick = scanPhone, modifier = Modifier.padding(top = 3.dp),
            )
        }
        item(key = "paper") {
            ListRow(
                stringResource(R.string.health_new_key), supporting = stringResource(R.string.health_new_key_text), shape = groupShape(2, 3),
                leading = { Badge(Icons.Filled.Key) }, whole = true, onClick = { newKey = true }, modifier = Modifier.padding(top = 3.dp),
            )
        }
    }
    sharing?.let { (owner, area) ->
        ShareSheet(scope, owner, area, vaults.orEmpty(), members, onChange = { changes++ }, onDismiss = { sharing = null })
    }
    beginning?.let { child -> GuardiansSheet(scope, child.name, members, me, first = true, onDismiss = { beginning = null }) { who ->
        scope.model.follow { core, _ -> core.healthSetUpChild(child.personId, who) }
    } }
    joining?.let { child -> GuardiansSheet(scope, scope.member(child)?.name.orEmpty(), members, me, first = false, onDismiss = { joining = null }) { who ->
        scope.model.follow { core, _ -> for (each in who) core.healthAddGuardian(child, each) }
    } }
    tidying?.let { vault ->
        Sheet(stringResource(R.string.health_stranded_erase), onDismiss = { tidying = null }, save = stringResource(R.string.health_stranded_erase), onSave = {
            tidying = null
            scope.model.follow { core, _ -> core.healthEraseStranded(vault.personId) }
        }) { Text(stringResource(if (vault.erasable) R.string.health_erasable_text else R.string.health_stranded_text, vault.name.substringBefore(' ')), style = MaterialTheme.typography.bodyLarge) }
    }
    forgetting?.let { vault ->
        var person by remember(vault) { mutableStateOf(false) }
        Sheet(stringResource(R.string.health_forget), onDismiss = { forgetting = null }, save = stringResource(R.string.health_forget), onSave = {
            forgetting = null
            scope.model.follow { core, _ ->
                // The person first: then what they show next is looked at afresh.
                if (person) core.healthForgetPerson(vault.personId)
                core.healthForgetVaults(vault.personId)
            }
        }) {
            Text(stringResource(R.string.health_forget_text), style = MaterialTheme.typography.bodyLarge)
            if (vault.problem == HealthProblem.UNTRUSTED) {
                SwitchLine(stringResource(R.string.health_forget_person), person, { person = it }, supporting = stringResource(R.string.health_forget_person_text, vault.name.substringBefore(' ')))
            }
        }
    }
    if (checking) CheckSheet(scope, members, onChange = { changes++ }, onDismiss = { checking = false })
    if (newKey) {
        Sheet(stringResource(R.string.health_new_key), onDismiss = { newKey = false }, save = stringResource(R.string.health_new_key_do), onSave = {
            newKey = false
            scope.model.makeRecoveryKey { it.healthNewRecoveryKey() }
        }) { Text(stringResource(R.string.health_new_key_why), style = MaterialTheme.typography.bodyLarge) }
    }
    scanned?.let { code ->
        // Somebody else's code would hand them everything: the one moment to stop and look.
        Sheet(stringResource(R.string.health_link_question), onDismiss = { scanned = null }, save = stringResource(R.string.health_link_do), onSave = {
            scanned = null
            coroutines.launch { scope.model.read { core, _ -> core.healthApproveLink(code) } }
        }) { Text(stringResource(R.string.health_link_warning), style = MaterialTheme.typography.bodyLarge) }
    }
}

/** Where this phone may be the last to hold something, and a person decides what becomes of it. */
private val Leaves = setOf(HealthProblem.MISSING, HealthProblem.UNTRUSTED, HealthProblem.WENT_BACK)

/**
 * Whether something is wrong with a vault that a person should know of. That
 * somebody else no longer shares with [me] is not: it is theirs to decide.
 */
internal fun HealthVault.odd(me: String): Boolean = when (problem) {
    null, HealthProblem.LOCKED -> false
    HealthProblem.NOT_ALLOWED -> personId == me || canWrite
    else -> true
}

private fun oddText(vault: HealthVault, me: String): Int = when (vault.problem) {
    // Without an area this phone has only heard of it, from the phone it was linked to.
    HealthProblem.MISSING -> when {
        vault.area == null -> R.string.health_problem_missing_elsewhere
        // A child's: the server may have lost them, or another guardian has
        // taken this person out. The phone cannot tell, and says so.
        vault.personId != me -> R.string.health_problem_missing_child
        else -> R.string.health_problem_missing
    }
    HealthProblem.UNTRUSTED -> R.string.health_problem_untrusted
    HealthProblem.MORE_READERS -> R.string.health_problem_more_readers
    HealthProblem.WENT_BACK -> R.string.health_problem_back
    HealthProblem.NOT_ALLOWED, HealthProblem.NO_KEYS -> R.string.health_problem_waiting
    HealthProblem.KEY_CHANGED -> R.string.health_problem_keeper
    else -> R.string.health_problem_unreadable
}

/** Which other grown-ups look after a child's records. [first]: the records are only begun with this. */
@Composable
private fun GuardiansSheet(scope: Scope, name: String, members: List<HealthMember>, me: String, first: Boolean, onDismiss: () -> Unit, onDone: (List<String>) -> Unit) {
    var who by remember { mutableStateOf(emptySet<String>()) }
    val able = members.filter { member ->
        val role = scope.member(member.personId)?.role
        member.personId != me && (role == MemberRole.ADMIN || role == MemberRole.ADULT) && member.trust.believed
    }
    Sheet(
        stringResource(R.string.health_child_title, name.substringBefore(' ')), onDismiss,
        save = stringResource(if (first) R.string.health_start else R.string.shell_save), canSave = first || who.isNotEmpty(),
        onSave = {
            onDismiss()
            onDone(who.toList())
        },
    ) {
        Text(stringResource(R.string.health_child_text), style = MaterialTheme.typography.bodyLarge)
        if (able.isEmpty()) {
            Text(stringResource(R.string.health_child_alone), style = MaterialTheme.typography.bodyMedium, color = Look.tones.inkSoft)
        } else {
            Choices(stringResource(R.string.health_child_who)) {
                for (each in able) Choice(each.name.substringBefore(' '), each.personId in who, { who = if (each.personId in who) who - each.personId else who + each.personId }, icon = Icons.Filled.VerifiedUser.takeIf { each.trust == KeyTrust.VERIFIED })
            }
            if (able.any { it.personId in who && it.trust != KeyTrust.VERIFIED }) {
                Text(stringResource(R.string.health_child_unchecked), style = MaterialTheme.typography.bodyMedium, color = Look.states.warn.text)
            }
        }
    }
}

/** How well somebody's key is known, when there is something to say. */
/** Whether something may be shared with this key without asking first. */
private val KeyTrust.believed get() = this == KeyTrust.NEW || this == KeyTrust.UNVERIFIED || this == KeyTrust.VERIFIED

@Composable
private fun TrustPill(trust: KeyTrust) = when (trust) {
    KeyTrust.VERIFIED -> Pill(stringResource(R.string.health_trust_checked), Mood.Good, icon = Icons.Filled.VerifiedUser)
    KeyTrust.CHANGED -> Pill(stringResource(R.string.health_trust_changed), Mood.Alarm)
    KeyTrust.NEWCOMER -> Pill(stringResource(R.string.health_trust_newcomer))
    KeyTrust.NO_KEYS -> Pill(stringResource(R.string.health_trust_none))
    KeyTrust.NEW, KeyTrust.UNVERIFIED -> Pill(stringResource(R.string.health_trust_unchecked))
}

/** Who sees one area of one person, changed by a tap. */
@Composable
private fun ShareSheet(
    scope: Scope,
    owner: String,
    area: HealthArea,
    vaults: List<HealthVault>,
    members: List<HealthMember>,
    onChange: () -> Unit,
    onDismiss: () -> Unit,
) {
    val coroutines = rememberCoroutineScope()
    var busy by remember { mutableStateOf<String?>(null) }
    var erasing by remember { mutableStateOf(false) }
    fun set(who: String, before: Sees, after: Sees) {
        if (before == after || busy != null) return
        busy = who
        coroutines.launch {
            scope.model.read { core, _ ->
                // First what they get, then what is taken: taking makes new keys.
                if (after == Sees.Everything) core.healthShare(owner, area, who)
                if (after == Sees.Forecast) core.healthShare(owner, HealthArea.CYCLE_FORECAST, who)
                if (before == Sees.Everything) core.healthUnshare(owner, area, who)
                if (before == Sees.Forecast) core.healthUnshare(owner, HealthArea.CYCLE_FORECAST, who)
            }
            busy = null
            onChange()
        }
    }
    Sheet(stringResource(R.string.health_who_sees, areaName(area)), onDismiss, save = stringResource(R.string.shell_done), onSave = onDismiss) {
        SheetProblem(scope)
        Text(stringResource(if (owner == scope.account.personId) R.string.health_share_text else R.string.health_share_text_child), style = MaterialTheme.typography.bodyMedium, color = Look.tones.inkSoft)
        for (member in seers(vaults, members, owner, area, scope.account.personId).filter { it.personId != owner }) {
            val now = member.sees
            // A key that is unknown or new gets nothing. Taking away works always.
            val can = member.trust.believed && busy == null
            Column(Modifier.fillMaxWidth().padding(vertical = Space.s), verticalArrangement = Arrangement.spacedBy(Space.s)) {
                Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(Space.m)) {
                    Avatar(member.name, member.personId, size = 40.dp)
                    Text(member.name, style = MaterialTheme.typography.titleMedium, modifier = Modifier.weight(1f))
                    if (member.known) TrustPill(member.trust) else Pill(stringResource(R.string.health_not_here), Mood.Alarm)
                }
                if (member.trust == KeyTrust.CHANGED || member.trust == KeyTrust.NEWCOMER) {
                    val new = member.trust == KeyTrust.NEWCOMER
                    Text(stringResource(if (new) R.string.health_newcomer_text else R.string.health_changed_text, member.name.substringBefore(' ')), style = MaterialTheme.typography.bodyMedium)
                    SideButton(stringResource(if (new) R.string.health_newcomer_accept else R.string.health_changed_accept), {
                        coroutines.launch {
                            scope.model.read { core, _ -> member.key?.let { core.healthAcceptKey(member.personId, it) } }
                            onChange()
                        }
                    }, enabled = busy == null)
                    if (now != Sees.Nothing) SideButton(stringResource(R.string.health_take_out), { set(member.personId, now, Sees.Nothing) }, enabled = busy == null)
                } else if (member.trust == KeyTrust.NO_KEYS) {
                    if (now != Sees.Nothing) SideButton(stringResource(R.string.health_take_out), { set(member.personId, now, Sees.Nothing) }, enabled = busy == null)
                } else {
                    Choices(null) {
                        Choice(stringResource(R.string.health_sees_nothing), now == Sees.Nothing, { set(member.personId, now, Sees.Nothing) })
                        if (area == HealthArea.CYCLE) Choice(stringResource(R.string.health_sees_forecast), now == Sees.Forecast, { if (can) set(member.personId, now, Sees.Forecast) })
                        Choice(stringResource(R.string.health_sees_all), now == Sees.Everything, { if (can) set(member.personId, now, Sees.Everything) })
                    }
                }
            }
        }
        Text(stringResource(R.string.health_unshare_text), style = MaterialTheme.typography.bodyMedium, color = Look.tones.inkSoft)
        if (erasing) {
            Text(stringResource(R.string.health_erase_text), style = MaterialTheme.typography.bodyLarge)
            SideButton(stringResource(R.string.health_erase_do), {
                onDismiss()
                scope.model.follow { core, _ ->
                    core.healthDeleteVault(owner, area)
                    if (area == HealthArea.CYCLE) core.healthDeleteVault(owner, HealthArea.CYCLE_FORECAST)
                }
            }, wide = true, icon = Icons.Filled.DeleteForever)
        } else {
            QuietButton(stringResource(R.string.health_erase), { erasing = true }, mood = Mood.Alarm)
        }
    }
}

/** Two people hold their phones together once and know that nobody stands between them. */
@Composable
private fun CheckSheet(scope: Scope, members: List<HealthMember>, onChange: () -> Unit, onDismiss: () -> Unit) {
    val coroutines = rememberCoroutineScope()
    val code = scope.loaded { core, _ -> core.healthVerifyCode() }
    var checked by remember { mutableStateOf<String?>(null) }
    val scan = rememberScanner(stringResource(R.string.health_check_scan), onlyQr = true) { text ->
        coroutines.launch {
            checked = scope.model.read { core, _ -> core.healthVerify(text) }
            onChange()
        }
    }
    Sheet(stringResource(R.string.health_check), onDismiss, save = stringResource(R.string.health_check_do), onSave = scan) {
        SheetProblem(scope)
        Text(stringResource(R.string.health_check_how), style = MaterialTheme.typography.bodyLarge)
        if (code != null) Box(Modifier.fillMaxWidth(), contentAlignment = Alignment.Center) { CodePicture(code) }
        checked?.let { Pill(stringResource(R.string.health_checked, scope.member(it)?.name.orEmpty()), Mood.Good, icon = Icons.Filled.VerifiedUser) }
        for (member in members.filter { it.personId != scope.account.personId && it.trust != KeyTrust.NO_KEYS }) {
            Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(Space.m)) {
                Avatar(member.name, member.personId, size = 34.dp)
                Text(member.name, style = MaterialTheme.typography.bodyLarge, modifier = Modifier.weight(1f))
                TrustPill(member.trust)
            }
        }
    }
}
