package io.generalpawz.lafamilia.ui

import android.content.ActivityNotFoundException
import android.content.Context
import android.net.Uri
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.browser.customtabs.CustomTabsIntent
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.Button
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.LocalContentColor
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Scaffold
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.input.KeyboardCapitalization
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import com.journeyapps.barcodescanner.ScanContract
import com.journeyapps.barcodescanner.ScanOptions
import io.generalpawz.lafamilia.AppModel
import io.generalpawz.lafamilia.Busy
import io.generalpawz.lafamilia.Notice
import io.generalpawz.lafamilia.R
import io.generalpawz.lafamilia.UiState
import io.generalpawz.lafamilia.core.Account
import io.generalpawz.lafamilia.core.CoreException
import io.generalpawz.lafamilia.core.ServerInfo
import io.generalpawz.lafamilia.core.Status

/** The first screens: find the family's server, sign in, see who is signed in. */
@Composable
fun AppScreen(model: AppModel) {
    val state by model.state.collectAsStateWithLifecycle()
    val context = LocalContext.current
    LaunchedEffect(model, context) {
        model.browser.collect { url -> if (!openInBrowser(context, url)) model.browserMissing() }
    }
    val scanPrompt = stringResource(R.string.app_scan_prompt)
    val scanner = rememberLauncherForActivityResult(ScanContract()) { result ->
        result.contents?.let(model::connect)
    }

    Scaffold { insets ->
        Box(
            modifier = Modifier
                .fillMaxSize()
                .padding(insets)
                .imePadding()
                .verticalScroll(rememberScrollState()),
            contentAlignment = Alignment.Center,
        ) {
            Column(
                modifier = Modifier
                    .widthIn(max = 480.dp)
                    .fillMaxWidth()
                    .padding(horizontal = 24.dp, vertical = 32.dp),
                verticalArrangement = Arrangement.spacedBy(16.dp),
            ) {
                when (val status = state.status) {
                    null -> Waiting(text = null)
                    Status.NoServer -> Connect(
                        state = state,
                        onConnect = model::connect,
                        onScan = {
                            scanner.launch(
                                ScanOptions()
                                    .setDesiredBarcodeFormats(ScanOptions.QR_CODE)
                                    .setPrompt(scanPrompt)
                                    .setBeepEnabled(false)
                                    .setOrientationLocked(false),
                            )
                        },
                    )
                    is Status.SignedOut -> SignIn(
                        server = status.server,
                        state = state,
                        onSignIn = model::signIn,
                        onOtherServer = model::forgetServer,
                    )
                    is Status.SignedIn -> SignedIn(
                        server = status.server,
                        account = status.account,
                        state = state,
                        onSignOut = model::signOut,
                    )
                }
            }
        }
    }
}

@Composable
private fun Connect(state: UiState, onConnect: (String) -> Unit, onScan: () -> Unit) {
    var address by rememberSaveable { mutableStateOf("") }
    val busy = state.busy != null
    val error = problem(state)
    Text(stringResource(R.string.app_connect_title), style = MaterialTheme.typography.headlineMedium)
    Text(stringResource(R.string.app_connect_text), style = MaterialTheme.typography.bodyLarge)
    OutlinedTextField(
        value = address,
        onValueChange = { address = it },
        label = { Text(stringResource(R.string.app_connect_hint)) },
        singleLine = true,
        enabled = !busy,
        isError = error != null,
        supportingText = error?.let { text -> { Text(text, Modifier.semantics { liveRegion = LiveRegionMode.Polite }) } },
        keyboardOptions = KeyboardOptions(
            capitalization = KeyboardCapitalization.None,
            autoCorrectEnabled = false,
            keyboardType = KeyboardType.Uri,
            imeAction = ImeAction.Go,
        ),
        keyboardActions = KeyboardActions(onGo = { if (address.isNotBlank()) onConnect(address) }),
        modifier = Modifier.fillMaxWidth(),
    )
    Button(
        onClick = { onConnect(address) },
        enabled = !busy && address.isNotBlank(),
        modifier = Modifier.fillMaxWidth(),
    ) {
        if (state.busy == Busy.Connecting) {
            Progress()
            Text(stringResource(R.string.app_connecting), Modifier.padding(start = 12.dp))
        } else {
            Text(stringResource(R.string.app_connect_button))
        }
    }
    OutlinedButton(onClick = onScan, enabled = !busy, modifier = Modifier.fillMaxWidth()) {
        Text(stringResource(R.string.app_scan_code))
    }
}

@Composable
private fun SignIn(server: ServerInfo, state: UiState, onSignIn: (String?) -> Unit, onOtherServer: () -> Unit) {
    val busy = state.busy != null
    ServerHeading(server)
    if (state.busy == Busy.SigningIn) {
        Waiting(stringResource(R.string.app_signing_in))
    } else if (server.providers.isEmpty()) {
        Text(stringResource(R.string.app_no_providers), style = MaterialTheme.typography.bodyLarge)
    } else {
        for (provider in server.providers) {
            Button(onClick = { onSignIn(provider.id) }, enabled = !busy, modifier = Modifier.fillMaxWidth()) {
                Text(stringResource(R.string.app_sign_in_with, provider.name))
            }
        }
    }
    Problem(problem(state))
    TextButton(onClick = onOtherServer, enabled = !busy, modifier = Modifier.fillMaxWidth()) {
        Text(stringResource(R.string.app_other_server))
    }
}

@Composable
private fun SignedIn(server: ServerInfo, account: Account, state: UiState, onSignOut: () -> Unit) {
    Text(
        stringResource(R.string.app_signed_in_as, account.name),
        style = MaterialTheme.typography.headlineMedium,
    )
    account.email?.let { Text(it, style = MaterialTheme.typography.bodyLarge) }
    if (account.instanceAdmin) {
        Text(
            stringResource(R.string.app_administrator),
            style = MaterialTheme.typography.labelLarge,
            color = MaterialTheme.colorScheme.tertiary,
        )
    }
    Spacer(Modifier.height(8.dp))
    Text(
        stringResource(R.string.app_server),
        style = MaterialTheme.typography.labelLarge,
        color = MaterialTheme.colorScheme.onSurfaceVariant,
    )
    Text(server.name, style = MaterialTheme.typography.titleMedium)
    Text(server.url, style = MaterialTheme.typography.bodyMedium, color = MaterialTheme.colorScheme.onSurfaceVariant)
    Problem(problem(state))
    Spacer(Modifier.height(8.dp))
    OutlinedButton(onClick = onSignOut, enabled = state.busy == null, modifier = Modifier.fillMaxWidth()) {
        Text(stringResource(R.string.app_sign_out))
    }
}

@Composable
private fun ServerHeading(server: ServerInfo) {
    Text(server.name, style = MaterialTheme.typography.headlineMedium)
    Text(server.url, style = MaterialTheme.typography.bodyMedium, color = MaterialTheme.colorScheme.onSurfaceVariant)
}

@Composable
private fun Waiting(text: String?) {
    Column(
        modifier = Modifier.fillMaxWidth().padding(vertical = 24.dp),
        horizontalAlignment = Alignment.CenterHorizontally,
        verticalArrangement = Arrangement.spacedBy(16.dp),
    ) {
        CircularProgressIndicator()
        text?.let { Text(it, style = MaterialTheme.typography.bodyLarge, textAlign = TextAlign.Center) }
    }
}

@Composable
private fun Progress() {
    CircularProgressIndicator(Modifier.size(18.dp), color = LocalContentColor.current, strokeWidth = 2.dp)
}

@Composable
private fun Problem(text: String?) {
    text ?: return
    Text(
        text,
        style = MaterialTheme.typography.bodyMedium,
        color = MaterialTheme.colorScheme.error,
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
        is CoreException.Storage -> stringResource(R.string.app_error_generic, error.reason)
    }
}

/** Opens the sign-in in a tab of the person's browser, where their session with the provider lives. */
private fun openInBrowser(context: Context, url: String): Boolean =
    try {
        CustomTabsIntent.Builder().setShowTitle(true).build().launchUrl(context, Uri.parse(url))
        true
    } catch (e: ActivityNotFoundException) {
        false
    }
