package io.generalpawz.lafamilia

import android.content.Intent
import android.os.Bundle
import androidx.activity.ComponentActivity
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import androidx.activity.viewModels
import io.generalpawz.lafamilia.core.sharedAddress
import io.generalpawz.lafamilia.ui.AppScreen

class MainActivity : ComponentActivity() {
    internal val model: AppModel by viewModels()

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        enableEdgeToEdge()
        // After a rotation the same intent comes again; a sign-in is finished once.
        if (savedInstanceState == null) handle(intent)
        setContent { AppScreen(model) }
    }

    override fun onNewIntent(intent: Intent) {
        super.onNewIntent(intent)
        handle(intent)
    }

    /**
     * The browser comes back here with `<application id>:/oauth?…`, and a
     * notification with the screen it is about.
     */
    private fun handle(intent: Intent?) {
        intent?.getStringExtra(ROUTE)?.let(model::show)
        // A page shared from the browser is taken for a recipe.
        if (intent?.action == Intent.ACTION_SEND) {
            val text = intent.getStringExtra(Intent.EXTRA_TEXT).orEmpty()
            model.show("kitchen_import/" + (sharedAddress(text) ?: NO_ADDRESS))
            return
        }
        val data = intent?.data ?: return
        if (intent.action == Intent.ACTION_VIEW && data.scheme == BuildConfig.APPLICATION_ID) {
            model.finishSignIn(data.toString())
        }
    }

    companion object {
        /** The extra that names a screen to open: a section of the menu, and after a slash what is open in it. */
        const val ROUTE = "route"

        /** In place of the address: something was shared, and there was none in it. */
        const val NO_ADDRESS = "-"
    }
}
