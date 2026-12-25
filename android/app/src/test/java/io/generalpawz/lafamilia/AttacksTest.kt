package io.generalpawz.lafamilia

import android.Manifest
import android.app.NotificationManager
import android.content.Context
import android.content.Intent
import androidx.test.core.app.ApplicationProvider
import io.generalpawz.lafamilia.core.AttackState
import io.generalpawz.lafamilia.core.Core
import io.generalpawz.lafamilia.core.Effect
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
        assertTrue(shadowOf(shown().single().actions[0].actionIntent).isBroadcastIntent)
        assertTrue(shadowOf(shown().single().actions[1].actionIntent).isActivityIntent)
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
    fun discreetHasNoButtonThatNamesHealthWhenTheQuestionAfterTwoHoursIsDue() {
        startAttack(core, 200, 20)
        core.setHealthPrefs(HealthPrefs(true, false))
        Attacks.refresh(context, core)
        assertEquals(listOf("Magst du kurz etwas eintragen?"), titles())
        // Nothing to read on a locked phone: the tap opens the screen, which asks.
        assertEquals(emptyList<String>(), buttons())
    }

    @Test
    fun discreetDoesNotGuessTheMedicineBehindItsButton() {
        val key = startAttack(core, 110, 15)
        core.setHealthPrefs(HealthPrefs(true, false))
        Attacks.refresh(context, core)
        val take = shown().single().actions[0].actionIntent
        val intent = shadowOf(take).savedIntent
        assertEquals("", intent.getStringExtra(AttackReceiver.MEDICINE))
        AttackReceiver().act(context.applicationContext as LaFamiliaApp, intent)
        val doses = core.migraineNow(System.currentTimeMillis()).running.single().attack.doses
        assertEquals(2, doses.size)
        assertEquals("", doses.maxByOrNull { it.at }!!.medicine)
        assertEquals(key, intent.getStringExtra(AttackReceiver.KEY))
    }

    @Test
    fun eachAnswerOfTheQuestionAfterTwoHoursIsStoredAsItself() {
        val key = startAttack(core, 200, 20)
        core.setHealthPrefs(HealthPrefs(false, false))
        Attacks.refresh(context, core)
        assertEquals(listOf("Schmerz weg", "Besser", "Nicht besser"), buttons())
        val intents = shown().single().actions.map { shadowOf(it.actionIntent).savedIntent }
        // To Android three intents that differ in an extra would be one: they differ in the action.
        assertEquals(3, intents.map { it.action }.toSet().size)
        val effect = { core.migraineNow(System.currentTimeMillis()).running.single().attack.doses.first().effect }
        for ((intent, expected) in intents.zip(listOf(Effect.FREE, Effect.BETTER, Effect.NONE))) {
            core.migraineEffect(key, Effect.NOT_SAID, System.currentTimeMillis())
            AttackReceiver().act(context.applicationContext as LaFamiliaApp, intent)
            assertEquals(expected, effect())
        }
        // Something that is not one of the three writes nothing.
        core.migraineEffect(key, Effect.NOT_SAID, System.currentTimeMillis())
        AttackReceiver().act(context.applicationContext as LaFamiliaApp, Intent("nonsense").putExtra(AttackReceiver.KEY, key))
        assertEquals(Effect.NOT_SAID, effect())
    }

    @Test
    fun anAttackOfAChildSaysWhoseItIs() {
        runBlocking {
            core.healthSetUpChild("katherine", listOf("grace"))
            core.migraineTurnOn("katherine", java.time.LocalDate.now().minusDays(10).toString())
        }
        core.migraineStart("katherine", System.currentTimeMillis() - 30 * 60_000L, java.time.ZoneId.systemDefault().id, false)
        startAttack(core, 110, 15)
        core.setHealthPrefs(HealthPrefs(false, false))
        Attacks.refresh(context, core)
        assertEquals(2, shown().size)
        val own = titles().filter { it.startsWith("Seit ") }
        val hers = titles().filter { it.startsWith("Katherine: Seit ") }
        assertEquals(titles().toString(), 1, own.size)
        assertEquals(titles().toString(), 1, hers.size)
        // Discreet, the name alone tells them apart and says nothing about health.
        core.setHealthPrefs(HealthPrefs(true, false))
        Attacks.refresh(context, core)
        assertEquals(setOf("Magst du kurz etwas eintragen?", "Magst du kurz etwas für Katherine eintragen?"), titles().toSet())
    }

    @Test
    fun whatWasShownGoesWhenNobodyIsSignedInAnyMore() {
        startAttack(core, 110, 15)
        Attacks.refresh(context, core)
        assertEquals(1, shown().size)
        Attacks.clear(context)
        assertTrue(shown().isEmpty())
        assertEquals(null, Attacks.view.value)
    }

    @Test
    fun theWidgetFollowsASavedStartAndForgetsAFailedOne() {
        Attacks.failedStart = System.currentTimeMillis() - 1_000
        Attacks.refresh(context, core)
        assertNotNull(Attacks.view.value!!.failedAt)
        startAttack(core, 5)
        Attacks.refresh(context, core)
        val seen = Attacks.view.value!!
        assertNotNull(seen.mine)
        // An attack of the person that runs is the proof that the start was saved.
        assertEquals(null, seen.failedAt)
        assertTrue(seen.ownEnabled)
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
        // "Vorbei" opens the screen, which asks and can take it back; the notification goes when the core says it is over.
        assertTrue(shadowOf(shown().single().actions[1].actionIntent).isActivityIntent)
        core.migraineEnd(key, System.currentTimeMillis())
        Attacks.refresh(context, core)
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
