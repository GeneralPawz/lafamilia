package io.generalpawz.lafamilia.platform

import io.generalpawz.lafamilia.LaFamiliaApp
import io.generalpawz.lafamilia.core.CoreException
import kotlinx.coroutines.launch
import org.unifiedpush.android.connector.FailedReason
import org.unifiedpush.android.connector.PushService
import org.unifiedpush.android.connector.data.PushEndpoint
import org.unifiedpush.android.connector.data.PushMessage

/**
 * What the UnifiedPush distributor tells this app. A message has nothing in
 * it that matters: it only means that something changed, so the answer is a
 * sync, as for an event of the open stream.
 */
class PushReceiver : PushService() {
    private val core get() = (applicationContext as LaFamiliaApp).core

    override fun onNewEndpoint(endpoint: PushEndpoint, instance: String) {
        // Without keys the server could not encrypt for this phone.
        val keys = endpoint.pubKeySet ?: return
        Push.scope.launch {
            try {
                core.setPush(endpoint.url, keys.pubKey, keys.auth)
            } catch (_: CoreException) {
                // Not told: the next start registers again.
            }
        }
    }

    override fun onMessage(message: PushMessage, instance: String) {
        SyncWorker.soon(applicationContext)
    }

    override fun onRegistrationFailed(reason: FailedReason, instance: String) {
        Push.stop(applicationContext)
    }

    override fun onUnregistered(instance: String) {
        Push.scope.launch { Push.unregister(applicationContext, core) }
    }
}
