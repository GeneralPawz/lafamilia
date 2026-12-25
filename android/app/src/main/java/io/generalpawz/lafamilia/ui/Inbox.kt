package io.generalpawz.lafamilia.ui

import androidx.activity.compose.LocalActivity
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.filled.Logout
import androidx.compose.material.icons.filled.CloudDone
import androidx.compose.material.icons.filled.CloudOff
import androidx.compose.material.icons.filled.CloudSync
import androidx.compose.material.icons.filled.Dns
import androidx.compose.material.icons.filled.GridView
import androidx.compose.material.icons.filled.NotificationsActive
import androidx.compose.material.icons.outlined.Inbox
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Switch
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.pluralStringResource
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.unit.dp
import io.generalpawz.lafamilia.AppModel
import io.generalpawz.lafamilia.R
import io.generalpawz.lafamilia.UiState
import io.generalpawz.lafamilia.core.CoreException
import io.generalpawz.lafamilia.core.HealthState
import io.generalpawz.lafamilia.core.ServerInfo
import io.generalpawz.lafamilia.platform.Push
import io.generalpawz.lafamilia.platform.rememberLocalNetworkQuestion
import io.generalpawz.lafamilia.ui.kit.Avatar
import io.generalpawz.lafamilia.ui.kit.Badge
import io.generalpawz.lafamilia.ui.kit.Card
import io.generalpawz.lafamilia.ui.kit.Empty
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
import io.generalpawz.lafamilia.ui.kit.groupShape
import io.generalpawz.lafamilia.ui.kit.section
import io.generalpawz.lafamilia.ui.tasks.checks
import io.generalpawz.lafamilia.ui.tasks.isParent

/** What waits for the person, and nothing else. */
@Composable
fun InboxPage(scope: Scope) {
    val toCheck = stringResource(R.string.tasks_to_check)
    val checks = scope.loaded { core, space -> core.toCheck(space) }
    Page(stringResource(R.string.shell_inbox)) {
        if (!checks.isNullOrEmpty() && scope.isParent) {
            section(toCheck)
            checks(scope, checks)
        } else item(key = "nothing") {
            Empty(Icons.Outlined.Inbox, stringResource(R.string.shell_nothing_new), stringResource(R.string.shell_nothing_new_text))
        }
    }
}

/** Who the person is here, and what this phone does for them: behind the avatar on Today. */
@Composable
fun SettingsPage(scope: Scope, server: ServerInfo) {
    val state = scope.state
    val context = LocalContext.current
    var leaving by rememberSaveable { mutableStateOf(false) }
    Page(stringResource(R.string.shell_settings)) {
        item(key = "account") {
            Card {
                Row(Modifier.fillMaxWidth().padding(Space.l), verticalAlignment = Alignment.CenterVertically) {
                    Avatar(scope.account.name, scope.account.personId, size = 56.dp)
                    Column(Modifier.weight(1f).padding(start = Space.l)) {
                        Text(scope.account.name, style = MaterialTheme.typography.titleLarge)
                        scope.account.email?.let {
                            Text(it, style = MaterialTheme.typography.bodyMedium, color = Look.tones.inkSoft)
                        }
                        if (scope.account.instanceAdmin) {
                            Pill(stringResource(R.string.app_administrator), Mood.Accent, Modifier.padding(top = Space.s))
                        }
                    }
                }
            }
        }
        item(key = "sync") { Column(Modifier.padding(top = Space.m)) { SyncRow(state, scope.model::sync) } }
        item(key = "push") { PushRow(scope.model, Modifier.padding(top = 3.dp)) }
        item(key = "menu") {
            val page = MenuChoice.asPage(context)
            ListRow(
                stringResource(R.string.shell_menu_always), supporting = stringResource(R.string.shell_menu_always_text), shape = groupShape(2, 5),
                leading = { Badge(Icons.Filled.GridView) }, trailing = { Switch(checked = page, onCheckedChange = null) },
                onClick = { MenuChoice.set(context, !page) }, modifier = Modifier.padding(top = 3.dp),
            )
        }
        item(key = "server") {
            ListRow(server.name, supporting = server.url, shape = groupShape(3, 5), leading = { Badge(Icons.Filled.Dns) }, modifier = Modifier.padding(top = 3.dp))
        }
        item(key = "leave") {
            ListRow(
                stringResource(R.string.app_sign_out),
                shape = groupShape(4, 5),
                leading = { Badge(Icons.AutoMirrored.Filled.Logout) },
                onClick = { leaving = true },
                modifier = Modifier.padding(top = 3.dp),
            )
        }
    }
    LeaveQuestion(scope.model, state, leaving, onDone = { leaving = false })
}

/**
 * The question before signing out: when somebody wants to, and again when the
 * core has refused because a health key turned out to be on the phone.
 */
@Composable
fun LeaveQuestion(model: AppModel, state: UiState, leaving: Boolean, onDone: () -> Unit) {
    val refused = state.error is CoreException.HealthOfOther
    if (!leaving && !refused) return
    SignOutSheet(model, state, refused, onDismiss = {
        if (refused) model.clearError()
        onDone()
    })
}

/**
 * Asks before signing out, and says what goes with it. The key to one's
 * health entries is on this phone and on paper only: without the paper
 * they would be gone for good, so that needs a second yes.
 */
@Composable
private fun SignOutSheet(model: AppModel, state: UiState, refused: Boolean, onDismiss: () -> Unit) {
    // `null` until it is known: nobody signs out before.
    var sealed by remember { mutableStateOf<HealthState?>(null) }
    var known by remember { mutableStateOf(false) }
    var sure by remember { mutableStateOf(false) }
    LaunchedEffect(Unit) {
        sealed = model.health()
        known = true
    }
    // What is not known counts as a key: better one question too many.
    val keyHere = refused || known && (sealed == null || sealed is HealthState.Locked || sealed is HealthState.Unlocked)
    // Locked, the phone does not tell: then the person has to know.
    val onPaper = (sealed as? HealthState.Unlocked)?.recoveryConfirmed != false
    Sheet(
        stringResource(R.string.shell_sign_out_question),
        onDismiss,
        save = stringResource(R.string.app_sign_out),
        canSave = known && (!keyHere || sure),
        onSave = {
            onDismiss()
            model.signOut(healthToo = keyHere && sure)
        },
    ) {
        Text(stringResource(R.string.shell_sign_out_text), style = MaterialTheme.typography.bodyLarge)
        if (state.waiting > 0) {
            Text(
                pluralStringResource(R.plurals.shell_sign_out_waiting, state.waiting, state.waiting.toString()),
                style = MaterialTheme.typography.bodyLarge,
                color = Look.states.alarm.text,
            )
        }
        if (keyHere) {
            Text(
                stringResource(if (onPaper) R.string.health_sign_out else R.string.health_sign_out_no_paper),
                style = MaterialTheme.typography.bodyLarge, color = Look.states.alarm.text,
            )
            SwitchLine(stringResource(if (onPaper) R.string.health_sign_out_have_it else R.string.health_sign_out_lose_it), sure, { sure = it })
        }
    }
}

@Composable
private fun SyncRow(state: UiState, onSync: () -> Unit) {
    val waiting = state.waiting
    val (icon, title, text) = when {
        state.online == false -> Triple(
            Icons.Filled.CloudOff,
            stringResource(R.string.shell_offline_short),
            stringResource(R.string.shell_offline_text),
        )
        waiting > 0 -> Triple(
            Icons.Filled.CloudSync,
            pluralStringResource(R.plurals.shell_waiting_text, waiting, waiting.toString()),
            null,
        )
        else -> Triple(Icons.Filled.CloudDone, stringResource(R.string.shell_synced_text), null)
    }
    val askNetwork = rememberLocalNetworkQuestion(onSync).takeIf { state.online == false }
    ListRow(
        title,
        supporting = if (askNetwork != null) stringResource(R.string.app_local_network) else text,
        shape = groupShape(0, 5),
        leading = { Badge(icon) },
        trailing = if (askNetwork == null) ({ QuietButton(stringResource(R.string.shell_sync_now), onSync) }) else null,
        below = askNetwork?.let { ask -> { SideButton(stringResource(R.string.app_local_network_allow), ask, modifier = Modifier.padding(top = Space.s)) } },
    )
}

/**
 * Whether the server may wake this phone while the app is closed. It needs a
 * UnifiedPush distributor (an app such as ntfy); without one the row says so
 * and shows where to get one.
 */
@Composable
private fun PushRow(model: AppModel, modifier: Modifier) {
    val context = LocalContext.current
    val activity = LocalActivity.current
    val on by Push.wanted.collectAsState()
    val installed = remember { Push.distributors(context).isNotEmpty() }
    val icon: @Composable () -> Unit = { Badge(Icons.Filled.NotificationsActive) }
    if (!installed && !on) {
        ListRow(
            stringResource(R.string.shell_push),
            supporting = stringResource(R.string.shell_push_missing),
            shape = groupShape(1, 5),
            leading = icon,
            trailing = { QuietButton(stringResource(R.string.shell_push_open), { model.openPage(Push.NTFY_PAGE) }) },
            modifier = modifier,
        )
    } else {
        ListRow(
            stringResource(R.string.shell_push),
            supporting = stringResource(R.string.shell_push_text),
            shape = groupShape(1, 5),
            leading = icon,
            trailing = { Switch(checked = on, onCheckedChange = null) },
            onClick = { if (on) model.pushOff() else activity?.let(model::pushOn) },
            modifier = modifier,
        )
    }
}
