package io.generalpawz.lafamilia.platform

import android.app.Activity
import android.content.Context
import io.generalpawz.lafamilia.core.Core
import io.generalpawz.lafamilia.core.CoreException
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import org.unifiedpush.android.connector.UnifiedPush

/**
 * Lets the server wake this phone while the app is closed (ADR 0010), through
 * a UnifiedPush distributor such as ntfy that the person installed. Nothing
 * is registered until the person turns it on. What the distributor says
 * arrives at [PushReceiver]; the server's address for it goes to the core.
 */
object Push {
    /** Where a person who has no distributor is sent to. */
    const val NTFY_PAGE = "https://f-droid.org/packages/io.heckel.ntfy/"

    private const val PREFS = "push"
    private const val WANTED = "wanted"

    private val _wanted = MutableStateFlow(false)

    /** Whether the person turned it on. */
    val wanted: StateFlow<Boolean> = _wanted.asStateFlow()

    /** For what must go on after the screen that asked is gone. */
    val scope = CoroutineScope(SupervisorJob() + Dispatchers.IO)

    fun load(context: Context) {
        _wanted.value = context.getSharedPreferences(PREFS, Context.MODE_PRIVATE).getBoolean(WANTED, false)
    }

    private fun remember(context: Context, on: Boolean) {
        context.getSharedPreferences(PREFS, Context.MODE_PRIVATE).edit().putBoolean(WANTED, on).apply()
        _wanted.value = on
    }

    fun distributors(context: Context): List<String> = UnifiedPush.getDistributors(context)

    /**
     * Settles which distributor to use: the one chosen before, the only one
     * installed, or the one the person picks from the connector's list.
     * [then] hears whether there is one.
     */
    fun choose(activity: Activity, then: (Boolean) -> Unit) {
        val installed = distributors(activity)
        val saved = UnifiedPush.getSavedDistributor(activity)
        when {
            saved != null && saved in installed -> then(true)
            installed.size == 1 -> {
                UnifiedPush.saveDistributor(activity, installed.first())
                then(true)
            }
            installed.isEmpty() -> then(false)
            else -> UnifiedPush.tryPickDistributor(activity, then)
        }
    }

    /**
     * Asks the distributor for an endpoint, tied to the server's key. The
     * answer comes to [PushReceiver].
     */
    suspend fun register(context: Context, core: Core) {
        UnifiedPush.register(context, vapid = core.pushKey())
        remember(context, true)
    }

    /** Turns it off: the distributor forgets this app, and so does the server. */
    suspend fun unregister(context: Context, core: Core) {
        stop(context)
        // Offline, the server keeps a target that its push service will
        // refuse; the server then drops it.
        try {
            core.clearPush()
        } catch (_: CoreException) {
        }
    }

    /** The distributor is done with this app, or the person signed out. */
    fun stop(context: Context) {
        if (_wanted.value) UnifiedPush.unregister(context)
        remember(context, false)
    }

    /**
     * When the app opens: registers again, as the connector asks, so that
     * a distributor that was replaced or removed is noticed.
     */
    suspend fun renew(context: Context, core: Core) {
        if (!_wanted.value) return
        if (UnifiedPush.getAckDistributor(context) == null) {
            unregister(context, core)
        } else {
            register(context, core)
        }
    }
}
