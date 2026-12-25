package io.generalpawz.lafamilia.ui

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.safeDrawingPadding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.QrCodeScanner
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import io.generalpawz.lafamilia.Busy
import io.generalpawz.lafamilia.Notice
import io.generalpawz.lafamilia.R
import io.generalpawz.lafamilia.UiState
import io.generalpawz.lafamilia.core.Account
import io.generalpawz.lafamilia.core.CoreException
import io.generalpawz.lafamilia.core.ServerInfo
import io.generalpawz.lafamilia.platform.rememberLocalNetworkQuestion
import io.generalpawz.lafamilia.ui.kit.Field
import io.generalpawz.lafamilia.ui.kit.Look
import io.generalpawz.lafamilia.ui.kit.MainButton
import io.generalpawz.lafamilia.ui.kit.Mark
import io.generalpawz.lafamilia.ui.kit.Mood
import io.generalpawz.lafamilia.ui.kit.QuietButton
import io.generalpawz.lafamilia.ui.kit.Sheet
import io.generalpawz.lafamilia.ui.kit.SideButton
import io.generalpawz.lafamilia.ui.kit.Space
import io.generalpawz.lafamilia.ui.kit.SwitchLine
import io.generalpawz.lafamilia.ui.kit.rememberScanner

/** The screens before the family is there: one thing to do on each, in the middle of the page. */
@Composable
private fun Welcome(state: UiState, title: String?, text: String?, content: @Composable ColumnScope.() -> Unit) {
    Box(
        Modifier.fillMaxSize().background(Look.tones.wash).safeDrawingPadding().imePadding().verticalScroll(rememberScrollState()),
        contentAlignment = Alignment.Center,
    ) {
        Column(
            Modifier.widthIn(max = 460.dp).fillMaxWidth().padding(horizontal = Space.xl, vertical = Space.xxl),
            verticalArrangement = Arrangement.spacedBy(Space.m),
        ) {
            Mark(state.menu.map { Color(0xFF000000 or it.color.toLong()) }, Modifier.padding(bottom = Space.l))
            if (title != null) {
                Text(title, style = MaterialTheme.typography.displaySmall, modifier = Modifier.semantics { heading() })
            }
            if (text != null) {
                Text(
                    text,
                    style = MaterialTheme.typography.bodyLarge,
                    color = Look.tones.inkSoft,
                    modifier = Modifier.padding(bottom = Space.s),
                )
            }
            content()
        }
    }
}

/** The moment in which the phone reads its own database. */
@Composable
fun Starting(state: UiState) = Box(Modifier.fillMaxSize().background(Look.tones.wash), contentAlignment = Alignment.Center) {
    Mark(state.menu.map { Color(0xFF000000 or it.color.toLong()) })
}

@Composable
fun Connect(state: UiState, onConnect: (String) -> Unit) {
    var address by rememberSaveable { mutableStateOf("") }
    val busy = state.busy != null
    val scan = rememberScanner(stringResource(R.string.app_scan_prompt), onlyQr = true, onCode = onConnect)
    Welcome(state, stringResource(R.string.app_connect_title), stringResource(R.string.app_connect_text)) {
        // Scanning is what most people do: the administrator shows the code. Whoever types an address goes on below it.
        val typed = address.isNotBlank()
        if (typed) {
            SideButton(stringResource(R.string.app_scan_code), scan, enabled = !busy, icon = Icons.Filled.QrCodeScanner, wide = true)
        } else {
            MainButton(stringResource(R.string.app_scan_code), scan, enabled = !busy, icon = Icons.Filled.QrCodeScanner)
        }
        Or()
        Field(
            address,
            { address = it.trim() },
            stringResource(R.string.app_connect_hint),
            enabled = !busy,
            keyboard = KeyboardType.Uri,
            error = problem(state),
            onEnter = { if (address.isNotBlank()) onConnect(address) },
        )
        val askNetwork = rememberLocalNetworkQuestion { if (address.isNotBlank()) onConnect(address) }
        if (askNetwork != null && state.error is CoreException.Offline) {
            Text(stringResource(R.string.app_local_network), style = MaterialTheme.typography.bodyMedium, color = Look.tones.inkSoft)
            MainButton(stringResource(R.string.app_local_network_allow), askNetwork, enabled = !busy)
        }
        val connect = stringResource(if (state.busy == Busy.Connecting) R.string.app_connecting else R.string.app_connect_button)
        if (typed) MainButton(connect, { onConnect(address) }, enabled = !busy) else SideButton(connect, {}, enabled = false, wide = true)
    }
}

@Composable
fun SignIn(server: ServerInfo, state: UiState, onSignIn: (String?) -> Unit, onOtherServer: () -> Unit, onWipe: () -> Unit, onKeep: () -> Unit) {
    val busy = state.busy != null
    Welcome(state, server.name, server.url.removePrefix("https://")) {
        if (state.busy == Busy.SigningIn) {
            Waiting(stringResource(R.string.app_signing_in))
        } else if (server.providers.isEmpty()) {
            Text(stringResource(R.string.app_no_providers), style = MaterialTheme.typography.bodyLarge)
        } else {
            for (provider in server.providers) {
                MainButton(stringResource(R.string.app_sign_in_with, provider.name), { onSignIn(provider.id) }, enabled = !busy)
            }
        }
        (state.error as? CoreException.HealthOfOther)?.let { other ->
            var sure by rememberSaveable { mutableStateOf(false) }
            Sheet(stringResource(R.string.health_other_title), onDismiss = onKeep, save = stringResource(R.string.health_other_do), canSave = sure, onSave = onWipe) {
                Text(stringResource(R.string.health_other, other.name), style = MaterialTheme.typography.bodyLarge)
                SwitchLine(stringResource(R.string.health_other_sure), sure, { sure = it })
            }
        }
        Problem(problem(state))
        QuietButton(stringResource(R.string.app_other_server), onOtherServer, enabled = !busy, modifier = Modifier.fillMaxWidth())
    }
}

/** Signed in, but part of no household yet: join one, or found it. */
@Composable
fun NoHousehold(state: UiState, account: Account, onFound: (String) -> Unit, onJoin: (String) -> Unit, onSignOut: () -> Unit) {
    val busy = state.busy != null
    var name by rememberSaveable { mutableStateOf("") }
    var code by rememberSaveable { mutableStateOf("") }
    val scan = rememberScanner(stringResource(R.string.app_scan_prompt), onlyQr = true, onCode = onJoin)
    val founds = account.instanceAdmin
    Welcome(
        state,
        stringResource(if (founds) R.string.shell_found_title else R.string.shell_no_household_title),
        stringResource(if (founds) R.string.shell_found_text else R.string.shell_no_household_text),
    ) {
        if (founds) {
            Field(name, { name = it }, stringResource(R.string.shell_household_name), enabled = !busy, onEnter = { if (name.isNotBlank()) onFound(name) })
            MainButton(stringResource(R.string.shell_found), { onFound(name) }, enabled = !busy && name.isNotBlank())
            Or()
            SideButton(stringResource(R.string.shell_scan_invitation), scan, enabled = !busy, icon = Icons.Filled.QrCodeScanner, wide = true)
        } else {
            MainButton(stringResource(R.string.shell_scan_invitation), scan, enabled = !busy, icon = Icons.Filled.QrCodeScanner)
            Or()
            Field(code, { code = it.trim() }, stringResource(R.string.shell_invitation_hint), enabled = !busy, keyboard = KeyboardType.Ascii)
            SideButton(stringResource(R.string.shell_join), { onJoin(code) }, enabled = !busy && code.isNotBlank(), wide = true)
        }
        Problem(shellProblem(state))
        QuietButton(stringResource(R.string.app_sign_out), onSignOut, enabled = !busy, mood = Mood.Quiet, modifier = Modifier.fillMaxWidth())
    }
}

@Composable
private fun Or() {
    Row(
        Modifier.fillMaxWidth().padding(vertical = Space.xs),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(Space.m),
    ) {
        HorizontalDivider(Modifier.weight(1f), color = Look.tones.line)
        Text(stringResource(R.string.app_or), style = MaterialTheme.typography.labelMedium, color = Look.tones.inkSoft)
        HorizontalDivider(Modifier.weight(1f), color = Look.tones.line)
    }
}

@Composable
private fun Waiting(text: String?) {
    Row(
        Modifier.fillMaxWidth().padding(vertical = Space.l),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(Space.l),
    ) {
        CircularProgressIndicator(Modifier.size(28.dp), strokeWidth = 3.dp)
        text?.let { Text(it, style = MaterialTheme.typography.bodyLarge, textAlign = TextAlign.Start) }
    }
}

@Composable
private fun Problem(text: String?) {
    text ?: return
    Text(
        text,
        style = MaterialTheme.typography.bodyMedium,
        color = Look.states.alarm.text,
        modifier = Modifier.semantics { liveRegion = LiveRegionMode.Polite },
    )
}

/** What went wrong, in the person's words. */
@Composable
private fun problem(state: UiState): String? {
    if (state.notice == Notice.NoBrowser) return stringResource(R.string.app_error_no_browser)
    return when (val error = state.error) {
        null -> null
        is CoreException.BadAddress -> stringResource(R.string.app_error_address)
        is CoreException.Insecure -> stringResource(R.string.app_error_insecure)
        is CoreException.Offline -> stringResource(R.string.app_error_offline)
        is CoreException.NotLaFamilia -> stringResource(R.string.app_error_not_lafamilia)
        is CoreException.NewerServer -> stringResource(R.string.app_error_newer_server)
        is CoreException.SignInFailed, is CoreException.SignInRequired -> stringResource(R.string.app_error_sign_in)
        is CoreException.NoServer -> null
        is CoreException.Server -> stringResource(R.string.app_error_generic, "${error.status} ${error.code}")
        is CoreException.Invalid -> stringResource(R.string.app_error_generic, error.reason)
        is CoreException.Storage -> stringResource(R.string.app_error_generic, error.reason)
        is CoreException.Health -> stringResource(R.string.app_error_generic, "health ${error.problem}")
        // The screen that asks, then calls allowHealthWipe, is the user's to write.
        // Asked in a sheet of its own.
        is CoreException.HealthOfOther -> null
    }
}
