package io.generalpawz.lafamilia

import android.Manifest
import android.app.NotificationManager
import android.content.Context
import android.content.Intent
import androidx.test.core.app.ApplicationProvider
import io.generalpawz.lafamilia.core.AttackState
import io.generalpawz.lafamilia.core.Core
import io.generalpawz.lafamilia.core.HealthPrefs
import io.generalpawz.lafamilia.platform.AttackReceiver
import io.generalpawz.lafamilia.platform.Attacks
import kotlinx.coroutines.runBlocking
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.Shadows.shadowOf
import org.robolectric.annotation.Config

/** What the phone shows of an attack that is on: one silent notification each, neutral when asked to be, and the taps in it. */
@RunWith(RobolectricTestRunner::class)
@Config(sdk = [36], qualifiers = "de", application = DemoApp::class)
class AttacksTest {
    private val context: Context = ApplicationProvider.getApplicationContext()
    private lateinit var core: Core

    @Before
    fun setUp() {
        shadowOf(context as android.app.Application).grantPermissions(Manifest.permission.POST_NOTIFICATIONS)
        core = demoCore(Stage.Full)
        DemoApp.demo = core
        runBlocking { core.healthSetUp() }
        fillAttacks(core)
    }

    private fun shown() = shadowOf(context.getSystemService(NotificationManager::class.java)).allNotifications

    private fun titles() = shown().map { it.extras.getString(android.app.Notification.EXTRA_TITLE).orEmpty() }

    private fun buttons() = shown().flatMap { it.actions.orEmpty().map { action -> action.title.toString() } }

    @Test
    fun anAttackThatRunsHasOneSilentNotificationWithTwoButtons() {
        startAttack(core, 110, 15)
        // The phone is discreet unless the person says otherwise.
        core.setHealthPrefs(HealthPrefs(false, false))
        val next = Attacks.refresh(context, core)
        assertEquals(1, shown().size)
        assertTrue(titles().toString(), titles().single().startsWith("Seit "))
        assertEquals(listOf("Ibuprofen genommen", "Vorbei"), buttons())
        assertTrue(shown().single().actions.all { shadowOf(it.actionIntent).isBroadcastIntent })
        assertEquals(NotificationManager.IMPORTANCE_LOW, context.getSystemService(NotificationManager::class.java).getNotificationChannel("attack").importance)
        assertEquals("Was gerade läuft", context.getSystemService(NotificationManager::class.java).getNotificationChannel("attack").name.toString())
        // The core says when something changes by itself: the alarm is set for it.
        assertNotNull(next)
        // The same attack is the same notification, not a second.
        Attacks.refresh(context, core)
        assertEquals(1, shown().size)
    }

    @Test
    fun noAttackNoNotification() {
        assertEquals(null, Attacks.refresh(context, core))
        assertTrue(shown().isEmpty())
    }

    @Test
    fun discreetNamesNothingOfHealth() {
        startAttack(core, 110, 15)
        core.setHealthPrefs(HealthPrefs(true, false))
        Attacks.refresh(context, core)
        assertEquals(listOf("Magst du kurz etwas eintragen?"), titles())
        assertEquals(listOf("Genommen", "Vorbei"), buttons())
        assertFalse(shown().single().extras.keySet().any { shown().single().extras.get(it)?.toString()?.contains("Ibuprofen") == true })
    }

    @Test
    fun withTheScreenLockAskedForNoMedicineHasAName() {
        startAttack(core, 110, 15)
        core.setHealthPrefs(HealthPrefs(false, true))
        core.healthLock()
        Attacks.refresh(context, core)
        assertEquals(listOf("Medikament genommen", "Vorbei"), buttons())
        assertFalse(shown().single().extras.keySet().any { shown().single().extras.get(it)?.toString()?.contains("Ibuprofen") == true })
    }

    @Test
    fun theButtonsOfANotificationAreTakenFromTheCoreAndTheNotificationGoesWhenTheAttackEnds() {
        val key = startAttack(core, 110, 15)
        Attacks.refresh(context, core)
        val take = Intent(AttackReceiver.TAKE).putExtra(AttackReceiver.KEY, key).putExtra(AttackReceiver.MEDICINE, core.migraineMedicines("ada").first().id)
        AttackReceiver().act(context.applicationContext as LaFamiliaApp, take)
        assertEquals(2, core.migraineNow(System.currentTimeMillis()).running.single().attack.doses.size)
        AttackReceiver().act(context.applicationContext as LaFamiliaApp, Intent(AttackReceiver.END).putExtra(AttackReceiver.KEY, key))
        assertTrue(shown().isEmpty())
        assertTrue(core.migraineNow(System.currentTimeMillis()).running.isEmpty())
    }

    @Test
    fun aTapTheCoreRefusesIsSaidInTheNotificationAndNotNoted() {
        val key = startAttack(core, 110, 15)
        Attacks.refresh(context, core)
        core.migraineEnd(key, System.currentTimeMillis() - 60_000)
        AttackReceiver().act(context.applicationContext as LaFamiliaApp, Intent(AttackReceiver.TAKE).putExtra(AttackReceiver.KEY, key))
        assertEquals(listOf("Nicht notiert"), titles())
    }

    @Test
    fun anAttackAfterHoursWithoutASignOpensTheScreenInsteadOfEndingAtAGuess() {
        val key = startAttack(core, 400)
        Attacks.refresh(context, core)
        val run = core.migraineNow(System.currentTimeMillis()).running.single()
        assertTrue(run.endNeedsTime)
        assertEquals(AttackState.RUNNING, run.attack.state)
        assertEquals(key, run.key)
        // "Vorbei" is a button that opens the screen, not one that writes.
        assertTrue(shadowOf(shown().single().actions[1].actionIntent).isActivityIntent)
    }
}
