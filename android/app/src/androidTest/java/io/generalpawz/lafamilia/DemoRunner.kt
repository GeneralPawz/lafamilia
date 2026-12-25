package io.generalpawz.lafamilia

import android.app.Application
import android.content.Context
import androidx.test.platform.app.InstrumentationRegistry
import androidx.test.runner.AndroidJUnitRunner
import java.io.File
import kotlinx.coroutines.runBlocking

/** A file of `demo/`, which the test's own package carries as assets. */
fun demoFile(name: String): ByteArray =
    InstrumentationRegistry.getInstrumentation().context.assets.open(name).use { it.readBytes() }

/**
 * Whether this run is for [FamilyTest], which wants the app as it is: its own
 * core, network and Keystore, against a real server. `scripts/device-test.sh`
 * says so by this file. (An instrumentation cannot be told before its
 * application is made, and a test package may name only one.)
 */
private val realApp get() = File("/data/local/tmp/lafamilia-real-app").exists()

/** Runs the real app with the demo family in it: a core that is real, and a server that is not. */
class DemoRunner : AndroidJUnitRunner() {
    override fun newApplication(loader: ClassLoader, name: String, context: Context): Application =
        super.newApplication(loader, if (realApp) LaFamiliaApp::class.java.name else DemoApp::class.java.name, context)

    override fun callApplicationOnCreate(app: Application) {
        if (realApp) return super.callApplicationOnCreate(app)
        DemoApp.demo = demoCore(Stage.Full)
        runBlocking {
            DemoApp.demo.healthSetUp()
            DemoApp.demo.healthRecoveryConfirmed()
        }
        fillHealth(DemoApp.demo)
        super.callApplicationOnCreate(app)
    }
}
