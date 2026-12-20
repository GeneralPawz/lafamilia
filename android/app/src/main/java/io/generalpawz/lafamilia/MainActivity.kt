package io.generalpawz.lafamilia

import android.content.Intent
import android.os.Bundle
import androidx.activity.ComponentActivity
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import androidx.activity.viewModels
import io.generalpawz.lafamilia.ui.AppScreen
import io.generalpawz.lafamilia.ui.LaFamiliaTheme

class MainActivity : ComponentActivity() {
    private val model: AppModel by viewModels()

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        enableEdgeToEdge()
        // After a rotation the same intent comes again; a sign-in is finished once.
        if (savedInstanceState == null) handle(intent)
        setContent { LaFamiliaTheme { AppScreen(model) } }
    }

    override fun onNewIntent(intent: Intent) {
        super.onNewIntent(intent)
        handle(intent)
    }

    /** The browser comes back here with `<application id>:/oauth?…`. */
    private fun handle(intent: Intent?) {
        val data = intent?.data ?: return
        if (intent.action == Intent.ACTION_VIEW && data.scheme == BuildConfig.APPLICATION_ID) {
            model.finishSignIn(data.toString())
        }
    }
}
