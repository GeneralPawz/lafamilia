package io.generalpawz.lafamilia

import android.os.Bundle
import androidx.activity.ComponentActivity
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.ui.Modifier
import androidx.compose.ui.res.stringResource
import io.generalpawz.lafamilia.ui.kit.LaFamiliaTheme
import io.generalpawz.lafamilia.ui.kit.Look
import io.generalpawz.lafamilia.ui.kit.Page

/** Says what happens to health data that other apps have noted. Android links here from its question. */
class HealthReasonActivity : ComponentActivity() {
    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        enableEdgeToEdge()
        setContent {
            LaFamiliaTheme("health") {
                Box(Modifier.fillMaxSize().background(Look.tones.wash)) {
                    Page(stringResource(R.string.nav_health)) {
                        item { Text(stringResource(R.string.health_connect_reason), style = MaterialTheme.typography.bodyLarge) }
                    }
                }
            }
        }
    }
}
