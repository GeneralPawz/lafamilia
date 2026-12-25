package io.generalpawz.lafamilia

import android.app.Application
import androidx.test.core.app.ApplicationProvider
import io.generalpawz.lafamilia.core.Core
import io.generalpawz.lafamilia.ui.health.QuietModel
import io.generalpawz.lafamilia.ui.health.Step
import kotlinx.coroutines.runBlocking
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.Shadows.shadowOf
import org.robolectric.annotation.Config

/** What the model of the quiet screen keeps and takes back, without drawing anything. */
@RunWith(RobolectricTestRunner::class)
@Config(sdk = [36], qualifiers = "de", application = DemoApp::class)
class QuietModelTest {
    private lateinit var core: Core
    private lateinit var model: QuietModel

    @Before
    fun setUp() {
        core = demoCore(Stage.Full)
        DemoApp.demo = core
        runBlocking { core.healthSetUp() }
        fillAttacks(core)
        model = QuietModel(ApplicationProvider.getApplicationContext<Application>())
    }

    /** The model works on the main thread and on IO: let both run until [done]. */
    private fun until(done: () -> Boolean) {
        val end = System.currentTimeMillis() + 15_000
        while (!done() && System.currentTimeMillis() < end) {
            shadowOf(android.os.Looper.getMainLooper()).idle()
            Thread.sleep(20)
        }
        assertTrue("did not come in time", done())
    }

    @Test
    fun anAttackThatIsMinutesOldCanBeTakenBackWhoeverBeganIt() {
        val key = startAttack(core, 1)
        model.open(key)
        until { model.loaded && model.attack != null }
        assertNotNull(model.undo)
        assertTrue(model.undo!!.mistake)
    }

    @Test
    fun afterTenMinutesTheCoreRefusesAndTheOfferIsGone() {
        val key = startAttack(core, 30)
        model.open(key)
        until { model.loaded && model.attack != null }
        assertNull(model.undo)
    }

    @Test
    fun aTapThatWasNotSavedStaysSaidWhenTheScreenComesBack() {
        val key = startAttack(core, 110, 15)
        model.open(key)
        until { model.loaded && model.attack != null }
        // Ended on another phone: the next tap is refused for good.
        core.migraineEnd(key, System.currentTimeMillis() - 60_000)
        model.take(null)
        until { model.failure != null }
        assertNull("a refusal that can never work offers no retry", model.failure!!.again)
        model.again()
        Thread.sleep(300)
        shadowOf(android.os.Looper.getMainLooper()).idle()
        assertNotNull(model.failure)
        model.dismissFailure()
        assertNull(model.failure)
    }

    @Test
    fun theEndOpensTheQuestionAfterAnEndTap() {
        val key = startAttack(core, 110, 15)
        model.open(key, end = true)
        until { model.loaded && model.attack != null && model.step == Step.End }
        assertFalse(model.attack!!.endNeedsTime)
    }

    @Test
    fun aScreenThatComesBackAfterTheProcessDiedBeginsNothing() {
        model.open(null, begin = false)
        until { model.loaded }
        assertTrue(model.opened)
        assertNull(model.attack)
        assertTrue(core.migraineNow(System.currentTimeMillis()).running.isEmpty())
    }
}
