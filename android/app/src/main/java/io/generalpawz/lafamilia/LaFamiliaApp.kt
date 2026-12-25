package io.generalpawz.lafamilia

import android.app.Application
import io.generalpawz.lafamilia.core.Core
import io.generalpawz.lafamilia.core.CoreConfig
import io.generalpawz.lafamilia.core.PlainHttp
import io.generalpawz.lafamilia.platform.KeystoreSecureStore
import io.generalpawz.lafamilia.platform.Live
import io.generalpawz.lafamilia.platform.OkHttpTransport
import io.generalpawz.lafamilia.platform.Push
import java.io.File

open class LaFamiliaApp : Application() {
    override fun onCreate() {
        super.onCreate()
        Push.load(this)
    }

    /**
     * Whether screens that show health keep themselves out of pictures of the
     * screen. Always, on a phone; a test that looks at them says no.
     */
    open val hidesFromPictures: Boolean get() = true

    /** Tells while the app is open that others have changed something. */
    val live: Live by lazy { Live(this) }

    /**
     * The engine that Android and iPhone share. Opening it reads the local
     * database and may create the Keystore key, so the first access belongs
     * on a background thread.
     */
    open val core: Core by lazy {
        Core.open(
            CoreConfig(
                dbPath = File(filesDir, "lafamilia.db").path,
                clientId = "lafamilia-android",
                // The manifest claims this scheme for MainActivity.
                redirectUri = "${BuildConfig.APPLICATION_ID}:/oauth",
                filesDir = File(filesDir, "photos").path,
                appVersion = BuildConfig.VERSION_NAME,
                // Plain http to this machine, in debug builds only; the debug
                // network security config allows the same hosts.
                plainHttp = if (BuildConfig.DEBUG) PlainHttp.LOOPBACK else PlainHttp.NEVER,
            ),
            OkHttpTransport(),
            KeystoreSecureStore(this),
        )
    }
}
