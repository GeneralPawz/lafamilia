package io.generalpawz.lafamilia

import android.app.Application
import android.content.Context
import androidx.test.platform.app.InstrumentationRegistry
import androidx.test.runner.AndroidJUnitRunner
import kotlinx.coroutines.runBlocking

/** A file of `demo/`, which the test's own package carries as assets. */
fun demoFile(name: String): ByteArray =
    InstrumentationRegistry.getInstrumentation().context.assets.open(name).use { it.readBytes() }

/** Runs the real app with the demo family in it: a core that is real, and a server that is not. */
class DemoRunner : AndroidJUnitRunner() {
    override fun newApplication(loader: ClassLoader, name: String, context: Context): Application =
        super.newApplication(loader, DemoApp::class.java.name, context)

    override fun callApplicationOnCreate(app: Application) {
        DemoApp.demo = demoCore(Stage.Full)
        runBlocking {
            DemoApp.demo.healthSetUp()
            DemoApp.demo.healthRecoveryConfirmed()
        }
        fillHealth(DemoApp.demo)
        super.callApplicationOnCreate(app)
    }
}
