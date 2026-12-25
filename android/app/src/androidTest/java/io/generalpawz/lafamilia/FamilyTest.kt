package io.generalpawz.lafamilia

import android.content.Intent
import android.net.ConnectivityManager
import android.os.SystemClock
import android.util.Log
import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.platform.app.InstrumentationRegistry
import androidx.test.uiautomator.By
import androidx.test.uiautomator.BySelector
import androidx.test.uiautomator.UiDevice
import androidx.test.uiautomator.UiObject2
import androidx.test.uiautomator.Until
import androidx.work.WorkInfo
import androidx.work.WorkManager
import io.generalpawz.lafamilia.core.Core
import io.generalpawz.lafamilia.core.CoreException
import io.generalpawz.lafamilia.core.CycleDayDraft
import io.generalpawz.lafamilia.core.CycleSettings
import io.generalpawz.lafamilia.core.HealthState
import io.generalpawz.lafamilia.core.MemberRole
import io.generalpawz.lafamilia.core.RepeatRule
import io.generalpawz.lafamilia.core.Status
import io.generalpawz.lafamilia.core.TaskDraft
import io.generalpawz.lafamilia.core.WorkoutDraft
import io.generalpawz.lafamilia.platform.SyncWorker
import java.io.ByteArrayOutputStream
import java.io.File
import java.time.Instant
import java.time.LocalDate
import java.time.LocalDateTime
import java.time.LocalTime
import java.time.ZoneId
import java.time.ZoneOffset
import java.time.format.DateTimeFormatter
import java.util.regex.Pattern
import kotlinx.coroutines.runBlocking
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertTrue
import org.junit.Assert.fail
import org.junit.Before
import org.junit.FixMethodOrder
import org.junit.Test
import org.junit.runner.RunWith
import org.junit.runners.MethodSorters

/** What the tests of the family hand on to one another: the family is made once. */
private object Family {
    lateinit var grace: SecondPhone
    lateinit var space: String
    lateinit var adaId: String
    lateinit var graceId: String
}

/**
 * Two phones of one family on a real server (`scripts/family-stack.sh`). The
 * first is the app, with its real core, network and Keystore, signed in
 * through its own screens and the browser; the second is another core in this
 * process, signed in by plain http requests ([SecondPhone]). The phones share
 * one network, which is why Grace's edits during the outage wait in her
 * database as Ada's do. Every step a person sees leaves a picture in [SHOTS].
 */
@RunWith(AndroidJUnit4::class)
@FixMethodOrder(MethodSorters.NAME_ASCENDING)
class FamilyTest {
    private val instrumentation = InstrumentationRegistry.getInstrumentation()
    private val device = UiDevice.getInstance(instrumentation)
    private val context get() = instrumentation.targetContext
    private val ada: Core get() = (context.applicationContext as LaFamiliaApp).core
    private val grace: Core get() = Family.grace.core
    private val server = checkNotNull(InstrumentationRegistry.getArguments().getString("server")) { "no -e server <address> given" }

    private fun shell(command: String): String = device.executeShellCommand(command)

    @Before
    fun setUp() {
        shell("mkdir -p $SHOTS")
        shell("pm grant ${context.packageName} android.permission.POST_NOTIFICATIONS")
        shell("cmd locale set-app-locales ${context.packageName} --locales de-DE")
        if (!device.isScreenOn) device.wakeUp()
        shell("wm dismiss-keyguard")
        device.setOrientationNatural()
    }

    @After
    fun leave() {
        // A test that failed offline must not leave the next one without a network.
        shell("svc wifi enable")
        shell("svc data enable")
        device.pressHome()
    }

    private fun shot(name: String) {
        shell("screencap -p $SHOTS/fam-$name.png")
    }

    /** The screen as the accessibility tree has it, into the log: pictures do not tell what a test could have found. */
    private fun dump(label: String) {
        val tree = ByteArrayOutputStream()
        device.dumpWindowHierarchy(tree)
        tree.toString().chunked(3_500).forEachIndexed { part, text -> Log.i("LaFamiliaDump", "$label[$part] $text") }
    }

    private fun see(what: BySelector, millis: Long = 15_000): UiObject2 {
        val found = device.wait(Until.findObject(what), millis)
        if (found == null) {
            shot("missing-${System.currentTimeMillis() % 100_000}")
            dump("missing $what")
        }
        assertNotNull("not on screen: $what", found)
        return found
    }

    private fun text(part: String) = By.textContains(part)

    private fun ofApp() = By.pkg(context.packageName)

    private fun open(route: String? = null) {
        context.startActivity(
            Intent(context, MainActivity::class.java).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK or Intent.FLAG_ACTIVITY_CLEAR_TASK)
                .apply { if (route != null) putExtra(MainActivity.ROUTE, route) },
        )
        assertTrue("the app did not come", device.wait(Until.hasObject(ofApp().depth(0)), 20_000))
    }

    private fun waitUntil(what: String, millis: Long, done: () -> Boolean) {
        val until = SystemClock.elapsedRealtime() + millis
        while (!done()) {
            if (SystemClock.elapsedRealtime() > until) fail("not within ${millis / 1000} s: $what")
            SystemClock.sleep(1_000)
        }
    }

    private fun note(line: String) = Log.i("LaFamiliaDevice", line)

    // --- the browser of the sign-in ------------------------------------------------

    /** Chrome's own questions, if its first-run pages were not kept away: answered the way that asks for least. */
    private fun browserQuestion() {
        val question = By.pkg(CHROME).clickable(true).text(Pattern.compile("(?i)accept & continue|use without an account|no thanks|no, thanks|not now|never|skip|got it|don.t allow|ok"))
        device.findObject(question)?.let {
            note("the browser asks, and the test answers: ${it.text}")
            shot("browser-question-${System.currentTimeMillis() % 100_000}")
            it.click()
        }
    }

    /** Something on a page of the browser, with the browser's questions answered while it is awaited. */
    private fun inBrowser(label: String, what: BySelector, millis: Long = 60_000): List<UiObject2> {
        val until = SystemClock.elapsedRealtime() + millis
        while (SystemClock.elapsedRealtime() < until) {
            val found = device.findObjects(what)
            if (found.isNotEmpty()) return found
            browserQuestion()
            SystemClock.sleep(600)
        }
        shot("missing-$label")
        dump("missing in the browser: $label")
        fail("the browser shows no $label")
        throw AssertionError()
    }

    /** Dex's page, then the server's question "Sign in on this phone?": what a person does in the browser. */
    private fun signInAtTheBrowser(login: String) {
        val fields = inBrowser("the sign-in fields", By.pkg(CHROME).clazz("android.widget.EditText"))
        dump("Dex's sign-in page")
        SystemClock.sleep(1_500)
        assertTrue("Dex shows ${fields.size} fields", fields.size >= 2)
        shot("a4-dex")
        fields[0].text = login
        fields[1].text = "password"
        SystemClock.sleep(700)
        shot("a5-dex-filled")
        inBrowser("Dex's button", By.pkg(CHROME).clazz("android.widget.Button").text(Pattern.compile("(?i)log ?in|sign in|anmelden"))).first().click()
        inBrowser("the server's question", By.pkg(CHROME).clazz("android.widget.Button").text(Pattern.compile("Anmelden")))
        dump("the server's consent page")
        // Chrome's own question about the password lies over the page, and the words are there before the picture is.
        SystemClock.sleep(1_500)
        browserQuestion()
        SystemClock.sleep(1_500)
        shot("a6-consent")
        inBrowser("the server's question", By.pkg(CHROME).clazz("android.widget.Button").text(Pattern.compile("Anmelden"))).first().click()
    }

    // --- the first phone: a family begins ------------------------------------------

    @Test
    fun a_aFamilyBeginsOnItsFirstPhone() {
        assertEquals("this is not the app as it is", LaFamiliaApp::class.java, context.applicationContext.javaClass)
        context.startActivity(Intent(context, MainActivity::class.java).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK))
        see(text("Mit dem Server der Familie verbinden"), 30_000)
        shot("a1-welcome")
        see(By.clazz("android.widget.EditText")).text = server
        SystemClock.sleep(700)
        shot("a2-address")
        see(By.text("Verbinden")).click()
        see(text("Mit Dex (test) anmelden"), 30_000)
        shot("a3-sign-in")
        see(text("Mit Dex (test) anmelden")).click()
        SystemClock.sleep(1_500)

        signInAtTheBrowser("ada@example.org")

        // The browser hands the sign-in back to the app, which asks for a household: Ada administers this server.
        val until = SystemClock.elapsedRealtime() + 60_000
        while (!device.hasObject(ofApp().textContains("Haushalt gründen")) && SystemClock.elapsedRealtime() < until) {
            device.findObject(By.pkg(CHROME).clickable(true).text(Pattern.compile("(?i)open|öffnen")))?.click()
            browserQuestion()
            SystemClock.sleep(500)
        }
        see(ofApp().textContains("Haushalt gründen"))
        device.wait(Until.gone(By.pkg(CHROME)), 10_000)
        SystemClock.sleep(1_500)
        shot("a7-found")
        see(By.clazz("android.widget.EditText")).text = "Familie Lovelace"
        SystemClock.sleep(700)
        shot("a8-named")
        device.findObjects(text("Haushalt gründen")).last().click()
        see(By.desc("Menü"), 30_000)
        SystemClock.sleep(1_500)
        shot("a9-today")

        val status = ada.status() as Status.SignedIn
        assertEquals("Ada Lovelace", status.account.name)
        assertTrue("Ada administers the server", status.account.instanceAdmin)
        val household = ada.households().single()
        assertEquals("Familie Lovelace", household.name)
        Family.adaId = status.account.personId
        Family.space = household.sharedSpace

        // Grace's phone joins with an invitation of Ada's.
        val code = runBlocking { ada.invite(household.id, MemberRole.ADULT) }.code
        Family.grace = SecondPhone(server, "${context.packageName}:/oauth", File(context.cacheDir, "second").apply { deleteRecursively(); mkdirs() })
        Family.grace.signIn("grace@example.org")
        runBlocking { grace.acceptInvitation(code) }
        Family.graceId = (grace.status() as Status.SignedIn).account.personId
        runBlocking {
            grace.sync()
            ada.refreshHouseholds()
        }
        assertEquals(setOf(Family.adaId, Family.graceId), ada.households().single().members.map { it.personId }.toSet())
    }

    // --- a chore given on one phone, on the other -----------------------------------

    /**
     * The app tells nothing between 21 and 7 o'clock, by design; the emulator
     * has the runner's time. A test that runs at night moves the phone to a
     * time zone where it is noon, so that it can see what it is about.
     */
    private fun night() {
        if (LocalTime.now().hour in 7..19) return
        val offset = Math.floorMod(12 - Instant.now().atZone(ZoneOffset.UTC).hour + 12, 24) - 12
        val zone = "Etc/GMT" + (if (offset > 0) "-" else "+") + Math.abs(offset)
        note("it is night here, so the phone goes to $zone: " + shell("cmd alarm set-timezone $zone"))
        SystemClock.sleep(2_000)
        assertTrue("it is still night", LocalTime.now().hour in 7..19)
    }

    /**
     * Grace gives Ada a chore that is due in a minute or two; Ada's app is on
     * the home screen of the phone. What wakes an app that is closed is the
     * app's periodic sync (every thirty minutes: WorkManager does not run it
     * early, not even when the job scheduler is told to, which the log of an
     * earlier run shows), a push (none is installed here) or the app's own
     * request after edits of its own. The test uses the last, [SyncWorker.soon]:
     * the same work, asked for the way the app asks for it. The process of
     * the app is alive, since the test lives in it, so what it proves is the
     * work, the alarm and the notification, not that Android starts a dead
     * process.
     */
    @Test
    fun b_aChoreGivenByGraceRingsOnAdasPhone() {
        night()
        open()
        see(By.desc("Menü"))
        device.pressHome()
        // The app notes what it has shown when it leaves the screen; without that a phone tells nothing the first time it looks.
        SystemClock.sleep(3_000)
        val at = LocalDateTime.now().plusMinutes(2).withSecond(0).withNano(0)
        val name = "Blumen giessen"
        grace.saveTask(
            Family.space,
            TaskDraft("", name, "", null, at.toLocalDate().toString(), at.format(DateTimeFormatter.ofPattern("HH:mm")), RepeatRule.Never, listOf(Family.adaId), false, 0u, false, emptyList()),
            LocalDate.now().toString(),
        )
        runBlocking { grace.sync() }
        assertTrue("Ada's database knows nothing of it yet", ada.tasks(Family.space, LocalDate.now().toString()).none { it.name == name })

        SyncWorker.soon(context)
        waitUntil("the chore is in Ada's database while her app is closed", 60_000) { ada.tasks(Family.space, LocalDate.now().toString()).any { it.name == name } }

        // Told at once, as news from the family ...
        device.openNotification()
        val told = device.wait(Until.findObject(text("Neue Aufgabe für dich")), 20_000)
        SystemClock.sleep(600)
        shot("b1-news")
        if (told == null) note("NO NEWS: the shade shows no 'new chore' notification; the core's news now: " + ada.news(Family.space, LocalDate.now().toString(), LocalTime.now().hour.toUByte()).map { it.title })

        // ... and at its time it rings.
        val wait = at.atZone(ZoneId.systemDefault()).toInstant().toEpochMilli() - System.currentTimeMillis() + 60_000
        val rings = see(By.text(Pattern.compile("Aufgabe · .*")), wait)
        SystemClock.sleep(600)
        shot("b2-rings")
        assertTrue("it is still told as new beside its ringing", !device.hasObject(text("Neue Aufgabe für dich")))
        rings.click()
        see(ofApp().textContains(name), 20_000)
        SystemClock.sleep(800)
        shot("b3-my-day")
        assertNotNull("the chore was not told of as news when it came", told)
    }

    // --- a list edited in the shop, without a network ---------------------------------

    private fun network(on: Boolean) {
        val word = if (on) "enable" else "disable"
        shell("svc wifi $word")
        shell("svc data $word")
        val connectivity = context.getSystemService(ConnectivityManager::class.java)
        waitUntil("the phone is ${if (on) "online" else "offline"}", 60_000) { (connectivity.activeNetwork != null) == on }
    }

    /** What the list holds, as each phone has it: what is still to buy and what is in the cart. */
    private fun shopping(core: Core, list: String): Set<Pair<String, Boolean>> {
        val view = core.list(Family.space, list)
        return view.open.flatMap { part -> part.entries.map { it.name to false } }.toSet() + view.done.map { it.name to true }
    }

    @Test
    fun c_aListIsEditedInTheShopWithoutNetworkAndSyncsAtHome() {
        val list = grace.shoppingList(Family.space, "Einkaufsliste")
        for (thing in listOf("Milch", "Brot", "Eier")) grace.addQuick(Family.space, list, thing, Family.graceId)
        runBlocking { grace.sync() }
        open("lists_shopping")
        see(text("Milch"), 40_000)
        see(text("Brot"))
        see(text("Eier"))
        SystemClock.sleep(800)
        shot("c1-list")

        // In the shop: no network.
        network(false)
        see(By.text("Brot")).click()
        waitUntil("Brot is in the cart on Ada's phone", 10_000) { ada.list(Family.space, list).done.any { it.name == "Brot" } }
        see(By.clazz("android.widget.EditText")).text = "Käse"
        SystemClock.sleep(700)
        shot("c2-typed")
        see(By.desc("Hinzufügen")).click()
        see(text("Käse"))
        // The list itself says that it is not at the server.
        see(By.text("Offline"), 20_000)
        SystemClock.sleep(800)
        shot("c3-edited-offline")
        assertTrue("Ada's edits wait for the server", ada.waitingEdits() > 0u)

        // Grace edits meanwhile: her phone is out of reach of the server as well.
        val things = grace.list(Family.space, list).open.flatMap { it.entries }
        val eggs = things.first { it.name == "Eier" }.id
        val bread = things.first { it.name == "Brot" }.id
        grace.addQuick(Family.space, list, "Äpfel", Family.graceId)
        grace.tickEntry(Family.space, eggs, Family.graceId, true)
        grace.tickEntry(Family.space, bread, Family.graceId, true)
        try {
            runBlocking { grace.sync() }
            fail("Grace reached the server without a network")
        } catch (_: CoreException.Offline) {
        }

        // The app says so, and keeps out of the way: it is a pill on today, a dot on the inbox.
        device.pressBack()
        see(text("Offline"), 30_000)
        shot("c4-today-offline")
        open("lists_shopping")
        see(text("Käse"))
        shot("c5-list-offline")

        // The phone goes into the pocket: what waits is sent as soon as there is a network, without the app being opened.
        device.pressHome()
        waitUntil("a sync waits for the network after the app was left", 15_000) {
            WorkManager.getInstance(context).getWorkInfosForUniqueWork(SyncWorker.SOON).get().any { it.state == WorkInfo.State.ENQUEUED }
        }

        // At home: what Ada did goes out by itself, the app still closed.
        network(true)
        val expected = setOf("Milch" to false, "Käse" to false, "Äpfel" to false, "Brot" to true, "Eier" to true)
        waitUntil("Ada's edits are sent without the app being opened", 90_000) { ada.waitingEdits() == 0u }
        assertTrue("the app was open", !device.hasObject(ofApp()))
        waitUntil("Grace's phone has the list that was agreed", 60_000) {
            try {
                runBlocking { grace.sync() }
            } catch (_: CoreException) {
            }
            shopping(grace, list) == expected
        }
        // And what Grace did is there when Ada looks.
        open("lists_shopping")
        see(text("Äpfel"), 60_000)
        waitUntil("Ada's phone has it too", 60_000) { shopping(ada, list) == expected }
        SystemClock.sleep(800)
        shot("c6-merged")
        assertEquals(expected, shopping(ada, list))
        assertEquals(expected, shopping(grace, list))
        Log.i("LaFamiliaWords", "clear Milch")
    }

    // --- health: shared with one person, sealed from the server -----------------------

    @Test
    fun d_aSharedVaultOpensOnThePartnersPhoneAndTheServerHoldsCiphertext() {
        runBlocking {
            grace.healthSetUp()
            grace.healthRecoveryConfirmed()
        }
        open("health_overview")
        see(By.text("Einrichten"), 30_000)
        SystemClock.sleep(500)
        shot("d1-welcome")
        see(By.text("Einrichten")).click()
        see(By.text("Ich habe ihn aufgeschrieben"), 60_000)
        // The page of the key hides itself from pictures, as it should.
        shot("d2-recovery-key")
        see(By.text("Ich habe ihn aufgeschrieben")).click()
        see(By.desc("Wer sieht was"), 30_000)
        SystemClock.sleep(800)
        shot("d3-overview")
        assertTrue("Ada's health is open", ada.healthState() is HealthState.Unlocked)

        // Two entries of Ada's, one in a part that she will share and one in a part she keeps to herself.
        val me = Family.adaId
        val today = LocalDate.now()
        ada.saveWorkout(me, WorkoutDraft("", "run", System.currentTimeMillis(), 30u, 5000u, 0u, 3u, "Quarkstollenlauf", ""))
        ada.saveCycleSettings(me, CycleSettings(true))
        ada.saveCycleDay(me, CycleDayDraft(today.toString(), null, null, null, null, null, null, "Himbeerlimonade"))
        runBlocking { ada.sync() }
        assertEquals(0u, ada.waitingEdits())

        // Sharing is a page of the app.
        see(By.desc("Wer sieht was")).click()
        see(By.text("Wer sieht was"), 20_000)
        device.findObject(By.text("Stimmt alles"))?.click()
        SystemClock.sleep(800)
        shot("d4-privacy")
        see(By.text("Fitness")).click()
        see(text("Wer sieht: Fitness"))
        SystemClock.sleep(800)
        shot("d5-who-sees")
        see(By.text("Alles")).click()
        see(By.text("Fertig"), 30_000)
        SystemClock.sleep(1_500)
        shot("d6-shared")
        see(By.text("Fertig")).click()
        see(text("Auch Grace"), 30_000)
        shot("d7-privacy-after")

        // Grace reads what was shared; what was not, she cannot open.
        val from = today.minusDays(1).toString()
        val to = today.plusDays(1).toString()
        val zone = ZoneId.systemDefault().id
        waitUntil("Grace opens Ada's fitness vault", 90_000) {
            try {
                runBlocking {
                    grace.healthRefresh()
                    grace.sync()
                }
                grace.workouts(me, from, to, zone).any { it.note == "Quarkstollenlauf" }
            } catch (_: CoreException) {
                false
            }
        }
        try {
            grace.cycleDays(me, from, to)
            fail("Grace read what Ada did not share")
        } catch (e: CoreException.Health) {
            note("Grace is refused Ada's cycle: ${e.problem}")
        }

        Log.i("LaFamiliaWords", "hidden Quarkstollenlauf")
        Log.i("LaFamiliaWords", "hidden Himbeerlimonade")
    }

    private companion object {
        const val SHOTS = "/data/local/tmp/lafamilia-shots"
        const val CHROME = "com.android.chrome"
    }
}
