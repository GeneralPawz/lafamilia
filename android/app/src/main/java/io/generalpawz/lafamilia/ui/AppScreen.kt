package io.generalpawz.lafamilia.ui

import android.content.ActivityNotFoundException
import android.content.Context
import android.net.Uri
import androidx.browser.customtabs.CustomTabsIntent
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.ui.platform.LocalContext
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.compose.LocalLifecycleOwner
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import androidx.lifecycle.repeatOnLifecycle
import io.generalpawz.lafamilia.AppModel
import io.generalpawz.lafamilia.core.Status
import io.generalpawz.lafamilia.ui.kit.LaFamiliaTheme
import kotlinx.coroutines.delay

/** Finds the family's server, signs in, and from then on shows the household. */
@Composable
fun AppScreen(model: AppModel) {
    val state by model.state.collectAsStateWithLifecycle()
    val context = LocalContext.current
    LaunchedEffect(model, context) {
        model.browser.collect { url -> if (!openInBrowser(context, url)) model.browserMissing() }
    }
    when (val status = state.status) {
        is Status.SignedIn -> {
            // While the app is in front, it exchanges with the server now and then.
            val lifecycle = LocalLifecycleOwner.current
            LaunchedEffect(lifecycle, status.account.personId) {
                lifecycle.repeatOnLifecycle(Lifecycle.State.STARTED) {
                    while (true) {
                        model.sync()
                        delay(20_000)
                    }
                }
            }
            Shell(model, state, status.server, status.account)
        }
        else -> LaFamiliaTheme {
            when (status) {
                null -> Starting(state)
                is Status.SignedOut -> SignIn(status.server, state, onSignIn = model::signIn, onOtherServer = model::forgetServer)
                else -> Connect(state, onConnect = model::connect)
            }
        }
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
