package io.generalpawz.lafamilia

import android.app.KeyguardManager
import android.appwidget.AppWidgetHost
import android.appwidget.AppWidgetHostView
import android.appwidget.AppWidgetManager
import android.content.ComponentName
import android.content.Intent
import android.graphics.Bitmap
import android.graphics.BitmapFactory
import android.graphics.Color
import android.graphics.Point
import android.os.Build
import android.os.Process
import android.os.SystemClock
import android.view.Gravity
import android.widget.FrameLayout
import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.platform.app.InstrumentationRegistry
import androidx.test.runner.lifecycle.ActivityLifecycleMonitorRegistry
import androidx.test.runner.lifecycle.Stage
import androidx.test.uiautomator.By
import androidx.test.uiautomator.BySelector
import androidx.test.uiautomator.UiDevice
import androidx.test.uiautomator.UiObject2
import androidx.test.uiautomator.Until
import io.generalpawz.lafamilia.core.EmergencyDraft
import io.generalpawz.lafamilia.core.HealthPrefs
import io.generalpawz.lafamilia.core.PhoneNumber
import io.generalpawz.lafamilia.core.RepeatRule
import io.generalpawz.lafamilia.core.TaskDraft
import io.generalpawz.lafamilia.platform.QuietReceiver
import io.generalpawz.lafamilia.platform.EmergencyLock
import io.generalpawz.lafamilia.platform.Reminders
import java.time.LocalDate
import java.time.LocalDateTime
import java.time.ZoneId
import java.time.format.DateTimeFormatter
import kotlin.math.cos
import kotlin.math.sin
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertTrue
import org.junit.Assume.assumeTrue
import org.junit.Before
import org.junit.FixMethodOrder
import org.junit.Test
import org.junit.runner.RunWith
import org.junit.runners.MethodSorters

/**
 * The real app on a real Android, touched from outside like a phone: what the
 * pictures of the other tests cannot show. Every step leaves a picture in
 * [SHOTS], for a person to look at.
 */
@RunWith(AndroidJUnit4::class)
@FixMethodOrder(MethodSorters.NAME_ASCENDING)
class DeviceTest : Phone() {
    @After
    fun leave() {
        core.migraineNow(System.currentTimeMillis()).running.forEach { core.migraineEnd(it.key, System.currentTimeMillis()) }
        device.pressHome()
    }

    /** How much of one processor the app used while nobody touched it, in percent. */
    private fun idle(millis: Long = 6_000): Long {
        SystemClock.sleep(2_500)
        val before = Process.getElapsedCpuTime()
        SystemClock.sleep(millis)
        return (Process.getElapsedCpuTime() - before) * 100 / millis
    }

    // --- the round menu ---------------------------------------------------------

    /** A point on a ring of the menu: [degrees] from straight left, upwards. */
    private fun onRing(orb: Point, radiusDp: Int, degrees: Double): Point {
        val r = radiusDp * context.resources.displayMetrics.density
        val a = Math.toRadians(degrees)
        return Point((orb.x - r * cos(a)).toInt(), (orb.y - r * sin(a)).toInt())
    }

    @Test
    fun a_theRoundMenuTurnsAndOpens() {
        open()
        val orb = see(By.desc("Menü")).visibleCenter
        shot("a1-today")
        device.click(orb.x, orb.y)
        see(By.desc("Menü schließen"))
        SystemClock.sleep(600)
        shot("a2-ring")
        // Round the ring with a finger, slowly, as somebody looking for something.
        device.swipe(Array(12) { onRing(orb, 108, 80.0 - it * 6) }, 6)
        SystemClock.sleep(900)
        shot("a3-turned")
        // And with a fling.
        device.swipe(Array(6) { onRing(orb, 108, 15.0 + it * 12) }, 2)
        SystemClock.sleep(1200)
        shot("a4-flung")
        // The names, by holding the round button.
        device.swipe(orb.x, orb.y, orb.x, orb.y, 120)
        SystemClock.sleep(600)
        shot("a5-names")
        device.swipe(orb.x, orb.y, orb.x, orb.y, 120)
        // A module opens the outer ring; one of that opens a page.
        val module = onRing(orb, 108, 45.0)
        device.click(module.x, module.y)
        SystemClock.sleep(900)
        shot("a6-outer")
        device.swipe(Array(12) { onRing(orb, 192, 75.0 - it * 5) }, 6)
        SystemClock.sleep(900)
        shot("a7-outer-turned")
        val section = onRing(orb, 192, 45.0)
        device.click(section.x, section.y)
        see(By.desc("Menü"))
        SystemClock.sleep(900)
        shot("a8-page")
        // Back closes nothing that is closed: it leads back to today.
        device.pressBack()
        see(text("Ada"))
    }

    @Test
    fun b_nothingRunsWhileNobodyTouches() {
        open()
        see(By.desc("Menü"))
        val today = idle()
        device.pressHome()
        val behind = idle()
        note("idle today $today% behind $behind%")
        assertTrue("Today uses $today % of a processor while it rests", today < 40)
        assertTrue("the app uses $behind % of a processor in the background", behind < 5)
    }

    // --- the home in 3D ----------------------------------------------------------

    @Test
    fun y_theHomeInThreeDimensions() {
        open("home_view_3d")
        SystemClock.sleep(6_000)
        val before = picture("c1-home")
        val (w, h) = device.displayWidth to device.displayHeight
        device.swipe(w / 4, h / 2, w * 3 / 4, h / 2, 30)
        SystemClock.sleep(1_500)
        val turned = picture("c2-turned")
        assertTrue("the view did not turn", differs(before, turned) > 0.02)
        assertTrue("the rooms are black", black(before) < 0.02)
        val resting = idle()
        device.pressHome()
        val behind = idle()
        note("3D resting $resting% behind $behind%")
        assertTrue("the 3D view uses $behind % of a processor in the background", behind < 5)
        assertTrue("the 3D view uses $resting % of a processor while nothing moves", resting < 40)
    }

    /** The part of the picture's middle that is as good as black: shade is never that dark here. */
    private fun black(a: Bitmap): Double {
        var dark = 0
        var all = 0
        for (x in a.width / 8 until a.width * 7 / 8 step 7) for (y in a.height / 5 until a.height * 3 / 4 step 7) {
            all++
            if (Color.luminance(a.getPixel(x, y)) < 0.021f) dark++
        }
        return dark.toDouble() / all
    }

    /** The part of the picture's middle that is another colour. */
    private fun differs(a: Bitmap, b: Bitmap): Double {
        var other = 0
        var all = 0
        for (x in a.width / 8 until a.width * 7 / 8 step 7) for (y in a.height / 5 until a.height * 3 / 4 step 7) {
            all++
            if (a.getPixel(x, y) != b.getPixel(x, y)) other++
        }
        return other.toDouble() / all
    }

    @Test
    fun d_thePlanMovesUnderTwoFingers() {
        open("home_plan")
        see(text("Erdgeschoss"))
        SystemClock.sleep(1_500)
        val before = picture("d1-plan")
        val plan = device.findObject(By.pkg(context.packageName).depth(0))
        plan.pinchOpen(0.5f, 900)
        SystemClock.sleep(1_000)
        assertTrue("two fingers did not zoom", differs(before, picture("d2-zoomed")) > 0.02)
    }

    // --- an attack of migraine -----------------------------------------------------

    @Test
    fun f_anAttackFromBeginningToEnd() {
        core.setHealthPrefs(HealthPrefs(false, false))
        open("health_migraine")
        see(text("Anfall beginnt")).click()
        // The black screen: nothing bright on the way there, which the recording shows.
        see(text("Vorbei"))
        SystemClock.sleep(700)
        val quiet = picture("e1-quiet")
        assertTrue("the quiet screen is not dark", quiet.getPixel(quiet.width / 2, quiet.height * 6 / 10) and 0xffffff < 0x202020)
        assertEquals(1, core.migraineNow(System.currentTimeMillis()).running.size)

        see(text("genommen")).click()
        see(text("Rückgängig"))
        shot("e2-taken")
        assertEquals(1, core.migraineNow(System.currentTimeMillis()).running.single().attack.doses.size)

        // The notification, and a dose from it.
        device.pressHome()
        device.openNotification()
        see(text("Seit "))
        SystemClock.sleep(800)
        shot("e3-notification")
        device.pressBack()

        // Back into it from the page, and to the end.
        open("health_migraine")
        see(text("Öffnen")).click()
        see(text("Vorbei")).click()
        see(text("Jetzt vorbei"))
        shot("e4-end")
        see(text("Jetzt vorbei")).click()
        see(text("Geht doch weiter"))
        shot("e5-over")
        assertTrue(core.migraineNow(System.currentTimeMillis()).running.isEmpty())
        // Back never shows the bright app behind it.
        device.pressBack()
        SystemClock.sleep(800)
        shot("e6-after-back")
    }

    @Test
    fun e_whatALockedPhoneShows() {
        // It sets a screen lock: never on somebody's phone.
        assumeTrue(Build.HARDWARE == "ranchu")
        core.setHealthPrefs(HealthPrefs(true, true))
        startAttack(core, 125, 1)
        Reminders.plan(context, core)
        // The phone shows as much as a phone can be set to show.
        shell("settings put secure lock_screen_show_notifications 1")
        shell("settings put secure lock_screen_allow_private_notifications 1")
        shell("settings put secure lock_screen_show_silent_notifications 1")
        whileLocked {
            shot("f1-locked")
            saysNothing()
            device.openNotification()
            SystemClock.sleep(1_500)
            shot("f2-locked-shade")
            see(text("Magst du kurz etwas eintragen?"))
            saysNothing()
        }
        // The lock screen takes its time to go, and a shade that is opened meanwhile closes with it.
        var tries = 0
        do {
            SystemClock.sleep(1_500)
            device.openNotification()
        } while (device.wait(Until.findObject(text("Magst du kurz etwas eintragen?")), 5_000) == null && ++tries < 4)
        see(text("Magst du kurz etwas eintragen?"))
        shot("f3-shade-discreet")
        saysNothing()
        device.pressBack()
    }

    /** Locks the phone with a PIN, wakes it, and takes the lock away again. */
    private fun whileLocked(look: () -> Unit) {
        shell("locksettings set-pin $PIN")
        try {
            device.sleep()
            SystemClock.sleep(2_000)
            device.wakeUp()
            SystemClock.sleep(2_000)
            assertTrue("the phone is not locked", context.getSystemService(KeyguardManager::class.java).isDeviceLocked)
            look()
        } finally {
            shell("locksettings clear --old $PIN")
            // Whatever is opened behind a lock screen that is still there never comes to the front.
            val keyguard = context.getSystemService(KeyguardManager::class.java)
            var tries = 0
            do {
                shell("wm dismiss-keyguard")
                SystemClock.sleep(1_500)
                // An open shade, or the question for a PIN that is gone, holds the lock screen.
                if (keyguard.isKeyguardLocked) {
                    device.sleep()
                    SystemClock.sleep(1_000)
                    device.wakeUp()
                    SystemClock.sleep(1_000)
                }
            } while (keyguard.isKeyguardLocked && ++tries < 6)
            check(!keyguard.isKeyguardLocked) { "the lock screen stays" }
        }
    }

    /** The card is made in the app, shown on the lock screen by its switch, and read there without unlocking. */
    @Test
    fun k_theEmergencyCardOnALockedPhone() {
        assumeTrue(Build.HARDWARE == "ranchu")
        // A phone that hides what is private: the card is meant to be seen all the same.
        shell("settings put secure lock_screen_show_notifications 1")
        shell("settings put secure lock_screen_allow_private_notifications 0")
        try {
            core.saveEmergencyCard(SPACE, EmergencyDraft("ada", "b_pos", "Latex", "", "", listOf(PhoneNumber("Grace", "0361 5550178")), "", ""), null)
            open("health_emergency")
            see(text("Latex")).click()
            see(text("Auf dem Sperrbildschirm")).click()
            SystemClock.sleep(1_500)
            shot("k1-card")
            whileLocked {
                device.openNotification()
                see(text("Latex"))
                SystemClock.sleep(800)
                shot("k2-locked")
            }
        } finally {
            shell("settings put secure lock_screen_allow_private_notifications 1")
            EmergencyLock.clear(context)
            core.deleteEmergencyCard(SPACE, "ada")
        }
    }

    private fun saysNothing() {
        for (word in listOf("Migräne", "Ibuprofen", "Schmerz", "Sumatriptan", "Anfall")) {
            assertTrue("a discreet phone says “$word”", !device.hasObject(text(word)))
        }
    }

    /** The widget as a launcher shows it: a tap begins, and the other half only asks about the end. */
    @Test
    fun i_theWidgetBeginsAnAttack() {
        val manager = AppWidgetManager.getInstance(context)
        shell("appwidget grantbind --package ${context.packageName} --user 0")
        open()
        see(By.desc("Menü"))
        lateinit var host: AppWidgetHost
        lateinit var view: AppWidgetHostView
        /** As a launcher does when the widget is given so many cells. */
        fun size(width: Int) = instrumentation.runOnMainSync {
            val dp = context.resources.displayMetrics.density
            view.updateAppWidgetSize(null, width, 90, width, 90)
            view.layoutParams = FrameLayout.LayoutParams((width * dp).toInt(), (90 * dp).toInt(), Gravity.CENTER)
        }
        var id = 0
        instrumentation.runOnMainSync {
            host = AppWidgetHost(context, 7)
            id = host.allocateAppWidgetId()
        }
        val provider = ComponentName(context, QuietReceiver::class.java)
        assertTrue("the widget may not be bound", manager.bindAppWidgetIdIfAllowed(id, provider))
        instrumentation.runOnMainSync {
            val activity = ActivityLifecycleMonitorRegistry.getInstance().getActivitiesInStage(Stage.RESUMED).first()
            host.startListening()
            view = host.createView(activity, id, manager.getAppWidgetInfo(id))
            val box = FrameLayout(activity).apply { setBackgroundColor(0xff5577aa.toInt()) }
            box.addView(view)
            activity.addContentView(box, FrameLayout.LayoutParams(FrameLayout.LayoutParams.MATCH_PARENT, FrameLayout.LayoutParams.MATCH_PARENT))
        }
        size(180)
        see(text("Beginnt jetzt"), 30_000)
        shot("i1-widget")
        see(text("Beginnt jetzt")).click()
        see(text("Seit "), 20_000)
        shot("i2-widget-running")
        assertTrue("two cells hold one button", !device.hasObject(text("Vorbei")))
        size(330)
        see(text("Vorbei"), 20_000)
        shot("i2-widget-wide")
        assertEquals(1, core.migraineNow(System.currentTimeMillis()).running.size)
        see(text("Vorbei")).click()
        // Nothing has ended yet: the quiet screen asks.
        see(text("Jetzt vorbei"))
        assertEquals(1, core.migraineNow(System.currentTimeMillis()).running.size)
        shot("i3-asks")
        instrumentation.runOnMainSync { host.deleteHost() }
    }

    // --- paper --------------------------------------------------------------------

    @Test
    fun g_theSummaryPrints() {
        open("health_migraine")
        see(text("Anfall beginnt"))
        var tries = 0
        while (!device.hasObject(text("Für die Praxis drucken")) && tries++ < 14) {
            device.swipe(device.displayWidth / 3, device.displayHeight * 3 / 4, device.displayWidth / 3, device.displayHeight / 4, 12)
            SystemClock.sleep(350)
        }
        see(text("Für die Praxis drucken")).click()
        see(By.text("Drucken")).click()
        assertTrue("Android's own print page did not come", device.wait(Until.hasObject(By.pkg("com.android.printspooler")), 20_000))
        SystemClock.sleep(6_000)
        shot("g1-print")
        device.pressBack()
    }

    // --- a reminder that rings ------------------------------------------------------

    @Test
    fun h_aTaskRingsOnTime() {
        val at = LocalDateTime.now().plusMinutes(2).withSecond(0)
        core.saveTask(
            "space-home",
            TaskDraft("", "Klingelt gleich", "", null, LocalDate.now().toString(), at.format(DateTimeFormatter.ofPattern("HH:mm")), RepeatRule.Never, listOf("ada"), false, 0u, false, emptyList()),
            LocalDate.now().toString(),
        )
        Reminders.plan(context, core)
        device.pressHome()
        device.openNotification()
        val wait = at.atZone(ZoneId.systemDefault()).toInstant().toEpochMilli() - System.currentTimeMillis() + 45_000
        see(text("Klingelt gleich"), wait)
        shot("h1-rings")
        device.pressBack()
    }

    private companion object {
        const val PIN = "4711"
    }
}
