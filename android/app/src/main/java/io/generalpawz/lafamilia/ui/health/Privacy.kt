package io.generalpawz.lafamilia.ui.health

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.FavoriteBorder
import androidx.compose.material.icons.filled.FitnessCenter
import androidx.compose.material.icons.filled.Healing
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
import io.generalpawz.lafamilia.core.HealthVault
import io.generalpawz.lafamilia.core.KeyTrust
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
internal val Areas = listOf(HealthArea.FITNESS, HealthArea.ILLNESS, HealthArea.CYCLE)

@Composable
internal fun areaName(area: HealthArea): String = stringResource(
    when (area) {
        HealthArea.FITNESS -> R.string.nav_health_fitness
        HealthArea.ILLNESS -> R.string.nav_health_illness
        HealthArea.CYCLE, HealthArea.CYCLE_FORECAST -> R.string.nav_health_cycle
    },
)

internal fun areaIcon(area: HealthArea): ImageVector = when (area) {
    HealthArea.FITNESS -> Icons.Filled.FitnessCenter
    HealthArea.ILLNESS -> Icons.Filled.Healing
    HealthArea.CYCLE, HealthArea.CYCLE_FORECAST -> Icons.Filled.WaterDrop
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

/** Who may read what, and the keys that make it so. */
@Composable
fun Privacy(scope: Scope) {
    val me = scope.account.personId
    val coroutines = rememberCoroutineScope()
    var changes by remember { mutableStateOf(0) }
    val vaults = scope.loaded(changes) { core, _ -> core.healthVaults() }
    val members = scope.loaded(changes) { core, _ -> core.healthMembers() }.orEmpty()
    var sharing by remember { mutableStateOf<Pair<String, HealthArea>?>(null) }
    var checking by remember { mutableStateOf(false) }
    var newKey by remember { mutableStateOf(false) }
    var recovery by remember { mutableStateOf<String?>(null) }
    var scanned by remember { mutableStateOf<String?>(null) }
    val scanPhone = rememberScanner(stringResource(R.string.health_link_scan), onlyQr = true) { scanned = it }
    recovery?.let { key ->
        RecoveryPage(key, onDone = {
            recovery = null
            coroutines.launch { scope.model.read { core, _ -> core.healthRecoveryConfirmed() } }
        })
        return
    }
    val prefs = scope.loaded(changes) { core, _ -> core.healthPrefs() }
    fun prefer(new: HealthPrefs) {
        scope.model.change(onDone = { changes++ }) { core, _ -> core.setHealthPrefs(new) }
    }
    val here = stringResource(R.string.health_this_phone)
    val keys = stringResource(R.string.health_keys)
    val yours = stringResource(R.string.health_yours_section)
    Page(stringResource(R.string.health_privacy), subtitle = stringResource(R.string.health_privacy_text)) {
        vaults ?: return@Page
        // Oneself first, then the children one looks after.
        val owners = vaults.filter { it.canWrite && it.area != null }.map { it.personId }.distinct().sortedByDescending { it == me }
        for (owner in owners) {
            section(if (owner == me) yours else vaults.first { it.personId == owner }.name, key = owner)
            group(Areas, key = { "$owner$it" }) { area, shape ->
                val readers = members.filter { it.personId != owner && sees(vaults, owner, area, it.personId) != Sees.Nothing }
                ListRow(
                    areaName(area),
                    supporting = when {
                        readers.isNotEmpty() -> stringResource(R.string.health_also, readers.joinToString(", ") { it.name.substringBefore(' ') })
                        owner == me -> stringResource(R.string.health_only_you)
                        else -> stringResource(R.string.health_nobody_else)
                    },
                    shape = shape,
                    leading = { Badge(areaIcon(area)) },
                    trailing = { Row(horizontalArrangement = Arrangement.spacedBy((-8).dp)) { for (each in readers.take(3)) Avatar(each.name, each.personId, size = 34.dp) } },
                    onClick = { sharing = owner to area },
                )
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
    if (checking) CheckSheet(scope, members, onChange = { changes++ }, onDismiss = { checking = false })
    if (newKey) {
        Sheet(stringResource(R.string.health_new_key), onDismiss = { newKey = false }, save = stringResource(R.string.health_new_key_do), onSave = {
            newKey = false
            coroutines.launch { recovery = scope.model.read { core, _ -> core.healthNewRecoveryKey() } }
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

/** How well somebody's key is known, when there is something to say. */
@Composable
private fun TrustPill(trust: KeyTrust) = when (trust) {
    KeyTrust.VERIFIED -> Pill(stringResource(R.string.health_trust_checked), Mood.Good, icon = Icons.Filled.VerifiedUser)
    KeyTrust.CHANGED -> Pill(stringResource(R.string.health_trust_changed), Mood.Alarm)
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
        Text(stringResource(R.string.health_share_text), style = MaterialTheme.typography.bodyMedium, color = Look.tones.inkSoft)
        for (member in members.filter { it.personId != owner && it.personId != scope.account.personId }) {
            val now = sees(vaults, owner, area, member.personId)
            val can = member.trust != KeyTrust.NO_KEYS && member.trust != KeyTrust.CHANGED && busy == null
            Column(Modifier.fillMaxWidth().padding(vertical = Space.s), verticalArrangement = Arrangement.spacedBy(Space.s)) {
                Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(Space.m)) {
                    Avatar(member.name, member.personId, size = 40.dp)
                    Text(member.name, style = MaterialTheme.typography.titleMedium, modifier = Modifier.weight(1f))
                    TrustPill(member.trust)
                }
                if (member.trust == KeyTrust.CHANGED) {
                    Text(stringResource(R.string.health_changed_text, member.name.substringBefore(' ')), style = MaterialTheme.typography.bodyMedium)
                    SideButton(stringResource(R.string.health_changed_accept), {
                        coroutines.launch {
                            scope.model.read { core, _ -> core.healthAcceptKey(member.personId) }
                            onChange()
                        }
                    }, enabled = busy == null)
                } else if (member.trust != KeyTrust.NO_KEYS) {
                    Choices(null) {
                        Choice(stringResource(R.string.health_sees_nothing), now == Sees.Nothing, { if (can) set(member.personId, now, Sees.Nothing) })
                        if (area == HealthArea.CYCLE) Choice(stringResource(R.string.health_sees_forecast), now == Sees.Forecast, { if (can) set(member.personId, now, Sees.Forecast) })
                        Choice(stringResource(R.string.health_sees_all), now == Sees.Everything, { if (can) set(member.personId, now, Sees.Everything) })
                    }
                }
            }
        }
        Text(stringResource(R.string.health_unshare_text), style = MaterialTheme.typography.bodyMedium, color = Look.tones.inkSoft)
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
