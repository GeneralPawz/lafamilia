package io.generalpawz.lafamilia.ui.health

import androidx.compose.foundation.layout.padding
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.Key
import androidx.compose.material.icons.filled.Shield
import androidx.compose.runtime.Composable
import androidx.compose.ui.Modifier
import androidx.compose.ui.res.pluralStringResource
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.unit.dp
import io.generalpawz.lafamilia.R
import io.generalpawz.lafamilia.core.HealthArea
import io.generalpawz.lafamilia.core.HealthProblem
import io.generalpawz.lafamilia.core.HealthState
import io.generalpawz.lafamilia.today
import io.generalpawz.lafamilia.ui.Scope
import io.generalpawz.lafamilia.ui.kit.Avatar
import io.generalpawz.lafamilia.ui.kit.Badge
import io.generalpawz.lafamilia.ui.kit.ListRow
import io.generalpawz.lafamilia.ui.kit.Page
import io.generalpawz.lafamilia.ui.kit.RoundButton
import io.generalpawz.lafamilia.ui.kit.SideButton
import io.generalpawz.lafamilia.ui.kit.Space
import io.generalpawz.lafamilia.ui.kit.group
import io.generalpawz.lafamilia.ui.kit.groupShape
import io.generalpawz.lafamilia.ui.kit.section
import io.generalpawz.lafamilia.ui.loaded
import java.time.LocalDate

/** How things stand today, area by area, and what others share. */
@Composable
fun HealthOverview(scope: Scope, open: HealthState.Unlocked) {
    val me = scope.account.personId
    val fitness = scope.loaded { core, _ -> core.fitnessOverview(me, today(), here()) }
    val illness = scope.loaded { core, _ -> core.illnessOverview(me, today(), here()) }
    val cycle = scope.loaded { core, _ -> core.cycleOverview(me, today()) }
    val migraine = scope.loaded { core, _ -> core.diaryOf(me) }
    val vaults = scope.loaded { core, _ -> core.healthVaults() }.orEmpty()
    val doses = stringResource(R.string.health_doses)
    val areas = stringResource(R.string.health_areas)
    val shared = stringResource(R.string.health_shared_with_you)
    Page(
        stringResource(R.string.nav_health),
        actions = { RoundButton(Icons.Filled.Shield, stringResource(R.string.health_privacy), { scope.nav.open("health_overview", "privacy") }) },
    ) {
        if (vaults.any { it.odd(me) }) {
            item(key = "odd") {
                ListRow(
                    stringResource(R.string.health_odd), supporting = stringResource(R.string.health_odd_text), whole = true, leading = { Badge(Icons.Filled.Shield) },
                    below = { SideButton(stringResource(R.string.health_odd_look), { scope.nav.open("health_overview", "privacy") }, modifier = Modifier.padding(top = Space.s)) },
                    modifier = Modifier.padding(top = Space.s),
                )
            }
        }
        if (!open.readersChecked) {
            item(key = "look") {
                ListRow(
                    stringResource(R.string.health_look_title), supporting = stringResource(R.string.health_readers_check), whole = true, leading = { Badge(Icons.Filled.Shield) },
                    below = { SideButton(stringResource(R.string.health_privacy), { scope.nav.open("health_overview", "privacy") }, modifier = Modifier.padding(top = Space.s)) },
                    modifier = Modifier.padding(top = Space.s),
                )
            }
        }
        if (!open.recoveryConfirmed) {
            item(key = "key") {
                ListRow(
                    stringResource(R.string.health_recovery_missing_title), supporting = stringResource(R.string.health_recovery_missing), whole = true,
                    leading = { Badge(Icons.Filled.Key) },
                    below = {
                        SideButton(stringResource(R.string.health_recovery_missing_do), { scope.model.makeRecoveryKey { it.healthNewRecoveryKey() } }, modifier = Modifier.padding(top = Space.s))
                    },
                    modifier = Modifier.padding(top = Space.s),
                )
            }
        }
        if (illness != null && illness.doses.isNotEmpty()) {
            section(doses)
            doses(scope, illness.doses, illness.canWrite)
        }
        section(areas)
        item(key = "fitness") {
            ListRow(
                areaName(HealthArea.FITNESS),
                supporting = fitness?.let {
                    if (it.weekMinutes == 0u) stringResource(R.string.health_week_none) else stringResource(R.string.health_week_minutes, minutesText(it.weekMinutes.toInt()))
                },
                shape = groupShape(0, 4), leading = { Badge(areaIcon(HealthArea.FITNESS)) }, onClick = { scope.nav.open("health_fitness") },
            )
        }
        item(key = "illness") {
            val episode = illness?.episode
            ListRow(
                areaName(HealthArea.ILLNESS),
                supporting = when {
                    illness == null -> null
                    episode != null -> "${episode.name} · ${stringResource(R.string.health_day_of_illness, (LocalDate.now().toEpochDay() - LocalDate.parse(episode.from).toEpochDay() + 1).toString())}"
                    illness.visits.isNotEmpty() -> illness.visits.first().let { "${it.doctor} · ${momentText(it.at)}" }
                    illness.medications.isNotEmpty() -> pluralStringResource(R.plurals.health_medications_count, illness.medications.size, illness.medications.size.toString())
                    else -> stringResource(R.string.health_nothing_noted)
                },
                shape = groupShape(1, 4), leading = { Badge(areaIcon(HealthArea.ILLNESS)) }, onClick = { scope.nav.open("health_illness") }, modifier = Modifier.padding(top = 3.dp),
            )
        }
        item(key = "cycle") {
            ListRow(
                areaName(HealthArea.CYCLE),
                supporting = cycle?.let { if (it.enabled) forecastText(it) else stringResource(R.string.health_cycle_is_off) },
                shape = groupShape(2, 4), leading = { Badge(areaIcon(HealthArea.CYCLE)) }, onClick = { scope.nav.open("health_cycle") }, modifier = Modifier.padding(top = 3.dp),
            )
        }
        item(key = "migraine") {
            val kept = (migraine as? Diary.Kept)?.overview
            val running = kept?.running?.firstOrNull()
            ListRow(
                areaName(HealthArea.MIGRAINE),
                supporting = when {
                    migraine == null -> null
                    kept == null || !kept.enabled -> stringResource(R.string.health_migraine_is_off)
                    running != null -> sinceText(running.attack.start)
                    kept.attacks.isNotEmpty() -> kept.attacks.first().let { momentText(it.start) }
                    else -> stringResource(R.string.health_nothing_noted)
                },
                shape = groupShape(3, 4), leading = { Badge(areaIcon(HealthArea.MIGRAINE)) }, onClick = { scope.nav.open("health_migraine") }, modifier = Modifier.padding(top = 3.dp),
            )
        }
        val others = vaults.filter { it.personId != me && it.area != null && it.problem != HealthProblem.NOT_ALLOWED }.groupBy { it.personId }.toList()
        if (others.isNotEmpty()) section(shared)
        group(others, key = { it.first }) { (person, theirs), shape ->
            val seen = theirs.mapNotNull { it.area }.map { if (it == HealthArea.CYCLE_FORECAST) HealthArea.CYCLE else it }.distinct().sorted()
            ListRow(
                theirs.first().name, supporting = seen.map { areaName(it) }.joinToString(", "), shape = shape, leading = { Avatar(theirs.first().name, person) },
                onClick = {
                    scope.nav.whose = person
                    scope.nav.open(when (seen.first()) { HealthArea.FITNESS -> "health_fitness"; HealthArea.ILLNESS -> "health_illness"; HealthArea.MIGRAINE -> "health_migraine"; else -> "health_cycle" })
                },
            )
        }
    }
}
