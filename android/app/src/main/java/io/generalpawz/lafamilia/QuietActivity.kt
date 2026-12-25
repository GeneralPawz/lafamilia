package io.generalpawz.lafamilia

import android.content.Context
import android.content.Intent
import android.graphics.Color
import android.os.Bundle
import android.view.WindowManager
import androidx.activity.ComponentActivity
import androidx.activity.SystemBarStyle
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import androidx.activity.viewModels
import io.generalpawz.lafamilia.ui.health.QuietModel
import io.generalpawz.lafamilia.ui.health.QuietScreen

/**
 * The screen of an attack that is on: black, few words, big buttons, and
 * everything saved at once. It is a task of its own (see the manifest), so
 * that going back never shows the bright app, and it is kept out of the
 * recents and of screenshots. It is not shown over the lock screen.
 */
class QuietActivity : ComponentActivity() {
    private val model: QuietModel by viewModels()

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        window.addFlags(WindowManager.LayoutParams.FLAG_SECURE)
        // Dim for this window only: the phone's own brightness comes back with the screen.
        window.attributes = window.attributes.also { it.screenBrightness = DIM }
        enableEdgeToEdge(
            statusBarStyle = SystemBarStyle.dark(Color.TRANSPARENT),
            navigationBarStyle = SystemBarStyle.dark(Color.TRANSPARENT),
        )
        if (savedInstanceState == null) model.open(intent.getStringExtra(KEY), intent.getLongExtra(AT, 0L).takeIf { it > 0 })
        setContent { QuietScreen(model, ::finish) }
    }

    override fun onNewIntent(intent: Intent) {
        super.onNewIntent(intent)
        setIntent(intent)
        model.open(intent.getStringExtra(KEY), intent.getLongExtra(AT, 0L).takeIf { it > 0 })
    }

    override fun onResume() {
        super.onResume()
        // Another phone or the notification may have changed it meanwhile.
        model.again()
    }

    companion object {
        private const val KEY = "key"
        private const val AT = "at"
        private const val DIM = 0.2f

        /**
         * What opens the screen: the attack that [key] names, or with `null` the
         * person's own, which is begun if none is on. [at] is the moment of a tap
         * that could not be saved yet, so that it is the start of the attack.
         */
        fun intent(context: Context, key: String?, at: Long? = null): Intent =
            Intent(context, QuietActivity::class.java)
                // Another key is another intent, also to Android.
                .setAction("quiet:$key")
                .apply {
                    if (key != null) putExtra(KEY, key)
                    if (at != null) putExtra(AT, at)
                }
                .addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)

        fun open(context: Context, key: String?, at: Long? = null) = context.startActivity(intent(context, key, at))
    }
}
