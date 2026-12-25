package io.generalpawz.lafamilia

import android.content.Intent
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performScrollTo
import androidx.compose.ui.test.ExperimentalTestApi
import androidx.compose.ui.test.click
import androidx.compose.ui.test.hasContentDescription
import androidx.compose.ui.test.hasScrollToNodeAction
import androidx.compose.ui.test.hasSetTextAction
import androidx.compose.ui.test.performScrollToNode
import androidx.compose.ui.test.onAllNodesWithContentDescription
import androidx.compose.ui.test.onRoot
import androidx.compose.ui.unit.dp
import androidx.test.core.app.ApplicationProvider
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.isEnabled
import androidx.compose.ui.test.junit4.createEmptyComposeRule
import androidx.compose.ui.test.onAllNodesWithTag
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performTextInput
import androidx.compose.ui.test.performTouchInput
import androidx.compose.ui.test.longClick
import androidx.test.core.app.ActivityScenario
import com.github.takahirom.roborazzi.ExperimentalRoborazziApi
import com.github.takahirom.roborazzi.captureScreenRoboImage
import io.generalpawz.lafamilia.ui.health.diaryOf
import io.generalpawz.lafamilia.ui.kit.PHOTO_WAITS
import java.io.File
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assume.assumeTrue
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment
import org.robolectric.annotation.Config
import org.robolectric.annotation.GraphicsMode

private const val PHONE = "de-w412dp-h915dp-notnight-420dpi"

/**
 * Every screen with the demo family in it, drawn on this machine's JVM into
 * `android/app/build/shots`: `make shots`, or `make shots ONLY=radial`.
 */
@OptIn(ExperimentalRoborazziApi::class, ExperimentalTestApi::class)
@RunWith(RobolectricTestRunner::class)
@GraphicsMode(GraphicsMode.Mode.NATIVE)
@Config(sdk = [36], qualifiers = PHONE, application = DemoApp::class)
class ScreensTest {
    @get:Rule
    val compose = createEmptyComposeRule()

    /** Has the app look at its records again, as after a sync. */
    private var refresh: () -> Unit = {}

    private fun shot(name: String, stage: Stage = Stage.Full, route: String? = null, night: Boolean = false, large: Boolean = false, act: () -> Unit = {}) {
        assumeTrue(name.contains(System.getProperty("lafamilia.only").orEmpty()))
        if (night) RuntimeEnvironment.setQualifiers("+night")
        if (large) {
            RuntimeEnvironment.setQualifiers("en-w360dp-h800dp-notnight-420dpi")
            RuntimeEnvironment.setFontScale(1.5f)
        }
        vaultLost = false
        DemoApp.demo = demoCore(stage)
        val start = Intent(ApplicationProvider.getApplicationContext(), MainActivity::class.java)
        if (route != null) start.putExtra(MainActivity.ROUTE, route)
        ActivityScenario.launch<MainActivity>(start).use { scenario ->
            refresh = { scenario.onActivity { it.model.sync() } }
            compose.waitForIdle()
            act()
            compose.waitUntil(10_000) { compose.onAllNodesWithTag(PHOTO_WAITS, useUnmergedTree = true).fetchSemanticsNodes().isEmpty() }
            settle()
            captureScreenRoboImage(File(System.getProperty("lafamilia.shots")!!, "$name.png").path)
        }
    }

    /**
     * Lets what is read in the background arrive. Compose counts as idle while
     * a part of the screen still waits for the core, and this thread is the
     * one that shows the answer: so it looks away and back a few times.
     */
    private fun settle() = repeat(4) {
        compose.waitForIdle()
        Thread.sleep(60)
        compose.waitForIdle()
    }

    /** Waits until a text is on screen: what the core answers comes from another thread. */
    private fun see(text: String) = try {
        compose.waitUntilAtLeastOneExists(hasText(text, substring = true), timeoutMillis = 10_000)
    } catch (e: androidx.compose.ui.test.ComposeTimeoutException) {
        // What was there instead says more than the text that was not.
        captureScreenRoboImage(File(System.getProperty("lafamilia.shots")!!, "failed.png").path)
        throw e
    }

    private fun setUpHealth() {
        compose.waitUntilAtLeastOneExists(hasText("Einrichten") and isEnabled(), timeoutMillis = 10_000)
        tap("Einrichten")
    }

    private fun openHealth() {
        setUpHealth()
        tap("Ich habe ihn")
    }

    /** Health set up and filled; what is on screen is asked for again when something changes. */
    private fun livedIn(until: String) {
        openHealth()
        compose.waitForIdle()
        fillHealth(DemoApp.demo)
        refresh()
        see(until)
    }

    private fun described(text: String) = compose.onNodeWithContentDescription(text)

    private fun tap(text: String) {
        see(text)
        compose.onAllNodesWithText(text, substring = true)[0].performClick()
    }

    // The densest screens on a narrow phone, in English, with type at 150 %.
    @Test fun largeToday() = shot("large-today", large = true) { see("Bad putzen") }
    @Test fun largeWeek() = shot("large-week", route = "calendar_week", large = true) { see("Zahnarzt") }
    @Test fun largeShopping() = shot("large-shopping", route = "lists_shopping", large = true) { see("Bananen") }
    @Test fun largeRecipe() = shot("large-recipe", route = "kitchen_recipes/seed-recipe-pasta", large = true) { see("Tomaten") }
    @Test fun largeMeals() = shot("large-meals", route = "kitchen_meal_plan", large = true) { see("Nudeln") }
    @Test fun largeRewards() = shot("large-rewards", route = "tasks_rewards", large = true) { see("Katherine") }
    @Test fun largeStock() = shot("large-stock", route = "inventory_places/seed-thing-fridge", large = true) { see("Milch") }
    @Test fun largeMembers() = shot("large-members", route = "family_members", large = true) { see("Grace") }

    @Test fun connect() = shot("connect", Stage.Fresh) { see("Server") }
    @Test fun signIn() = shot("sign-in", Stage.SignedOut) { see("Familien-Login") }
    @Test fun noHousehold() = shot("no-household", Stage.NoHousehold) { see("Haushalt") }

    @Test fun today() = shot("today") { see("Bad putzen") }
    @Test fun todayNight() = shot("today-night", night = true) { see("Bad putzen") }
    /** What a new family sees first: every section with nothing in it. */
    @Test fun emptySections() {
        for (section in listOf(
            "tasks_my_day", "tasks_all", "tasks_rotation", "tasks_routines", "tasks_rewards",
            "calendar_agenda", "calendar_week", "calendar_month", "calendar_birthdays", "calendar_feeds",
            "lists_wishlists", "lists_custom", "lists_gifts",
            "kitchen_recipes", "kitchen_meal_plan", "kitchen_cook", "kitchen_import",
            "home_view_3d", "home_plan", "home_rooms", "home_maintenance", "home_meters", "home_manual",
            "inventory_places", "inventory_search", "inventory_scan", "inventory_expiring", "inventory_low_stock",
            "family_members", "family_board", "family_documents", "family_contacts", "family_activity", "health_emergency",
        )) shot("empty-${section.replace('_', '-')}", Stage.EmptyHome, route = section)
    }
    /** The list everybody has makes itself. */
    @Test fun emptyShopping() = shot("empty-lists-shopping", Stage.EmptyHome, route = "lists_shopping") { see("Nichts fehlt") }
    /** The phone's graphics ended the app the last time: it says so, and does not try again unasked. */
    @Test fun home3dTrouble() {
        ApplicationProvider.getApplicationContext<android.app.Application>().getSharedPreferences("home3d", 0).edit().putBoolean("begun", true).commit()
        shot("home-no-3d", route = "home_view_3d") { see("Hier geht 3D gerade nicht"); see("Grundriss öffnen") }
    }
    @Test fun todayEmpty() = shot("today-empty", Stage.EmptyHome) { see("Erste Schritte") }
    @Config(qualifiers = "de-w1280dp-h800dp-land-notnight-240dpi")
    @Test fun todayTablet() = shot("today-tablet") { see("Bad putzen") }
    @Config(qualifiers = "de-w1280dp-h800dp-land-notnight-240dpi")
    @Test fun shoppingTablet() = shot("lists-shopping-tablet", route = "lists_shopping") { see("Bananen") }
    @Test fun searchAll() = shot("search-all", route = "search") {
        see("Alles an")
        compose.onAllNodes(hasSetTextAction())[0].performTextInput("noe")
        see("Notruf und")
    }
    @Test fun searchStart() = shot("search-start", route = "search") { see("Alles an") }
    @Test fun healthWelcome() = shot("health-welcome", route = "health_overview/privacy") { see("Versiegelt") }
    @Test fun healthRecovery() = shot("health-recovery", route = "health_overview/privacy") { setUpHealth(); see("Drucken") }
    @Test fun healthPrivacy() = shot("health-privacy", route = "health_overview/privacy") { openHealth(); see("Codes vergleichen") }
    /** The server has lost an area: the overview says so, and the page behind it offers the way back. */
    @Test fun healthLost() = shot("health-lost", route = "health_overview") {
        openHealth()
        lose()
        see("Hier stimmt etwas nicht")
    }
    @Test fun healthLostWhere() = shot("health-lost-where", route = "health_overview/privacy") {
        openHealth()
        lose()
        see("Wieder auf den Server bringen")
    }
    private fun lose() {
        compose.waitForIdle()
        vaultLost = true
        kotlinx.coroutines.runBlocking { DemoApp.demo.healthRefresh() }
        refresh()
    }
    @Test fun largeHealth() = shot("large-health", route = "health_overview", large = true) { livedInLarge("Hustensaft") }
    @Test fun largeFitness() = shot("large-fitness", route = "health_fitness", large = true) { livedInLarge("7,650") }
    @Test fun largeIllness() = shot("large-illness", route = "health_illness", large = true) { livedInLarge("Grippe") }
    @Test fun largeCycle() = shot("large-cycle", route = "health_cycle", large = true) { livedInLarge("cycle") }
    @Test fun largePrivacy() = shot("large-privacy", route = "health_overview/privacy", large = true) { livedInLarge("Fitness") }
    private fun livedInLarge(until: String) {
        compose.waitUntilAtLeastOneExists(hasText("Set up") and isEnabled(), timeoutMillis = 10_000)
        tap("Set up")
        tap("I wrote it down")
        compose.waitForIdle()
        fillHealth(DemoApp.demo)
        refresh()
        see(until)
    }
    @Test fun healthShare() = shot("health-share", route = "health_overview/privacy") {
        openHealth()
        // The rows below load last; before that the ones above still move.
        see("Codes vergleichen")
        see("Katherine")
        compose.waitForIdle()
        tap("Zyklus")
        see("Wer sieht: Zyklus")
        tap("Nur Tage")
        see("Auch Grace")
    }
    @Test fun healthOverview() = shot("health-overview", route = "health_overview") { livedIn("Fitness"); see("Hustensaft") }
    @Test fun fitness() = shot("health-fitness", route = "health_fitness") { livedIn("Bewegung diese") }
    @Test fun illness() = shot("health-illness", route = "health_illness") { livedIn("Grippe") }
    @Test fun episode() = shot("health-episode", route = "health_illness") { livedIn("Grippe"); tap("Grippe"); see("Wieder gesund") }
    @Test fun cycle() = shot("health-cycle", route = "health_cycle") { openHealth(); see("Zyklustagebuch"); fillHealth(DemoApp.demo); tap("Einschalten"); see("Mehr zu heute"); compose.waitUntil(10_000) { compose.onAllNodesWithContentDescription("Stark", substring = true).fetchSemanticsNodes().isNotEmpty() } }
    @Test fun cycleDay() = shot("health-cycle-day", route = "health_cycle") { openHealth(); see("Zyklustagebuch"); fillHealth(DemoApp.demo); tap("Einschalten"); tap("Mehr zu heute"); see("Beschwerden") }
    // The migraine diary: its page, its sheets and the pages of the summary for the practice.
    @After fun calm() {
        migraineScene = ""
        io.generalpawz.lafamilia.ui.health.diaryReader = { core, person -> core.diaryOf(person) }
    }
    /** The page as somebody sees it who may only read the diary: nobody like that is in the demo family. */
    private fun asReader() {
        io.generalpawz.lafamilia.ui.health.diaryReader = { core, person ->
            when (val diary = core.diaryOf(person)) {
                is io.generalpawz.lafamilia.ui.health.Diary.Kept -> diary.copy(overview = diary.overview.copy(canWrite = false))
                else -> diary
            }
        }
    }
    private fun tapDay(ago: Long) = compose.onNode(hasContentDescription(dayOf(ago), substring = true)).performClick()
    private fun dayOf(ago: Long) = java.time.LocalDate.now().minusDays(ago).format(java.time.format.DateTimeFormatter.ofLocalizedDate(java.time.format.FormatStyle.FULL))
    private fun migraineLived(scene: String = "", until: String = "Anfall beginnt") { migraineScene = scene; livedIn(until) }
    private fun scrollTo(text: String) {
        compose.onNode(hasScrollToNodeAction()).performScrollToNode(hasText(text, substring = true))
        settle()
    }
    @Test fun migraineOff() = shot("health-migraine-off", route = "health_migraine") { openHealth(); see("Migränetagebuch") }
    @Test fun migraineOffNight() = shot("health-migraine-off-night", route = "health_migraine", night = true) { openHealth(); see("Migränetagebuch") }
    @Test fun migraineEmpty() = shot("health-migraine-empty", route = "health_migraine") { openHealth(); tap("Tagebuch einschalten"); see("Noch kein Anfall") }
    @Test fun migraine() = shot("health-migraine", route = "health_migraine") { migraineLived() }
    @Test fun migraineNight() = shot("health-migraine-night", route = "health_migraine", night = true) { migraineLived() }
    @Test fun migraineMiddle() = shot("health-migraine-middle", route = "health_migraine") { migraineLived(); scrollTo("Anfälle pro Monat") }
    @Test fun migraineTriggers() = shot("health-migraine-triggers", route = "health_migraine") { migraineLived(); scrollTo("Was war davor?") }
    @Test fun migraineLower() = shot("health-migraine-lower", route = "health_migraine") { migraineLived(); scrollTo("Wann sofort Hilfe?") }
    @Test fun migraineRunning() = shot("health-migraine-running", route = "health_migraine") { migraineLived("running", "Seit") }
    @Test fun migraineFrequent() = shot("health-migraine-frequent", route = "health_migraine") { migraineLived("many"); scrollTo("Empfohlen werden") }
    @Test fun migraineAttack() = shot("health-migraine-attack", route = "health_migraine") { migraineLived(); tap("Ende nicht eingetragen"); see("Wie stark?") }
    @Test fun migraineAttackNew() = shot("health-migraine-attack-new", route = "health_migraine") { migraineLived(); described("Neu").performClick(); see("Wie stark?") }
    @Test fun migraineDose() = shot("health-migraine-dose", route = "health_migraine") { migraineLived(); scrollTo("Medikament genommen"); tap("Medikament genommen"); see("Wie hat es gewirkt?") }
    @Test fun migraineMedicine() = shot("health-migraine-medicine", route = "health_migraine") { migraineLived(); scrollTo("Medikament hinzufügen"); tap("Medikament hinzufügen"); see("Name des Medikaments") }
    @Test fun migrainePrint() = shot("health-migraine-print", route = "health_migraine") { migraineLived(); scrollTo("Für die Praxis drucken"); tap("Für die Praxis drucken"); see("nicht mehr verschlüsselt") }
    @Test fun migraineEffects() = shot("health-migraine-effects", route = "health_migraine") { migraineLived(); scrollTo("Medikament genommen") }
    @Test fun migraineEffectsNight() = shot("health-migraine-effects-night", route = "health_migraine", night = true) { migraineLived(); scrollTo("Medikament genommen") }
    @Test fun migraineTriggersNight() = shot("health-migraine-triggers-night", route = "health_migraine", night = true) { migraineLived(); scrollTo("Was war davor?") }
    @Test fun largeMigraineTriggers() = shot("large-migraine-triggers", route = "health_migraine", large = true) { livedInLarge("Attack starts"); scrollTo("What came before?") }
    @Test fun largeMigraineEffects() = shot("large-migraine-effects", route = "health_migraine", large = true) { livedInLarge("Attack starts"); scrollTo("Medicine taken") }
    @Test fun migraineDayMany() = shot("health-migraine-day", route = "health_migraine") { migraineLived("day"); tapDay(4); see("Ibuprofen") }
    @Test fun migraineDayDose() = shot("health-migraine-day-dose", route = "health_migraine") { migraineLived(); tapDay(9); see("Wie hat es gewirkt?") }
    @Test fun migraineChooser() = shot("health-migraine-chooser", route = "health_migraine") { migraineLived("chooser"); see("Katherine") }
    @Test fun migraineChooserNight() = shot("health-migraine-chooser-night", route = "health_migraine", night = true) { migraineLived("chooser"); see("Katherine") }
    @Test fun migraineChildOff() = shot("health-migraine-child-off", route = "health_migraine") { migraineLived("chooser"); tap("Katherine"); see("nicht eingeschaltet") }
    @Test fun migraineChildOffNight() = shot("health-migraine-child-off-night", route = "health_migraine", night = true) { migraineLived("chooser"); tap("Katherine"); see("nicht eingeschaltet") }
    @Test fun largeMigraineChildOff() = shot("large-migraine-child-off", route = "health_migraine", large = true) { migraineScene = "chooser"; livedInLarge("Attack starts"); tap("Katherine"); see("not turned on") }
    @Test fun migraineChild() = shot("health-migraine-child", route = "health_migraine") { migraineLived("child"); tap("Katherine"); see("Anfall beginnt") }
    @Test fun migraineChildNight() = shot("health-migraine-child-night", route = "health_migraine", night = true) { migraineLived("child"); tap("Katherine"); see("Anfall beginnt") }
    @Test fun migraineReader() = shot("health-migraine-reader", route = "health_migraine") { asReader(); migraineLived("running", "Seit") }
    @Test fun migraineReaderNight() = shot("health-migraine-reader-night", route = "health_migraine", night = true) { asReader(); migraineLived("running", "Seit") }
    @Test fun migraineReaderLower() = shot("health-migraine-reader-lower", route = "health_migraine") { asReader(); migraineLived("running", "Seit"); scrollTo("Wann sofort Hilfe?") }
    @Config(qualifiers = "de-w1280dp-h800dp-land-notnight-240dpi")
    @Test fun migraineTablet() = shot("health-migraine-tablet", route = "health_migraine") { migraineLived() }
    @Config(qualifiers = "de-w1280dp-h800dp-land-notnight-240dpi")
    @Test fun migraineTabletRunning() = shot("health-migraine-tablet-running", route = "health_migraine") { migraineLived("running", "Seit") }
    @Test fun migraineHelp() = shot("health-migraine-help", route = "health_migraine/help") { openHealth(); see("112") }
    @Test fun largeMigraine() = shot("large-migraine", route = "health_migraine", large = true) { livedInLarge("Attack starts") }
    @Test fun largeMigraineRunning() = shot("large-migraine-running", route = "health_migraine", large = true) { migraineScene = "running"; livedInLarge("Since") }
    @Test fun largeMigraineAttack() = shot("large-migraine-attack", route = "health_migraine", large = true) { livedInLarge("Attack starts"); tap("End not noted"); see("How strong?") }

    /** The summary's pages, drawn on this machine as the printer would get them. */
    @Test fun migraineSummary() = shot("health-migraine-paper", route = "health_migraine") {
        migraineLived()
        val report = summaryReport()
        // The range starts on the first of a month, so that the rows of the months add up to the figures above them.
        assertEquals(report.attacks, report.months.sumOf { it.attacks })
        assertEquals(report.painkillerDays, report.months.sumOf { it.painkillerDays })
        draw(report, 595f, 842f, "health-migraine-paper")
    }

    /** A smaller sheet: the columns are fitted to it, nothing falls off at the right. */
    @Test fun migraineSummaryOnA5() = shot("health-migraine-paper-a5", route = "health_migraine") {
        migraineLived()
        draw(summaryReport(), 420f, 595f, "health-migraine-paper-a5")
    }

    private fun summaryReport(): io.generalpawz.lafamilia.core.MigraineReport {
        val today = java.time.LocalDate.now()
        val zone = java.time.ZoneId.systemDefault().id
        // A dose whose name is for later, as the quiet screen notes it when names are hidden.
        kotlinx.coroutines.runBlocking {
            DemoApp.demo.saveMigraineDose("ada", io.generalpawz.lafamilia.core.MigraineDoseDraft("", "", "", "", true, System.currentTimeMillis() - 2 * 86_400_000L, zone, io.generalpawz.lafamilia.core.Effect.NOT_SAID))
        }
        val from = java.time.YearMonth.from(today).minusMonths(5).atDay(1)
        return DemoApp.demo.migraineReport("ada", from.toString(), today.toString(), System.currentTimeMillis(), zone, true, true)
    }

    private fun draw(report: io.generalpawz.lafamilia.core.MigraineReport, width: Float, height: Float, name: String) {
        val context = ApplicationProvider.getApplicationContext<android.content.Context>()
        val pages = io.generalpawz.lafamilia.ui.health.migrainePages(context, report, "Ada", width, height)
        pages.forEachIndexed { index, draw ->
            val picture = android.graphics.Bitmap.createBitmap((width * 2).toInt(), (height * 2).toInt(), android.graphics.Bitmap.Config.ARGB_8888)
            val canvas = android.graphics.Canvas(picture)
            canvas.drawColor(android.graphics.Color.WHITE)
            canvas.scale(2f, 2f)
            draw(canvas)
            File(System.getProperty("lafamilia.shots")!!, "$name-${index + 1}.png").also { it.parentFile!!.mkdirs() }.outputStream().use { picture.compress(android.graphics.Bitmap.CompressFormat.PNG, 100, it) }
        }
    }
    @Test fun medication() = shot("health-medication", route = "health_illness") { openHealth(); tap("Medikament hinzu"); see("Wen erinnern") }
    /** An area of a child that was erased says so, and a tap makes it anew. */
    @Test fun healthChildErased() = shot("health-child-erased", route = "health_overview/privacy") {
        eraseOneOfTheChild()
        see("Gelöscht. Tippe")
        compose.onNodeWithText("Gelöscht. Tippe", substring = true).performScrollTo()
    }
    @Test fun healthChildErasedAnew() = shot("health-child-anew", route = "health_overview/privacy") {
        eraseOneOfTheChild()
        see("Gelöscht. Tippe")
        compose.onNodeWithText("Gelöscht. Tippe", substring = true).performScrollTo().performClick()
        compose.waitUntil(10_000) { compose.onAllNodesWithText("Gelöscht. Tippe", substring = true).fetchSemanticsNodes().isEmpty() }
    }
    private fun eraseOneOfTheChild() {
        openHealth()
        compose.waitForIdle()
        kotlinx.coroutines.runBlocking {
            DemoApp.demo.healthSetUpChild("katherine", emptyList())
            DemoApp.demo.healthDeleteVault("katherine", io.generalpawz.lafamilia.core.HealthArea.ILLNESS)
        }
        refresh()
        see("Katherine Johnson")
    }
    @Test fun healthChild() = shot("health-child", route = "health_overview/privacy") { openHealth(); tap("Gesundheit einrichten"); see("Wer kümmert") }
    @Test fun signOut() = shot("sign-out", route = "health_overview/privacy") {
        openHealth()
        see("Codes vergleichen")
        compose.onAllNodesWithText("Heute")[0].performClick()
        described("Einstellungen").performClick()
        tap("Abmelden")
        see("Schlüssel auf Papier")
    }
    @Test fun healthCheck() = shot("health-check", route = "health_overview/privacy") { openHealth(); tap("Codes vergleichen"); see("Setzt euch") }
    @Test fun inbox() = shot("inbox", route = "inbox") { settle(); compose.onNodeWithText("Abmelden").assertDoesNotExist() }
    @Test fun settings() = shot("settings") { see("Ada"); described("Einstellungen").performClick(); see("Abmelden") }
    @Test fun add() = shot("add") { see("Ada"); described("Neu").performClick(); see("Was ist zu tun") }

    /** Touches a place on the menu's dial: at an [angle] clockwise from the top. */
    private fun dial(radius: Int, angle: Float) {
        compose.waitForIdle()
        compose.onRoot().performTouchInput {
            val at = Math.toRadians(angle - 90.0)
            click(Offset(width / 2f + radius.dp.toPx() * kotlin.math.cos(at).toFloat(), height - (72 + 284).dp.toPx() + radius.dp.toPx() * kotlin.math.sin(at).toFloat()))
        }
        compose.waitForIdle()
    }

    @Test fun radial() = shot("radial-1") { see("Ada"); described("Menü").performClick() }
    @Test fun radialNight() = shot("radial-1-night", night = true) { see("Ada"); described("Menü").performClick() }
    // The module that is open stands at the top.
    @Test fun radialSections() = shot("radial-2", route = "home_rooms") { see("Flur"); described("Menü").performClick(); dial(128, 0f) }
    @Test fun radialSectionsNight() = shot("radial-2-night", night = true) { see("Ada"); described("Menü").performClick(); dial(128, 270f); dial(68, 315f) }
    /** The dial on its way to the page. */
    @Test fun radialBecomesPage() = shot("radial-3") {
        see("Ada"); described("Menü").performClick(); compose.waitForIdle()
        compose.mainClock.autoAdvance = false
        compose.onNodeWithText("Als Seite").performClick()
        compose.mainClock.advanceTimeBy(260)
        captureScreenRoboImage(File(System.getProperty("lafamilia.shots")!!, "radial-3-between.png").path)
        compose.mainClock.autoAdvance = true
        see("Alle Bereiche")
    }
    @Test fun radialPageNight() = shot("radial-3-night", night = true, route = "calendar_week") { see("Zahnarzt"); described("Menü").performTouchInput { longClick() }; see("Alle Bereiche") }
    @Test fun largeRadial() = shot("large-radial", large = true) { see("Ada"); described("Menu").performClick(); dial(128, 270f) }
    @Test fun largeRadialPage() = shot("large-radial-page", large = true) { see("Ada"); described("Menu").performTouchInput { longClick() }; see("Everything") }
    @Config(qualifiers = "de-w1280dp-h800dp-land-notnight-240dpi")
    @Test fun radialTablet() = shot("radial-tablet") { see("Bad putzen"); described("Menü").performClick() }
    /** Scan in the menu opens the camera, without another button. */
    @Test fun radialScans() = shot("radial-scan", route = "inventory_places") {
        see("Küche"); described("Menü").performClick(); dial(128, 0f); dial(140, 144f)
        val started = org.robolectric.Shadows.shadowOf(ApplicationProvider.getApplicationContext<android.app.Application>()).nextStartedActivity
        org.junit.Assert.assertEquals("com.journeyapps.barcodescanner.CaptureActivity", started?.component?.className)
    }

    @Test fun myDay() = shot("tasks-my-day", route = "tasks_my_day") { see("Bad putzen") }
    @Test fun allTasks() = shot("tasks-all", route = "tasks_all") { see("Zimmer") }
    @Test fun task() = shot("tasks-sheet", route = "tasks_all") { tap("Bad putzen"); see("Waschbecken") }
    @Test fun taskNew() = shot("tasks-new", route = "tasks_all") {
        see("Zimmer")
        described("Neu").performClick()
        see("Was ist zu tun")
        compose.onAllNodes(hasSetTextAction())[0].performTextInput("Müll rausbringen jeden Dienstag 18 Uhr")
        compose.waitForIdle()
    }
    @Test fun rotation() = shot("tasks-rotation", route = "tasks_rotation") { see("Wer ist dran") }
    @Test fun routines() = shot("tasks-routines", route = "tasks_routines") { see("Abendrunde") }
    @Test fun routine() = shot("tasks-routine-steps", route = "tasks_my_day") { tap("Abendrunde"); see("Haustür") }
    @Test fun rewards() = shot("tasks-rewards", route = "tasks_rewards") { see("Katherine") }
    @Test fun agenda() = shot("calendar-agenda", route = "calendar_agenda") { see("Zahnarzt") }
    @Test fun outside() = shot("calendar-outside", route = "calendar_feeds") { see("Müllabfuhr") }
    @Test fun outsideNew() = shot("calendar-outside-new", route = "calendar_feeds") {
        tap("Kalender hinzu")
        see("Adresse des")
        compose.onAllNodes(hasSetTextAction())[0].performTextInput("webcal://abfall.example.org/lindenstrasse.ics")
        tap("Nachsehen")
        see("Restmüll")
    }
    @Test fun week() = shot("calendar-week", route = "calendar_week") { see("Zahnarzt") }
    @Test fun month() = shot("calendar-month", route = "calendar_month") { see("Zahnarzt") }
    @Test fun monthNight() = shot("calendar-month-night", route = "calendar_month", night = true) { see("Zahnarzt") }
    @Test fun event() = shot("calendar-event", route = "calendar_agenda") { tap("Zahnarzt"); see("Bonusheft") }
    @Test fun eventNew() = shot("calendar-new", route = "calendar_agenda") {
        see("Zahnarzt")
        described("Neu").performClick()
        see("Was steht an")
        compose.onAllNodes(hasSetTextAction())[0].performTextInput("Elternabend 12.1. 19-21 Uhr")
        compose.waitForIdle()
    }
    @Test fun birthdays() = shot("calendar-birthdays", route = "calendar_birthdays") { see("Charles") }
    @Test fun birthday() = shot("calendar-birthday-sheet", route = "calendar_birthdays") { tap("Tante Mary"); see("Jahr") }

    @Test fun shopping() = shot("lists-shopping", route = "lists_shopping") { see("Bananen") }
    @Test fun shoppingNight() = shot("lists-shopping-night", route = "lists_shopping", night = true) { see("Bananen") }
    @Test fun custom() = shot("lists-custom", route = "lists_custom") { see("Filme") }
    @Test fun packing() = shot("lists-packing", route = "lists_custom/seed-list-packing") { see("Skihelme") }
    @Test fun wishlists() = shot("lists-wishlists", route = "lists_wishlists") { see("Katherines") }
    @Test fun wishlist() = shot("lists-wishlist", route = "lists_wishlists/seed-list-wish-k") { see("Teleskop") }
    @Test fun gifts() = shot("lists-gifts", route = "lists_gifts") { see("Teleskop") }
    @Test fun wish() = shot("lists-wish", route = "lists_wishlists/seed-list-wish-a") { tap("Konzertkarten"); see("Wie sehr") }
    @Test fun recipes() = shot("kitchen-recipes", route = "kitchen_recipes") { see("Pfannkuchen") }
    @Test fun recipe() = shot("kitchen-recipe", route = "kitchen_recipes/seed-recipe-pasta") { see("Zutaten") }
    @Test fun recipeNight() = shot("kitchen-recipe-night", route = "kitchen_recipes/seed-recipe-cake", night = true) { see("Zutaten") }
    @Test fun cookable() = shot("kitchen-cookable", route = "kitchen_cook") { see("Pfannkuchen") }
    @Test fun cooking() = shot("kitchen-cooking", route = "kitchen_cook/seed-recipe-pasta//4") { tap("Weiter"); see("Schritt 1"); tap("Weiter"); see("Schritt 2") }
    @Test fun mealPlan() = shot("kitchen-meal-plan", route = "kitchen_meal_plan") { see("Reste") }
    @Test fun mealNew() = shot("kitchen-meal-new", route = "kitchen_meal_plan") { see("Reste"); described("Neu").performClick(); see("Wer kocht") }
    @Test fun recipeNew() = shot("kitchen-recipe-new", route = "kitchen_recipes") { see("Pfannkuchen"); described("Neu").performClick(); see("Name des Gerichts") }
    @Test fun import() = shot("kitchen-import", route = "kitchen_import") { see("Adresse") }

    @Test fun memberSheet() = shot("family-member", route = "family_members") { tap("Alan Turing"); see("Entfernen".lowercase()) }
    @Test fun childAdd() = shot("family-child", route = "family_members") { tap("Kind ohne"); see("anmelden kann") }
    @Test fun emergencyCards() = shot("health-emergency", route = "health_emergency") { see("Deine Notfallkarte"); see("Grace") }
    @Test fun emergencyCard() = shot("health-emergency-card", route = "health_emergency") { tap("Alan"); see("Bienenstiche"); see("Asthma") }
    @Test fun emergencyNew() = shot("health-emergency-new", route = "health_emergency") { tap("Karte anlegen"); see("Karte einschalten"); see("nicht versiegelt") }
    @Test fun emergencyOwn() = shot("health-emergency-own", route = "health_emergency", night = true) {
        DemoApp.demo.saveEmergencyCard(SPACE, io.generalpawz.lafamilia.core.EmergencyDraft("ada", "b_pos", "Latex", "", "", emptyList(), "", ""), null)
        refresh(); see("Latex"); tap("Ada"); see("Auf dem Sperrbildschirm")
    }
    @Test fun largeEmergency() = shot("large-emergency", route = "health_emergency", large = true) { tap("Alan"); see("Asthma") }
    @Test fun contacts() = shot("family-contacts", route = "family_contacts") { see("Curie") }
    @Test fun contact() = shot("family-contact", route = "family_contacts") { tap("Dr. Marie"); see("Lindenstr") }
    @Test fun documents() = shot("family-documents", route = "family_documents") { see("Reisepass") }
    @Test fun document() = shot("family-document", route = "family_documents") { tap("Reisepass Alan"); see("Wo es liegt") }
    @Test fun activity() = shot("family-activity", route = "family_activity") { see("Linsencurry") }

    @Test fun board() = shot("family-board", route = "family_board") { see("Schornsteinfeger") }
    @Test fun members() = shot("family-members", route = "family_members") { see("Grace") }

    @Test fun plan() = shot("home-plan", route = "home_plan") {
        compose.waitUntilAtLeastOneExists(hasContentDescription("Alles zeigen"), 10_000)
        compose.waitForIdle()
    }
    @Test fun planRoom() = shot("home-plan-room", route = "home_plan") {
        compose.waitUntilAtLeastOneExists(hasContentDescription("Alles zeigen"), 10_000)
        compose.waitForIdle()
        compose.onRoot().performTouchInput { click(Offset(width * 0.42f, height * 0.38f)) }
        see("Eigenschaften")
    }
    /** The model of the 3D view as a file, which any glTF viewer shows: Filament has no place to draw in here. */
    @Test fun model() {
        assumeTrue("home-model".contains(System.getProperty("lafamilia.only").orEmpty()))
        val folder = File(System.getProperty("lafamilia.shots")!!).apply { mkdirs() }
        val core = demoCore(Stage.Full)
        File(folder, "home.glb").writeBytes(core.homeModel(SPACE, null, null))
        File(folder, "home-marked.glb").writeBytes(core.homeModel(SPACE, 0, "seed-item-milk"))
    }

    @Test fun rooms() = shot("home-rooms", route = "home_rooms") { see("Flur") }
    @Test fun roomSheet() = shot("home-room-sheet", route = "home_rooms") { tap("Küche"); see("Deckenhöhe") }
    @Test fun addRoom() = shot("home-room-add", route = "home_rooms") { see("Flur"); described("Neu").performClick(); see("Beginnen mit") }
    @Test fun maintenance() = shot("home-maintenance", route = "home_maintenance") { see("Rauchmelder") }
    @Test fun undo() = shot("home-maintenance-undo", route = "home_maintenance") {
        see("Rauchmelder")
        compose.onAllNodesWithContentDescription("Erledigt")[0].performClick()
        see("Rückgängig")
    }
    @Test fun job() = shot("home-job-sheet", route = "home_maintenance") { tap("Rauchmelder"); see("Wie oft") }
    @Test fun meters() = shot("home-meters", route = "home_meters") { see("Strom") }
    @Test fun manual() = shot("home-manual", route = "home_manual") { see("Haupthahn") }
    @Test fun wifi() = shot("home-manual-wifi", route = "home_manual") { tap("WLAN für Gäste"); see("Scannen") }

    @Test fun places() = shot("stock-home", route = "inventory_places") { see("Küche") }
    @Test fun fridge() = shot("stock-fridge", route = "inventory_places/seed-thing-fridge") { see("Milch") }
    @Test fun fridgeNight() = shot("stock-fridge-night", route = "inventory_places/seed-thing-fridge", night = true) { see("Milch") }
    @Test fun itemPhoto() = shot("stock-item-photo", route = "inventory_places/seed-box-tools") { tap("Akkuschrauber"); see("Umzugskisten ›") }
    @Test fun tools() = shot("stock-tools", route = "inventory_places/seed-box-tools") { see("Akkuschrauber") }
    @Test fun documentPhoto() = shot("family-document-photo", route = "family_documents") { tap("Personalausweis Ada"); see("Läuft ab") }
    @Test fun item() = shot("stock-item-sheet", route = "inventory_places/seed-thing-fridge") { tap("Milch"); see("Küche ›") }
    @Test fun search() = shot("stock-search", route = "inventory_search") {
        see("Was suchst du")
        compose.onNode(hasSetTextAction()).performTextInput("ke")
        see("Kaffee")
    }
    @Test fun scan() = shot("stock-scan", route = "inventory_scan") { see("Barcode") }
    @Test fun expiring() = shot("stock-expiring", route = "inventory_expiring") { see("Joghurt") }
    @Test fun low() = shot("stock-low", route = "inventory_low_stock") { see("Kaffee") }
}
