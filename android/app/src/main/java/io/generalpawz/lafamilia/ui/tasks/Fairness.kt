package io.generalpawz.lafamilia.ui.tasks

import android.text.format.DateUtils
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.lazy.LazyListScope
import androidx.compose.foundation.lazy.LazyRow
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.Autorenew
import androidx.compose.material.icons.filled.BeachAccess
import androidx.compose.material.icons.filled.Check
import androidx.compose.material.icons.filled.Event
import androidx.compose.material.icons.filled.Star
import androidx.compose.material.icons.outlined.StarOutline
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.res.pluralStringResource
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.unit.dp
import io.generalpawz.lafamilia.R
import io.generalpawz.lafamilia.core.AwayInfo
import io.generalpawz.lafamilia.core.CheckInfo
import io.generalpawz.lafamilia.core.MemberRole
import io.generalpawz.lafamilia.core.RewardInfo
import io.generalpawz.lafamilia.today
import io.generalpawz.lafamilia.ui.Scope
import io.generalpawz.lafamilia.ui.WhoPicker
import io.generalpawz.lafamilia.ui.dayText
import io.generalpawz.lafamilia.ui.firstName
import io.generalpawz.lafamilia.ui.kit.Avatar
import io.generalpawz.lafamilia.ui.kit.Card
import io.generalpawz.lafamilia.ui.kit.Choice
import io.generalpawz.lafamilia.ui.kit.Choices
import io.generalpawz.lafamilia.ui.kit.Empty
import io.generalpawz.lafamilia.ui.kit.Field
import io.generalpawz.lafamilia.ui.kit.ListRow
import io.generalpawz.lafamilia.ui.kit.Look
import io.generalpawz.lafamilia.ui.kit.Mood
import io.generalpawz.lafamilia.ui.kit.Page
import io.generalpawz.lafamilia.ui.kit.PhotoViewer
import io.generalpawz.lafamilia.ui.kit.PickLine
import io.generalpawz.lafamilia.ui.kit.QuietButton
import io.generalpawz.lafamilia.ui.kit.Sheet
import io.generalpawz.lafamilia.ui.kit.SideButton
import io.generalpawz.lafamilia.ui.kit.Space
import io.generalpawz.lafamilia.ui.kit.Stepper
import io.generalpawz.lafamilia.ui.kit.Thumbnail
import io.generalpawz.lafamilia.ui.kit.group
import io.generalpawz.lafamilia.ui.kit.personTones
import io.generalpawz.lafamilia.ui.kit.section
import io.generalpawz.lafamilia.ui.loaded
import io.generalpawz.lafamilia.ui.member
import io.generalpawz.lafamilia.ui.stock.DayPicker
import java.time.LocalDate

/** Whether somebody decides about points and pocket money. */
val Scope.isParent: Boolean get() = household.role == MemberRole.ADMIN || household.role == MemberRole.ADULT

private fun ago(millis: Long): String =
    DateUtils.getRelativeTimeSpanString(millis, System.currentTimeMillis(), DateUtils.MINUTE_IN_MILLIS, DateUtils.FORMAT_ABBREV_RELATIVE).toString()

/** Whose turn it is next, who has done how much lately, and who is away. */
@Composable
fun Rotation(scope: Scope) {
    val everybody = scope.household.members.filter { it.role != MemberRole.GUEST }.map { it.personId }
    val turns = scope.loaded { core, space -> core.turns(space, today(), 6u) }
    val effort = scope.loaded { core, space -> core.effort(space, everybody, today()) }
    val aways = scope.loaded { core, space -> core.aways(space, today()) }
    var open by remember { mutableStateOf<String?>(null) }
    var away by remember { mutableStateOf(false) }
    val headings = listOf(R.string.tasks_next_turns, R.string.tasks_effort, R.string.tasks_away).map { stringResource(it) }
    Page(stringResource(R.string.nav_tasks_rotation)) {
        turns ?: return@Page
        if (turns.isEmpty()) {
            item(key = "empty") {
                Empty(Icons.Filled.Autorenew, stringResource(R.string.tasks_rotation_none_title), stringResource(R.string.tasks_rotation_none),
                    action = stringResource(R.string.tasks_new).takeIf { scope.canEdit }, onAction = { scope.nav.adding = "task" })
            }
        } else {
            section(headings[0])
            for (info in turns) {
                item(key = info.task) {
                    Card(Modifier.padding(bottom = Space.s), onClick = { open = info.task }) {
                        Column(Modifier.padding(vertical = Space.l)) {
                            Text(info.name, style = MaterialTheme.typography.titleMedium, modifier = Modifier.padding(horizontal = Space.l))
                            LazyRow(
                                contentPadding = PaddingValues(horizontal = Space.l),
                                horizontalArrangement = Arrangement.spacedBy(Space.l),
                                modifier = Modifier.padding(top = Space.m),
                            ) {
                                items(info.turns) { turn ->
                                    val now = turn == info.turns.first()
                                    Column(horizontalAlignment = Alignment.CenterHorizontally, verticalArrangement = Arrangement.spacedBy(5.dp)) {
                                        Avatar(scope.member(turn.person)?.name.orEmpty(), turn.person, size = if (now) 46.dp else 38.dp)
                                        Text(
                                            dayText(turn.day),
                                            style = MaterialTheme.typography.labelMedium,
                                            color = if (now) Look.tones.ink else Look.tones.inkSoft,
                                        )
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
        if (!effort.isNullOrEmpty() && effort.any { it.tasks > 0u }) {
            section(headings[1])
            item(key = "effort") {
                val most = effort.maxOf { maxOf(it.points, it.tasks) }.toFloat().coerceAtLeast(1f)
                Card {
                    Column(Modifier.padding(Space.l), verticalArrangement = Arrangement.spacedBy(Space.m)) {
                        for (each in effort.sortedByDescending { maxOf(it.points, it.tasks) }) {
                            Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(Space.m)) {
                                Avatar(scope.member(each.person)?.name.orEmpty(), each.person, size = 32.dp)
                                Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(5.dp)) {
                                    Row {
                                        Text(scope.firstName(each.person), style = MaterialTheme.typography.labelLarge, modifier = Modifier.weight(1f))
                                        Text(
                                            pluralStringResource(R.plurals.tasks_count, each.tasks.toInt(), each.tasks.toString()),
                                            style = MaterialTheme.typography.labelMedium,
                                            color = Look.tones.inkSoft,
                                        )
                                    }
                                    Box(Modifier.fillMaxWidth().height(8.dp).clip(CircleShape).background(Look.tones.raised)) {
                                        Box(
                                            Modifier.fillMaxWidth(maxOf(each.points, each.tasks).toFloat() / most).height(8.dp)
                                                .clip(CircleShape).background(personTones(each.person).accent),
                                        )
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
        section(headings[2])
        group(aways.orEmpty(), key = { it.id }) { info, shape -> AwayRow(scope, info, shape) }
        if (scope.canEdit) {
            item(key = "away") {
                SideButton(
                    stringResource(R.string.tasks_away_add), { away = true }, wide = true, icon = Icons.Filled.BeachAccess,
                    modifier = Modifier.padding(top = if (aways.isNullOrEmpty()) 0.dp else Space.s),
                )
            }
        }
    }
    open?.let { TaskSheet(scope, it, onDismiss = { open = null }) }
    if (away) AwaySheet(scope, onDismiss = { away = false })
}

@Composable
private fun AwayRow(scope: Scope, info: AwayInfo, shape: androidx.compose.ui.graphics.Shape) {
    val deleted = stringResource(R.string.tasks_away_deleted)
    ListRow(
        scope.member(info.person)?.name.orEmpty(),
        supporting = "${dayText(info.from)} – ${dayText(info.to)}",
        shape = shape,
        leading = { Avatar(scope.member(info.person)?.name.orEmpty(), info.person) },
        trailing = {
            if (scope.canEdit) {
                QuietButton(stringResource(R.string.shell_clear), {
                    scope.model.change(deleted) { core, space -> core.deleteAway(space, info.id) }
                }, mood = Mood.Quiet)
            }
        },
    )
}

@Composable
private fun AwaySheet(scope: Scope, onDismiss: () -> Unit) {
    var person by rememberSaveable { mutableStateOf(scope.account.personId) }
    var from by rememberSaveable { mutableStateOf(today()) }
    var to by rememberSaveable { mutableStateOf(LocalDate.now().plusWeeks(1).toString()) }
    var picking by remember { mutableStateOf<String?>(null) }
    Sheet(
        stringResource(R.string.tasks_away_add),
        onDismiss,
        save = stringResource(R.string.shell_save),
        canSave = to >= from,
        onSave = {
            onDismiss()
            scope.model.change { core, space -> core.saveAway(space, person, from, to) }
        },
    ) {
        Text(stringResource(R.string.tasks_away_text), style = MaterialTheme.typography.bodyLarge, color = Look.tones.inkSoft)
        WhoPicker(scope, stringResource(R.string.tasks_who), listOf(person), everybody = null, onChange = { person = it.first() }, single = true)
        PickLine(Icons.Filled.Event, stringResource(R.string.tasks_from), dayText(from), { picking = "from" })
        PickLine(Icons.Filled.Event, stringResource(R.string.tasks_to), dayText(to), { picking = "to" })
    }
    picking?.let { which ->
        DayPicker(if (which == "from") from else to, onDismiss = { picking = null }) {
            if (which == "from") {
                from = it
                if (to < it) to = it
            } else {
                to = it
            }
        }
    }
}

/** Completions that wait for a parent's word. */
@OptIn(ExperimentalLayoutApi::class)
fun LazyListScope.checks(scope: Scope, checks: List<CheckInfo>) = group(checks, key = { it.done }) { check, shape ->
    val confirmed = stringResource(R.string.tasks_confirmed, check.name)
    val refused = stringResource(R.string.tasks_refused, check.name)
    var viewing by remember { mutableStateOf(false) }
    if (viewing) PhotoViewer(scope, check.photo, onDismiss = { viewing = false })
    ListRow(
        check.name,
        supporting = "${scope.firstName(check.by)} · ${ago(check.at)}" +
            if (check.points > 0u) " · " + pluralStringResource(R.plurals.tasks_points, check.points.toInt(), check.points.toString()) else "",
        shape = shape,
        leading = { Avatar(scope.member(check.by)?.name.orEmpty(), check.by) },
        trailing = if (check.photo.isNotEmpty()) {
            {
                val look = stringResource(R.string.shell_photo_open)
                Box(Modifier.clip(RoundedCornerShape(14.dp)).clickable(role = Role.Button, onClickLabel = look) { viewing = true }) { Thumbnail(scope, check.photo, 60.dp) }
            }
        } else {
            null
        },
        below = if (scope.isParent) {
            {
                FlowRow(Modifier.padding(top = Space.s), horizontalArrangement = Arrangement.spacedBy(Space.s)) {
                    SideButton(stringResource(R.string.tasks_confirm), {
                        scope.model.change(confirmed) { core, space -> core.checkTask(space, check.done, scope.account.personId, true) }
                    }, icon = Icons.Filled.Check)
                    QuietButton(stringResource(R.string.tasks_refuse), {
                        scope.model.change(refused) { core, space -> core.checkTask(space, check.done, scope.account.personId, false) }
                    }, mood = Mood.Quiet)
                }
            }
        } else {
            null
        },
    )
}

/** Points for what was done, and what was paid out for them. */
@Composable
fun Rewards(scope: Scope) {
    val young = scope.household.members.filter { it.role == MemberRole.CHILD || it.role == MemberRole.TEEN }
    val people = (young.ifEmpty { scope.household.members.filter { it.role != MemberRole.GUEST } }).map { it.personId }
    val rewards = scope.loaded(people) { core, space -> core.rewards(space, people, today()) }
    val checks = scope.loaded { core, space -> core.toCheck(space) }
    var open by remember { mutableStateOf<String?>(null) }
    val waiting = stringResource(R.string.tasks_to_check)
    Page(stringResource(R.string.nav_tasks_rewards)) {
        rewards ?: return@Page
        if (!checks.isNullOrEmpty()) {
            section(waiting)
            checks(scope, checks)
        }
        for (each in rewards) {
            item(key = each.person) {
                val name = scope.member(each.person)?.name.orEmpty()
                val tones = personTones(each.person)
                Card(Modifier.padding(top = Space.m), onClick = { open = each.person }) {
                    Row(Modifier.padding(Space.l), verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(Space.l)) {
                        Avatar(name, each.person, size = 56.dp)
                        Column(Modifier.weight(1f)) {
                            Text(name.substringBefore(' '), style = MaterialTheme.typography.titleLarge)
                            Text(
                                pluralStringResource(R.plurals.tasks_points_week, each.week.toInt(), each.week.toString()),
                                style = MaterialTheme.typography.bodyMedium,
                                color = Look.tones.inkSoft,
                            )
                        }
                        Row(verticalAlignment = Alignment.CenterVertically) {
                            Text(each.balance.toString(), style = MaterialTheme.typography.displaySmall, color = tones.accent)
                            androidx.compose.material3.Icon(Icons.Filled.Star, contentDescription = stringResource(R.string.tasks_points_label), tint = tones.accent, modifier = Modifier.padding(start = 4.dp))
                        }
                    }
                }
            }
        }
        if (rewards.all { it.entries.isEmpty() }) {
            item(key = "empty") { Empty(Icons.Outlined.StarOutline, stringResource(R.string.tasks_rewards_none_title), stringResource(R.string.tasks_rewards_none)) }
        }
    }
    rewards?.firstOrNull { it.person == open }?.let { RewardSheet(scope, it, onDismiss = { open = null }) }
}

@Composable
private fun RewardSheet(scope: Scope, reward: RewardInfo, onDismiss: () -> Unit) {
    var points by rememberSaveable { mutableStateOf(reward.balance.coerceAtLeast(1)) }
    var bonus by rememberSaveable { mutableStateOf(false) }
    var note by rememberSaveable { mutableStateOf("") }
    val name = scope.firstName(reward.person)
    val message = stringResource(if (bonus) R.string.tasks_bonus_given else R.string.tasks_paid, name, points.toString())
    Sheet(
        name,
        onDismiss,
        save = stringResource(if (bonus) R.string.tasks_bonus else R.string.tasks_pay_out).takeIf { scope.isParent },
        canSave = bonus || points <= reward.balance,
        onSave = {
            onDismiss()
            scope.model.change(message) { core, space -> core.payOut(space, reward.person, if (bonus) -points else points, note) }
        },
    ) {
        Text(
            pluralStringResource(R.plurals.tasks_points, reward.balance, reward.balance.toString()),
            style = MaterialTheme.typography.displaySmall,
            color = personTones(reward.person).accent,
        )
        if (scope.isParent) {
            Choices(null) {
                Choice(stringResource(R.string.tasks_pay_out), !bonus, { bonus = false })
                Choice(stringResource(R.string.tasks_bonus), bonus, { bonus = true })
            }
            Row(verticalAlignment = Alignment.CenterVertically) {
                Text(stringResource(R.string.tasks_points_label), style = MaterialTheme.typography.bodyLarge, modifier = Modifier.weight(1f))
                Stepper(
                    points.toString(), stringResource(R.string.tasks_points_less), stringResource(R.string.tasks_points_more),
                    onLess = { points -= 1 }.takeIf { points > 1 }, onMore = { points += 1 },
                )
            }
            Field(note, { note = it.take(80) }, stringResource(R.string.tasks_pay_note))
        }
        for (entry in reward.entries.take(20)) {
            Row(Modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically) {
                Column(Modifier.weight(1f)) {
                    Text(entry.text.ifEmpty { stringResource(if (entry.points < 0) R.string.tasks_pay_out else R.string.tasks_bonus) }, style = MaterialTheme.typography.bodyLarge)
                    Text(ago(entry.at), style = MaterialTheme.typography.bodySmall, color = Look.tones.inkSoft)
                }
                Text(
                    if (entry.points > 0) "+${entry.points}" else entry.points.toString(),
                    style = MaterialTheme.typography.titleMedium,
                    color = if (entry.points > 0) Look.states.good.text else Look.tones.inkSoft,
                )
            }
        }
    }
}
