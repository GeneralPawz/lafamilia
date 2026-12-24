package io.generalpawz.lafamilia.ui.health

import android.app.Activity
import android.app.KeyguardManager
import android.content.Context
import android.content.ContextWrapper
import android.view.WindowManager
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.Group
import androidx.compose.material.icons.filled.Key
import androidx.compose.material.icons.filled.Lock
import androidx.compose.material.icons.filled.LockPerson
import androidx.compose.material.icons.filled.QrCode2
import androidx.compose.material.icons.filled.RestartAlt
import androidx.compose.material.icons.outlined.Lock
import androidx.compose.material.icons.outlined.PhonelinkLock
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import io.generalpawz.lafamilia.R
import io.generalpawz.lafamilia.core.HealthState
import io.generalpawz.lafamilia.ui.Scope
import io.generalpawz.lafamilia.ui.family.CodePicture
import io.generalpawz.lafamilia.ui.kit.Badge
import io.generalpawz.lafamilia.ui.kit.Card
import io.generalpawz.lafamilia.ui.kit.Empty
import io.generalpawz.lafamilia.ui.kit.Field
import io.generalpawz.lafamilia.ui.kit.ListRow
import io.generalpawz.lafamilia.ui.kit.Look
import io.generalpawz.lafamilia.ui.kit.MainButton
import io.generalpawz.lafamilia.ui.kit.Mood
import io.generalpawz.lafamilia.ui.kit.Page
import io.generalpawz.lafamilia.ui.kit.QuietButton
import io.generalpawz.lafamilia.ui.kit.Sheet
import io.generalpawz.lafamilia.ui.kit.SideButton
import io.generalpawz.lafamilia.ui.kit.Space
import io.generalpawz.lafamilia.ui.kit.groupShape
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch

internal fun Context.activity(): Activity? {
    var at = this
    while (at is ContextWrapper) {
        if (at is Activity) return at
        at = at.baseContext
    }
    return null
}

/** Keeps the screen out of screenshots and the list of recent apps while it shows a secret. */
@Composable
internal fun Unseen() {
    val window = LocalContext.current.activity()?.window
    DisposableEffect(window) {
        window?.addFlags(WindowManager.LayoutParams.FLAG_SECURE)
        onDispose { window?.clearFlags(WindowManager.LayoutParams.FLAG_SECURE) }
    }
}

/** Asks for the phone's own lock (a finger, a face, the pin). A phone without one lets everybody through. */
@Composable
internal fun rememberPhoneLock(title: String, onOpen: () -> Unit): () -> Unit {
    val context = LocalContext.current
    val ask = rememberLauncherForActivityResult(ActivityResultContracts.StartActivityForResult()) { if (it.resultCode == Activity.RESULT_OK) onOpen() }
    return {
        @Suppress("DEPRECATION") // The one way that is the same from Android 9 to 17.
        val intent = context.getSystemService(KeyguardManager::class.java).createConfirmDeviceCredentialIntent(title, null)
        if (intent == null) onOpen() else ask.launch(intent)
    }
}

/**
 * The way into everything about health. Behind it the records are open; in
 * front of it a person makes their keys, or brings them to this phone.
 */
@Composable
fun HealthDoor(scope: Scope, title: String, content: @Composable (recoveryConfirmed: Boolean) -> Unit) {
    var state by remember { mutableStateOf<HealthState?>(null) }
    // The person wants to be asked for a finger or the pin first.
    var asks by remember { mutableStateOf(false) }
    // The recovery key, while it is on screen: never saved anywhere.
    var recovery by remember { mutableStateOf<String?>(null) }
    // Until the server's answer is in, nobody makes or replaces keys.
    var busy by remember { mutableStateOf(true) }
    var making by remember { mutableStateOf(false) }
    val coroutines = rememberCoroutineScope()
    fun act(block: suspend () -> HealthState?) {
        busy = true
        coroutines.launch {
            block()?.let { state = it }
            busy = false
        }
    }
    LaunchedEffect(scope.state.revision) {
        val now = scope.model.read { core, _ -> core.healthState() }
        asks = scope.model.read { core, _ -> core.healthPrefs().askToUnlock } ?: false
        state = if (now is HealthState.Locked && !asks) scope.model.read { core, _ -> core.healthUnlock() } else now
    }
    // What other phones changed about keys and sharing; without a network it stays as it was.
    LaunchedEffect(Unit) {
        scope.model.quietly { core, _ -> core.healthRefresh() }?.let { if (it !is HealthState.Locked) state = it }
        busy = false
    }

    recovery?.let { key ->
        RecoveryPage(key, onDone = {
            recovery = null
            act { scope.model.read { core, _ -> core.healthRecoveryConfirmed(); core.healthState() } }
        })
        return
    }
    when (val now = state) {
        null -> Page(title) {}
        HealthState.Locked -> if (asks) Closed(title) { act { scope.model.read { core, _ -> core.healthUnlock() } } } else Page(title) {}
        is HealthState.Unlocked -> {
            // Who wants to be asked does not want to be seen among the recent apps either.
            if (asks) Unseen()
            content(now.recoveryConfirmed)
        }
        HealthState.NotSetUp -> Welcome(title, busy, making) {
            making = true
            act {
                scope.model.read { core, _ ->
                    recovery = core.healthSetUp()
                    core.healthState()
                }.also { making = false }
            }
        }
        is HealthState.WaitingForLink -> LinkPage(scope, now, onState = { state = it })
        HealthState.KeysElsewhere, HealthState.KeysReplaced -> Bring(
            replaced = now is HealthState.KeysReplaced,
            busy = busy,
            onLink = { act { scope.model.read { core, _ -> core.healthBeginLink() } } },
            onRecover = { typed -> act { scope.model.read { core, _ -> core.healthRecover(typed) } } },
            onStartOver = {
                act {
                    scope.model.read { core, _ ->
                        recovery = core.healthStartOver()
                        core.healthState()
                    }
                }
            },
        )
    }
}

/** In front of the records until the phone knows who holds it. */
@Composable
private fun Closed(title: String, onOpen: () -> Unit) {
    val ask = rememberPhoneLock(title, onOpen)
    LaunchedEffect(Unit) { ask() }
    Page(title) {
        item(key = "closed") {
            Empty(Icons.Outlined.Lock, stringResource(R.string.health_locked_title), stringResource(R.string.health_locked), action = stringResource(R.string.health_open), onAction = ask)
        }
    }
}

/** What health is here, before anything is made. */
@Composable
private fun Welcome(title: String, busy: Boolean, making: Boolean, onStart: () -> Unit) {
    val points = listOf(
        Triple(Icons.Filled.Lock, stringResource(R.string.health_sealed_title), stringResource(R.string.health_sealed)),
        Triple(Icons.Filled.Group, stringResource(R.string.health_yours_title), stringResource(R.string.health_yours)),
        Triple(Icons.Filled.Key, stringResource(R.string.health_key_title), stringResource(R.string.health_key)),
    )
    Page(title, subtitle = stringResource(R.string.health_welcome)) {
        item(key = "points") {
            Column(Modifier.padding(top = Space.m), verticalArrangement = Arrangement.spacedBy(3.dp)) {
                points.forEachIndexed { index, (icon, name, text) ->
                    ListRow(name, supporting = text, shape = groupShape(index, points.size), leading = { Badge(icon) }, whole = true)
                }
            }
        }
        item(key = "start") {
            Column(Modifier.padding(top = Space.xl)) {
                MainButton(stringResource(if (making) R.string.health_making else R.string.health_start), onStart, enabled = !busy)
            }
        }
        item(key = "advice") {
            Text(stringResource(R.string.health_no_doctor), style = MaterialTheme.typography.bodyMedium, color = Look.tones.inkSoft, modifier = Modifier.padding(top = Space.l))
        }
    }
}

/** The recovery key, once: to write down or print, not to photograph. */
@Composable
fun RecoveryPage(key: String, onDone: () -> Unit) {
    Unseen()
    val context = LocalContext.current
    val title = stringResource(R.string.health_recovery_title)
    val text = stringResource(R.string.health_recovery_paper)
    val groups = key.split('-', ' ').filter { it.isNotEmpty() }
    Page(stringResource(R.string.health_recovery_yours), subtitle = stringResource(R.string.health_recovery)) {
        item(key = "key") {
            Card(Modifier.fillMaxWidth().padding(top = Space.m)) {
                Column(Modifier.fillMaxWidth().padding(vertical = Space.xl, horizontal = Space.l), verticalArrangement = Arrangement.spacedBy(Space.m)) {
                    for (line in groups.chunked(2)) {
                        Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.SpaceEvenly) {
                            for (group in line) Text(group, fontFamily = FontFamily.Monospace, style = MaterialTheme.typography.headlineMedium)
                        }
                    }
                }
            }
        }
        item(key = "why") {
            Text(stringResource(R.string.health_recovery_why), style = MaterialTheme.typography.bodyLarge, modifier = Modifier.padding(vertical = Space.l))
        }
        item(key = "done") {
            Column(verticalArrangement = Arrangement.spacedBy(Space.s)) {
                MainButton(stringResource(R.string.health_recovery_done), onDone)
                SideButton(stringResource(R.string.health_recovery_print), { print(context, title, text, groups) }, wide = true)
            }
        }
    }
}

/** This phone has no keys yet, but the person has: from another phone, from paper, or anew. */
@Composable
private fun Bring(replaced: Boolean, busy: Boolean, onLink: () -> Unit, onRecover: (String) -> Unit, onStartOver: () -> Unit) {
    var typing by rememberSaveable { mutableStateOf(false) }
    var starting by rememberSaveable { mutableStateOf(false) }
    Page(stringResource(R.string.health_bring_title), subtitle = stringResource(if (replaced) R.string.health_replaced else R.string.health_bring)) {
        item(key = "link") {
            ListRow(
                stringResource(R.string.health_bring_phone), supporting = stringResource(R.string.health_bring_phone_text), shape = groupShape(0, 2),
                leading = { Badge(Icons.Filled.QrCode2) }, whole = true, onClick = onLink.takeIf { !busy }, modifier = Modifier.padding(top = Space.m),
            )
        }
        item(key = "paper") {
            ListRow(
                stringResource(R.string.health_bring_paper), supporting = stringResource(R.string.health_bring_paper_text), shape = groupShape(1, 2),
                leading = { Badge(Icons.Filled.Key) }, whole = true, onClick = { typing = true }.takeIf { !busy }, modifier = Modifier.padding(top = 3.dp),
            )
        }
        item(key = "lost") {
            Box(Modifier.fillMaxWidth().padding(top = Space.xl), contentAlignment = Alignment.Center) {
                QuietButton(stringResource(R.string.health_lost), { starting = true }, enabled = !busy, mood = Mood.Quiet)
            }
        }
    }
    if (typing) {
        Unseen()
        // Not saved over a restart of the app: it is a secret.
        var key by remember { mutableStateOf("") }
        Sheet(
            stringResource(R.string.health_bring_paper), onDismiss = { typing = false }, save = stringResource(R.string.health_open),
            canSave = key.count { it.isLetterOrDigit() } == 32,
            onSave = {
                typing = false
                onRecover(key)
            },
        ) {
            Field(key, { key = it.uppercase() }, stringResource(R.string.health_recovery_title), first = true, lines = 2, keyboard = KeyboardType.Password)
            Text(stringResource(R.string.health_recovery_typing), style = MaterialTheme.typography.bodyMedium, color = Look.tones.inkSoft)
        }
    }
    if (starting) {
        Sheet(
            stringResource(R.string.health_lost_title), onDismiss = { starting = false }, save = stringResource(R.string.health_lost_do),
            onSave = {
                starting = false
                onStartOver()
            },
        ) { Text(stringResource(R.string.health_lost_text), style = MaterialTheme.typography.bodyLarge) }
    }
}

/** A code that the person's other phone scans; the keys arrive by themselves. */
@Composable
private fun LinkPage(scope: Scope, state: HealthState.WaitingForLink, onState: (HealthState) -> Unit) {
    Unseen()
    LaunchedEffect(state.qr) {
        while (true) {
            delay(2_000)
            scope.model.quietly { core, _ -> core.healthPollLink() }?.let(onState)
        }
    }
    val minutes = (state.secondsLeft.toInt() + 59) / 60
    Page(stringResource(R.string.health_bring_phone), subtitle = stringResource(R.string.health_link_text)) {
        item(key = "code") { Box(Modifier.fillMaxWidth().padding(vertical = Space.xl), contentAlignment = Alignment.Center) { CodePicture(state.qr) } }
        item(key = "how") {
            Text(
                stringResource(R.string.health_link_how, minutes.toString()), style = MaterialTheme.typography.bodyLarge, textAlign = TextAlign.Center,
                modifier = Modifier.fillMaxWidth(),
            )
        }
        item(key = "stop") {
            Box(Modifier.fillMaxWidth().padding(top = Space.l), contentAlignment = Alignment.Center) {
                val coroutines = rememberCoroutineScope()
                QuietButton(stringResource(R.string.shell_cancel), {
                    coroutines.launch { scope.model.read { core, _ -> core.healthCancelLink(); core.healthState() }?.let(onState) }
                })
            }
        }
    }
}
