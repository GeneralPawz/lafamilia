package io.generalpawz.lafamilia

import android.content.Intent
import android.graphics.Bitmap
import android.graphics.BitmapFactory
import android.os.SystemClock
import androidx.test.platform.app.InstrumentationRegistry
import androidx.test.uiautomator.By
import androidx.test.uiautomator.BySelector
import androidx.test.uiautomator.UiDevice
import androidx.test.uiautomator.UiObject2
import androidx.test.uiautomator.Until
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertTrue
import org.junit.Before

/** What every device test needs: the phone, the demo family's core, pictures and the way to open a screen. */
abstract class Phone {
    protected val instrumentation = InstrumentationRegistry.getInstrumentation()
    protected val device: UiDevice = UiDevice.getInstance(instrumentation)
    protected val context get() = instrumentation.targetContext
    protected val core get() = DemoApp.demo

    protected fun shell(command: String): String = device.executeShellCommand(command)

    @Before
    fun setUp() {
        shell("mkdir -p $SHOTS")
        shell("pm grant ${context.packageName} android.permission.POST_NOTIFICATIONS")
        shell("cmd locale set-app-locales ${context.packageName} --locales de-DE")
        // The app hears of its language a moment later; what it writes until then is in the phone's.
        val until = SystemClock.uptimeMillis() + 15_000
        while (context.resources.configuration.locales[0].language != "de" && SystemClock.uptimeMillis() < until) SystemClock.sleep(200)
        assertEquals("the app's language", "de", context.resources.configuration.locales[0].language)
        if (!device.isScreenOn) device.wakeUp()
        shell("wm dismiss-keyguard")
        device.setOrientationNatural()
    }

    protected fun shot(name: String) {
        shell("screencap -p $SHOTS/$name.png")
    }

    protected fun picture(name: String): Bitmap {
        shot(name)
        // The shell wrote it: read it back through the shell as well.
        val bytes = instrumentation.uiAutomation.executeShellCommand("cat $SHOTS/$name.png")
            .let { android.os.ParcelFileDescriptor.AutoCloseInputStream(it).use { stream -> stream.readBytes() } }
        return BitmapFactory.decodeByteArray(bytes, 0, bytes.size)
    }

    protected fun open(route: String? = null) {
        context.startActivity(
            Intent(context, MainActivity::class.java).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK or Intent.FLAG_ACTIVITY_CLEAR_TASK)
                .apply { if (route != null) putExtra(MainActivity.ROUTE, route) },
        )
        assertTrue("the app did not come", device.wait(Until.hasObject(By.pkg(context.packageName).depth(0)), 20_000))
    }

    protected fun see(what: BySelector, millis: Long = 15_000): UiObject2 {
        val found = device.wait(Until.findObject(what), millis)
        if (found == null) shot("missing-${System.currentTimeMillis() % 100_000}")
        assertNotNull("not on screen: $what", found)
        return found!!
    }

    protected fun text(part: String) = By.textContains(part)

    /** Swipes a page up, a little at a time, until [what] is on it: for what lies below the fold. */
    protected fun scrollTo(what: BySelector): UiObject2 {
        var tries = 0
        while (!device.hasObject(what) && tries++ < 14) {
            device.swipe(device.displayWidth / 3, device.displayHeight * 3 / 4, device.displayWidth / 3, device.displayHeight / 4, 12)
            SystemClock.sleep(350)
        }
        return see(what, 3_000)
    }

    /** The button of a page that has a heading of the same words: the lower one. */
    protected fun button(words: String): UiObject2 {
        see(By.text(words))
        return device.findObjects(By.text(words)).maxBy { it.visibleBounds.top }
    }

    protected fun note(line: String) = shell("log -t LaFamiliaDevice $line")

    protected companion object {
        const val SHOTS = "/data/local/tmp/lafamilia-shots"
    }
}
