package io.generalpawz.lafamilia.platform

import android.content.Context
import android.content.pm.PackageManager
import android.os.Build
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.runtime.Composable
import androidx.compose.ui.platform.LocalContext
import androidx.core.content.ContextCompat

/**
 * Whether Android lets the app reach addresses at home. From Android 17 on
 * it asks the person first, and until then a connection to the family's own
 * server just runs into a timeout. Which addresses count as local Android
 * does not say for sure, so the app asks when a connection has failed and
 * this may be why.
 */
object LocalNetwork {
    const val PERMISSION = "android.permission.ACCESS_LOCAL_NETWORK"

    fun mayBeBlocked(context: Context): Boolean =
        Build.VERSION.SDK_INT >= 37 && ContextCompat.checkSelfPermission(context, PERMISSION) != PackageManager.PERMISSION_GRANTED
}

/** Asks for the local network and goes on with [onAnswer]; `null` when there is nothing to ask. */
@Composable
fun rememberLocalNetworkQuestion(onAnswer: () -> Unit): (() -> Unit)? {
    val context = LocalContext.current
    val ask = rememberLauncherForActivityResult(ActivityResultContracts.RequestPermission()) { onAnswer() }
    return if (LocalNetwork.mayBeBlocked(context)) ({ ask.launch(LocalNetwork.PERMISSION) }) else null
}
