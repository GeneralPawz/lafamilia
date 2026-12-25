package io.generalpawz.lafamilia

import android.Manifest
import android.app.Notification
import android.app.NotificationManager
import android.content.Context
import androidx.test.core.app.ApplicationProvider
import io.generalpawz.lafamilia.core.Core
import io.generalpawz.lafamilia.core.EmergencyDraft
import io.generalpawz.lafamilia.core.PhoneNumber
import io.generalpawz.lafamilia.platform.EmergencyLock
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.Shadows.shadowOf
import org.robolectric.annotation.Config

/** The emergency card on the lock screen: only one's own, only when asked for, and gone with the card. */
@RunWith(RobolectricTestRunner::class)
@Config(sdk = [36], qualifiers = "de", application = DemoApp::class)
class EmergencyLockTest {
    private val context: Context = ApplicationProvider.getApplicationContext()
    private lateinit var core: Core

    @Before
    fun setUp() {
        shadowOf(context as android.app.Application).grantPermissions(Manifest.permission.POST_NOTIFICATIONS)
        core = demoCore(Stage.Full)
        DemoApp.demo = core
    }

    private fun shown() = shadowOf(context.getSystemService(NotificationManager::class.java)).allNotifications

    private fun save(allergies: String) =
        core.saveEmergencyCard(SPACE, EmergencyDraft("ada", "b_pos", allergies, "", "", listOf(PhoneNumber("Grace", "0361 5550178")), "", ""), null)

    @Test
    fun itIsOffUntilAskedForAndThenReadableOnALockedPhone() {
        save("Latex")
        EmergencyLock.refresh(context, core)
        assertTrue(shown().isEmpty())

        EmergencyLock.set(context, core, true)
        val one = shown().single()
        assertEquals(Notification.VISIBILITY_PUBLIC, one.visibility)
        val text = one.extras.getCharSequence(Notification.EXTRA_BIG_TEXT).toString()
        assertEquals("Allergien: Latex\nBlutgruppe: B positiv\nIm Notfall anrufen: Grace 0361 5550178", text)

        save("Nüsse")
        EmergencyLock.refresh(context, core)
        assertTrue(shown().single().extras.getCharSequence(Notification.EXTRA_BIG_TEXT).toString().contains("Nüsse"))
        EmergencyLock.set(context, core, false)
        assertTrue(shown().isEmpty())
    }

    @Test
    fun itGoesWithTheCardAndDoesNotComeBackByItself() {
        save("Latex")
        EmergencyLock.set(context, core, true)
        core.deleteEmergencyCard(SPACE, "ada")
        EmergencyLock.refresh(context, core)
        assertTrue(shown().isEmpty())
        save("Latex")
        EmergencyLock.refresh(context, core)
        assertTrue(shown().isEmpty())
        assertFalse(EmergencyLock.isOn(context))
    }

    @Test
    fun signingOutTakesItDown() {
        save("Latex")
        EmergencyLock.set(context, core, true)
        EmergencyLock.clear(context)
        assertTrue(shown().isEmpty())
        assertFalse(EmergencyLock.isOn(context))
    }

    @Test
    fun whoeverSignsInNextHasNotChosenIt() {
        save("Latex")
        // Chosen by somebody else, whose sign-in ended without a word.
        context.getSharedPreferences("emergency", 0).edit().putString("for", "ben $SPACE").commit()
        EmergencyLock.refresh(context, core)
        assertTrue(shown().isEmpty())
        assertFalse(EmergencyLock.isOn(context))
    }

    @Test
    fun itGoesWhenTheSignInHasEnded() {
        save("Latex")
        EmergencyLock.set(context, core, true)
        assertEquals(1, shown().size)
        EmergencyLock.refresh(context, demoCore(Stage.SignedOut))
        assertTrue(shown().isEmpty())
        assertFalse(EmergencyLock.isOn(context))
    }
}
