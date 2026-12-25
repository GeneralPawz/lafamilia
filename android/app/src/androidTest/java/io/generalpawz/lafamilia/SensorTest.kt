package io.generalpawz.lafamilia

import android.content.Intent
import android.os.SystemClock
import androidx.health.connect.client.HealthConnectClient
import androidx.health.connect.client.permission.HealthPermission
import androidx.health.connect.client.records.ExerciseSessionRecord
import androidx.health.connect.client.records.metadata.DataOrigin
import androidx.health.connect.client.records.Record
import androidx.health.connect.client.records.SleepSessionRecord
import androidx.health.connect.client.records.StepsRecord
import androidx.health.connect.client.records.WeightRecord
import androidx.health.connect.client.records.metadata.Metadata
import androidx.health.connect.client.request.AggregateGroupByPeriodRequest
import androidx.health.connect.client.request.ReadRecordsRequest
import androidx.health.connect.client.time.TimeRangeFilter
import androidx.health.connect.client.units.Mass
import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.runner.lifecycle.ActivityLifecycleMonitorRegistry
import androidx.test.runner.lifecycle.Stage
import androidx.test.uiautomator.By
import androidx.test.uiautomator.UiObject2
import androidx.test.uiautomator.Until
import io.generalpawz.lafamilia.core.HealthPrefs
import io.generalpawz.lafamilia.platform.HealthConnect
import java.time.Instant
import java.time.LocalDate
import java.time.LocalDateTime
import java.time.Period
import java.time.ZoneId
import java.time.ZoneOffset
import java.util.regex.Pattern
import kotlinx.coroutines.runBlocking
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertTrue
import org.junit.FixMethodOrder
import org.junit.Test
import org.junit.runner.RunWith
import org.junit.runners.MethodSorters

/**
 * What other apps note on the phone and what it is sent: Health Connect and
 * Android's share menu, all through the real screens.
 */
@RunWith(AndroidJUnit4::class)
@FixMethodOrder(MethodSorters.NAME_ASCENDING)
class SensorTest : Phone() {
    private val zone = ZoneId.systemDefault()
    private val today: LocalDate = LocalDate.now()
    private val client get() = HealthConnectClient.getOrCreate(context)

    @After
    fun leave() {
        device.pressHome()
    }

    // --- Health Connect ---------------------------------------------------------

    /** What the app imported from elsewhere: the entries that name a source. */
    private fun imported() = Imported(
        core.workouts(ME, today.minusDays(40).toString(), today.toString(), zone.id).filter { it.source.isNotEmpty() },
        core.weights(ME, today.minusDays(40).toString(), today.toString(), zone.id).filter { it.source.isNotEmpty() },
        core.sleeps(ME, today.minusDays(40).toString(), today.toString(), zone.id).filter { it.source.isNotEmpty() },
        core.steps(ME, today.minusDays(40).toString(), today.toString()).filter { it.source.isNotEmpty() },
    )

    private class Imported(
        val workouts: List<io.generalpawz.lafamilia.core.WorkoutInfo>,
        val weights: List<io.generalpawz.lafamilia.core.WeightInfo>,
        val sleeps: List<io.generalpawz.lafamilia.core.SleepInfo>,
        val steps: List<io.generalpawz.lafamilia.core.StepsInfo>,
    ) {
        override fun toString() = "${workouts.size} workouts, ${weights.size} weights, ${sleeps.size} sleeps, ${steps.size} steps"
    }

    private fun instant(daysAgo: Long, hour: Int, minute: Int = 0): Instant = today.minusDays(daysAgo).atTime(hour, minute).atZone(zone).toInstant()

    private fun offset(at: Instant): ZoneOffset = zone.rules.getOffset(at)

    /** What a watch and a scale would have noted, written into Health Connect as another app. */
    private fun noteHealth(weights: List<Pair<Long, Int>>, everythingElse: Boolean) {
        val records = mutableListOf<Record>()
        for ((daysAgo, grams) in weights) {
            val at = instant(daysAgo, 7, 15)
            records += WeightRecord(at, offset(at), Mass.grams(grams.toDouble()), Metadata.manualEntry())
        }
        if (everythingElse) {
            val walkFrom = instant(12, 17)
            val walkTo = instant(12, 17, 47)
            records += ExerciseSessionRecord(walkFrom, offset(walkFrom), walkTo, offset(walkTo), Metadata.manualEntry(), ExerciseSessionRecord.EXERCISE_TYPE_WALKING)
            val stepsFrom = instant(10, 10)
            val stepsTo = instant(10, 11)
            records += StepsRecord(stepsFrom, offset(stepsFrom), stepsTo, offset(stepsTo), STEPS, Metadata.manualEntry())
            val asleep = instant(20, 22, 30)
            val awake = instant(19, 6, 10)
            records += SleepSessionRecord(asleep, offset(asleep), awake, offset(awake), Metadata.manualEntry())
        }
        runBlocking { client.insertRecords(records) }
    }

    /**
     * The system's own question, answered by a touch on [button] (a pattern,
     * in the phone's own language). Health Connect welcomes first, the first
     * time; [first] is a switch to touch once before the answer.
     */
    private fun answer(button: String, first: String? = null, millis: Long = 45_000): Boolean {
        val end = SystemClock.elapsedRealtime() + millis
        var switched = first == null
        while (SystemClock.elapsedRealtime() < end) {
            val welcome = device.findObject(By.text(Pattern.compile("Get started|Los geht.s")))
            if (welcome != null) {
                welcome.click()
                SystemClock.sleep(1_500)
                continue
            }
            if (device.findObject(By.text(Pattern.compile("(?i)$button"))) != null) {
                if (!switched) {
                    device.findObject(By.text(Pattern.compile("(?i)$first")))?.click()
                    switched = true
                    SystemClock.sleep(700)
                }
                device.findObject(By.text(Pattern.compile("(?i)$button")))?.click()
                return true
            }
            SystemClock.sleep(500)
        }
        return false
    }

    /** A picture and the words on the screen, in the log: what was there when something should have been. */
    private fun dumpScreen(name: String) {
        shot(name)
        val tree = java.io.ByteArrayOutputStream().also { device.dumpWindowHierarchy(it) }.toString()
        for (part in tree.chunked(3_000)) android.util.Log.i("LaFamiliaDevice", "$name: $part")
    }

    /**
     * Lets this app write what a watch would, the way a person lets any app:
     * through Health Connect's own question. A yes by other means leaves the
     * app out of Health Connect's list of who may be added up.
     */
    private fun allowWriting() {
        val writing = setOf(ExerciseSessionRecord::class, StepsRecord::class, WeightRecord::class, SleepSessionRecord::class).map { HealthPermission.getWritePermission(it) }.toSet()
        // The way an app asks on Android 14 and later: health permissions are runtime permissions.
        openHealth("health_fitness")
        see(By.desc("Menü"))
        val activity = ActivityLifecycleMonitorRegistry.getInstance().getActivitiesInStage(Stage.RESUMED).first()
        instrumentation.runOnMainSync { activity.requestPermissions(writing.toTypedArray(), 77) }
        if (!answer("Allow|Zulassen", first = "Allow all|Alle zulassen")) {
            dumpScreen("k-no-writing-dialog")
            throw AssertionError("Android's question about writing into Health Connect did not come")
        }
        SystemClock.sleep(2_000)
    }

    /** The health pages, without the question that asks for a finger first. */
    private fun openHealth(route: String) {
        core.setHealthPrefs(HealthPrefs(false, false))
        open(route)
    }

    @Test
    fun j_refusingHealthConnectLeavesAPageThatExplainsItself() {
        assertEquals("Health Connect is not on this phone", HealthConnectClient.SDK_AVAILABLE, HealthConnectClient.getSdkStatus(context))
        // Taking a permission away would kill this very process: the script has done it before the tests.
        assertTrue("Health Connect was told yes before", runBlocking { HealthConnect(context).allowed() }.isEmpty())
        openHealth("health_fitness")
        scrollTo(text("Uhr, Waage"))
        shot("j1-offer")
        see(text("Health Connect")).click()
        if (!answer("Don.?t allow|Nicht zulassen")) {
            dumpScreen("j-no-dialog")
            throw AssertionError("Android's question about Health Connect did not come")
        }
        // The app comes back, offers the same again and has taken nothing.
        scrollTo(text("Uhr, Waage"))
        // It says what happened, and the row leads to where it can be changed.
        see(text("Du hast nichts freigegeben"))
        SystemClock.sleep(1_000)
        shot("j2-refused")
        assertTrue("something was imported without a yes: ${imported()}", imported().let { it.workouts.isEmpty() && it.weights.isEmpty() && it.sleeps.isEmpty() && it.steps.isEmpty() })
        // And the page that Android links to from its question says what happens to the data.
        // Found the way Health Connect finds it: by the action alone, which asks no category.
        val ask = Intent("androidx.health.ACTION_SHOW_PERMISSIONS_RATIONALE").setPackage(context.packageName)
        val reason = context.packageManager.queryIntentActivities(ask, 0).singleOrNull()
        assertNotNull("Health Connect would find no page of the app that says why", reason)
        context.startActivity(Intent(ask).setClassName(reason!!.activityInfo.packageName, reason.activityInfo.name).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK))
        see(text("schreibt nichts in Health Connect"))
        SystemClock.sleep(1_500)
        shot("j3-reason")
    }

    @Test
    fun k_whatOtherAppsNotedComesInThroughTheRealScreens() {
        allowWriting()
        assertTrue("it is imported already: ${imported()}", imported().let { it.workouts.isEmpty() && it.weights.isEmpty() })
        noteHealth(listOf(9L to WEIGHT_FIRST), everythingElse = true)
        openHealth("health_fitness")
        scrollTo(text("Uhr, Waage"))
        see(text("Health Connect")).click()
        // One switch for all four kinds, then the yes.
        if (!answer("Allow|Zulassen", first = "Allow all|Alle zulassen")) {
            dumpScreen("k-no-dialog")
            throw AssertionError("Android's question about Health Connect did not come")
        }
        // The row goes when the person has said yes, and the entries come.
        waitUntil({ "the entries did not come: ${imported()}; Health Connect holds ${healthConnectHolds()}" }) { imported().let { it.workouts.size == 1 && it.weights.size == 1 && it.sleeps.size == 1 && it.steps.size == 1 } }
        SystemClock.sleep(1_500)
        shot("k1-imported")
        val got = imported()
        val walk = got.workouts.single()
        assertEquals("walk", walk.sport)
        assertEquals(47u, walk.minutes)
        assertEquals(instant(12, 17).toEpochMilli(), walk.at)
        assertEquals(WEIGHT_FIRST.toUInt(), got.weights.single().grams)
        assertEquals(instant(9, 7, 15).toEpochMilli(), got.weights.single().at)
        got.sleeps.single().let {
            assertEquals(instant(20, 22, 30).toEpochMilli(), it.from)
            assertEquals(instant(19, 6, 10).toEpochMilli(), it.to)
        }
        got.steps.single().let {
            assertEquals(today.minusDays(10).toString(), it.day)
            assertEquals(STEPS.toUInt(), it.count)
        }
        assertTrue("the offer is still there after the yes", !device.hasObject(text("Übernimm Bewegung")))
    }

    @Test
    fun l_aSecondImportDoublesNothing() {
        val before = imported()
        assertEquals("the import before did not run: $before", 1, before.workouts.size)
        // Something new has been noted, so that the second import is seen to have run.
        noteHealth(listOf(8L to WEIGHT_SECOND), everythingElse = false)
        openHealth("health_fitness")
        waitUntil({ "the second import did not come: ${imported()}" }) { imported().weights.size == 2 }
        SystemClock.sleep(4_000)
        val after = imported()
        shot("l1-twice")
        assertEquals("a workout was doubled", 1, after.workouts.size)
        assertEquals("a sleep was doubled", 1, after.sleeps.size)
        assertEquals("a day of steps was doubled", 1, after.steps.size)
        assertEquals(listOf(WEIGHT_FIRST.toUInt(), WEIGHT_SECOND.toUInt()), after.weights.map { it.grams }.sorted())
        // A third time, with nothing new at all.
        openHealth("health_fitness")
        SystemClock.sleep(8_000)
        assertEquals(after.toString(), imported().toString())
    }

    /** What Health Connect says it holds for this app, to tell the app's fault from Health Connect's. */
    private fun healthConnectHolds(): String = runBlocking {
        val granted = client.permissionController.getGrantedPermissions().map { it.substringAfterLast('.') }
        val since = today.minusDays(30).atStartOfDay()
        val steps = client.readRecords(ReadRecordsRequest(StepsRecord::class, TimeRangeFilter.after(since))).records.map { "${it.startTime} ${it.count}" }
        val perDay = client.aggregateGroupByPeriod(AggregateGroupByPeriodRequest(setOf(StepsRecord.COUNT_TOTAL), TimeRangeFilter.between(since, LocalDateTime.now()), Period.ofDays(1)))
            .mapNotNull { day -> day.result[StepsRecord.COUNT_TOTAL]?.let { "${day.startTime.toLocalDate()}=$it" } }
        val mine = client.aggregateGroupByPeriod(
            AggregateGroupByPeriodRequest(setOf(StepsRecord.COUNT_TOTAL), TimeRangeFilter.between(since, LocalDateTime.now()), Period.ofDays(1), setOf(DataOrigin(context.packageName))),
        ).mapNotNull { day -> day.result[StepsRecord.COUNT_TOTAL]?.let { "${day.startTime.toLocalDate()}=$it" } }
        "granted=$granted steps=$steps aggregated=$perDay aggregatedFromThisAppOnly=$mine"
    }

    private fun waitUntil(message: () -> String, millis: Long = 60_000, until: () -> Boolean) {
        val end = SystemClock.elapsedRealtime() + millis
        while (!until()) {
            if (SystemClock.elapsedRealtime() > end) {
                shot("waited-${System.currentTimeMillis() % 100_000}")
                throw AssertionError(message())
            }
            SystemClock.sleep(500)
        }
    }

    // --- Android's share menu -----------------------------------------------------

    /** Another app shares: the system's own sheet lists the app, and a touch hands the text over. */
    private fun share(text: String) {
        device.pressHome()
        context.startActivity(
            Intent.createChooser(Intent(Intent.ACTION_SEND).setType("text/plain").putExtra(Intent.EXTRA_TEXT, text), null).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK),
        )
        val target = device.wait(Until.findObject(By.text(Pattern.compile("Recipe to La Familia|Rezept nach La Familia"))), 20_000)
        if (target == null) {
            dumpScreen("share-no-target")
            throw AssertionError("the share menu does not list the app")
        }
        SystemClock.sleep(1_000)
        shot("share-menu-${System.currentTimeMillis() % 100_000}")
        target.click()
    }

    @Test
    fun o_anAddressFromTheShareMenuFillsTheRecipePageAndOpensTheRecipe() {
        core.setHealthPrefs(HealthPrefs(false, false))
        share("Schau mal, so gut: https://rezepte.example.org/linsensuppe (und viel Spaß)")
        see(text("Rezept holen"))
        // The address, and only the address, in the field.
        see(By.text("https://rezepte.example.org/linsensuppe"))
        shot("o1-import-filled")
        button("Rezept holen").click()
        see(text("Rote Linsensuppe"))
        see(text("Linsen"))
        shot("o2-recipe")
    }

    @Test
    fun p_aTextWithoutAnAddressIsNotTakenForARecipe() {
        core.setHealthPrefs(HealthPrefs(false, false))
        share("Milch, Eier und Butter besorgen")
        see(By.desc("Menü"))
        SystemClock.sleep(1_000)
        shot("p1-plain-text")
        assertTrue("a plain text opened the recipe page", !device.hasObject(text("Rezept holen")))
    }

    private companion object {
        const val ME = "ada"
        const val STEPS = 12_345L
        const val WEIGHT_FIRST = 71_200
        const val WEIGHT_SECOND = 70_800
    }
}
