package io.generalpawz.lafamilia

import android.content.Intent
import androidx.compose.ui.test.ExperimentalTestApi
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.junit4.createEmptyComposeRule
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollTo
import androidx.test.core.app.ActivityScenario
import androidx.test.core.app.ApplicationProvider
import com.github.takahirom.roborazzi.ExperimentalRoborazziApi
import com.github.takahirom.roborazzi.captureScreenRoboImage
import io.generalpawz.lafamilia.core.Core
import io.generalpawz.lafamilia.core.HealthPrefs
import java.io.File
import kotlinx.coroutines.runBlocking
import org.junit.Assert.assertTrue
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
 * The quiet screen of an attack, every page and state of it, drawn into
 * `android/app/build/shots` like the other screens: `make shots ONLY=quiet`.
 * It has a class of its own so that it does not share lines with the others.
 */
@OptIn(ExperimentalRoborazziApi::class, ExperimentalTestApi::class)
@RunWith(RobolectricTestRunner::class)
@GraphicsMode(GraphicsMode.Mode.NATIVE)
@Config(sdk = [36], qualifiers = PHONE, application = DemoApp::class)
class QuietScreensTest {
    @get:Rule
    val compose = createEmptyComposeRule()

    /** What the test does to the core before the screen opens; returns the key to open, or `null` for the person's own. */
    private fun shot(
        name: String,
        night: Boolean = false,
        large: Boolean = false,
        diary: Boolean = true,
        prepare: (Core) -> String? = { null },
        act: (Core, String?) -> Unit = { _, _ -> },
    ) {
        assumeTrue(name.contains(System.getProperty("lafamilia.only").orEmpty()))
        if (night) RuntimeEnvironment.setQualifiers("+night")
        if (large) {
            RuntimeEnvironment.setQualifiers("en-w360dp-h800dp-notnight-420dpi")
            RuntimeEnvironment.setFontScale(1.5f)
        }
        val core = demoCore(Stage.Full)
        DemoApp.demo = core
        runBlocking { core.healthSetUp() }
        if (diary) fillAttacks(core) else runBlocking { }
        val key = prepare(core)
        val start = QuietActivity.intent(ApplicationProvider.getApplicationContext(), key)
        ActivityScenario.launch<QuietActivity>(start).use {
            compose.waitForIdle()
            act(core, key)
            settle()
            captureScreenRoboImage(File(System.getProperty("lafamilia.shots")!!, "$name.png").path)
        }
    }

    private fun settle() = repeat(4) {
        compose.waitForIdle()
        Thread.sleep(80)
        compose.waitForIdle()
    }

    private fun see(text: String) = try {
        compose.waitUntilAtLeastOneExists(hasText(text, substring = true), timeoutMillis = 10_000)
    } catch (e: androidx.compose.ui.test.ComposeTimeoutException) {
        captureScreenRoboImage(File(System.getProperty("lafamilia.shots")!!, "failed-quiet.png").path)
        throw e
    }

    private fun tap(text: String) {
        see(text)
        // A button at the foot of a long page is below the edge until it is scrolled to.
        compose.onAllNodesWithText(text, substring = true)[0].performScrollTo().performClick()
        settle()
    }

    private fun running(core: Core) = startAttack(core, 110, 15)

    // The main page: the attack runs, one dose is noted.
    @Test fun main() = shot("quiet-main", prepare = { running(it); it.migraineNow(System.currentTimeMillis()).running.first().key }) { _, _ -> see("genommen") }
    /** Nothing taken yet: the dose button is the bright one. Afterwards it looks like the others. */
    @Test fun mainFirst() = shot("quiet-main-first", prepare = { startAttack(it, 40) }) { _, _ -> see("genommen") }
    @Test fun mainFirstNight() = shot("quiet-main-first-night", night = true, prepare = { startAttack(it, 40) }) { _, _ -> see("genommen") }
    @Test fun mainFirstLarge() = shot("quiet-large-main-first", large = true, prepare = { startAttack(it, 40) }) { _, _ -> see("taken") }
    @Test fun mainNight() = shot("quiet-main-night", night = true, prepare = { running(it) }) { _, _ -> see("genommen") }
    @Test fun mainLarge() = shot("quiet-large-main", large = true, prepare = { running(it) }) { _, _ -> see("taken") }

    /** The widget or a tap on "starts now": nothing runs, so the screen begins one at once. */
    @Test fun begins() = shot("quiet-begins") { _, _ -> see("Rückgängig") }
    @Test fun beginsUndo() = shot("quiet-begins-undone") { _, _ -> tap("Rückgängig") }

    @Test fun doseTaken() = shot("quiet-dose-taken", prepare = { running(it) }) { _, _ -> tap("genommen"); see("Rückgängig") }
    @Test fun doseDue() = shot("quiet-dose-due", prepare = { startAttack(it, 200, 20) }) { _, _ -> see("nach dem Medikament") }
    @Test fun doseDueLarge() = shot("quiet-large-dose-due", large = true, prepare = { startAttack(it, 200, 20) }) { _, _ -> see("after the medicine") }
    @Test fun doseDueNight() = shot("quiet-dose-due-night", night = true, prepare = { startAttack(it, 200, 20) }) { _, _ -> see("nach dem Medikament") }
    /** A wrong answer to the question is taken back from the bar, and the question is due again. */
    @Test fun effectTakenBack() = shot("quiet-effect-answered", prepare = { startAttack(it, 200, 20) }) { core, _ ->
        tap("Besser")
        see("Antwort: Besser")
        assertTrue(core.migraineNow(System.currentTimeMillis()).running.single().attack.doses.single().effect == io.generalpawz.lafamilia.core.Effect.BETTER)
        tap("Rückgängig")
        see("nach dem Medikament")
        assertTrue(core.migraineNow(System.currentTimeMillis()).running.single().attack.doses.single().effect == io.generalpawz.lafamilia.core.Effect.NOT_SAID)
    }
    @Test fun effectAnsweredLarge() = shot("quiet-large-effect-answered", large = true, prepare = { startAttack(it, 200, 20) }) { _, _ -> tap("Better"); see("Undo") }
    @Test fun medicines() = shot("quiet-medicines", prepare = { running(it) }) { _, _ -> tap("Anderes Medikament"); see("Welches") }
    @Test fun how() = shot("quiet-how", prepare = { running(it) }) { _, _ -> tap("Wie ist es?"); tap("Mittel"); tap("Links") }
    @Test fun howLarge() = shot("quiet-large-how", large = true, prepare = { running(it) }) { _, _ -> tap("How is it?"); tap("Moderate"); tap("Left") }
    @Test fun startTime() = shot("quiet-start-time", prepare = { running(it) }) { _, _ -> tap("Wie ist es?"); tap("früher begonnen"); tap("1 Std früher") }

    @Test fun end() = shot("quiet-end", prepare = { running(it) }) { _, _ -> tap("Vorbei"); see("Jetzt vorbei") }
    /** Nothing was noted for hours: "now" is not offered. */
    @Test fun endNeedsTime() = shot("quiet-end-needs-time", prepare = { startAttack(it, 400) }) { _, _ -> tap("Vorbei"); see("War früher vorbei") }
    @Test fun endTime() = shot("quiet-end-time", prepare = { startAttack(it, 400) }) { _, _ -> tap("Vorbei"); tap("War früher vorbei"); tap("1 Std früher") }
    @Test fun endTimeLarge() = shot("quiet-large-end-time", large = true, prepare = { startAttack(it, 400) }) { _, _ -> tap("It is over"); tap("It was over earlier"); tap("1 h earlier") }
    @Test fun ended() = shot("quiet-ended", prepare = { running(it) }) { _, _ -> tap("Vorbei"); tap("Jetzt vorbei"); see("Vorbei um") }
    @Test fun endedAsks() = shot("quiet-ended-asks", prepare = { startAttack(it, 200, 20) }) { _, _ -> tap("Vorbei"); tap("Jetzt vorbei"); see("nach dem Medikament") }

    @Test fun unsure() = shot("quiet-unsure", prepare = { startAttack(it, 20 * 60) }) { _, _ -> see("Läuft es noch") }
    @Test fun unsureLarge() = shot("quiet-large-unsure", large = true, prepare = { startAttack(it, 20 * 60) }) { _, _ -> see("still on") }
    @Test fun long() = shot("quiet-long", prepare = { core ->
        val key = startAttack(core, 80 * 60)
        core.migraineNote(key, io.generalpawz.lafamilia.core.AttackDraft("", null, null, null, null, null, io.generalpawz.lafamilia.core.Pain.MODERATE, null, null, null, null, null, null, null))
        key
    }) { _, _ -> see("drei Tagen") }

    @Test fun help() = shot("quiet-help", prepare = { running(it) }) { _, _ -> tap("Wann sofort Hilfe"); see("Im Zweifel") }
    @Test fun helpLarge() = shot("quiet-large-help", large = true, prepare = { running(it) }) { _, _ -> tap("When to get help"); see("If in doubt") }

    /** With "ask before opening" on and no open session the core names no medicine. */
    @Test fun namesHidden() = shot("quiet-names-hidden", prepare = {
        running(it)
        it.setHealthPrefs(HealthPrefs(false, true))
        it.healthLock()
        null
    }) { _, _ -> see("Medikament genommen") }

    /** The attack was taken back on another phone: the next tap is refused, and says so with the time of the tap. */
    @Test fun failed() = shot("quiet-failed", prepare = { running(it) }) { core, _ ->
        see("genommen")
        core.migraineNow(System.currentTimeMillis()).running.forEach { core.migraineEnd(it.key, System.currentTimeMillis() - 60_000) }
        tap("genommen")
        see("Nicht notiert")
    }
    @Test fun failedLarge() = shot("quiet-large-failed", large = true, prepare = { running(it) }) { core, _ ->
        see("taken")
        core.migraineNow(System.currentTimeMillis()).running.forEach { core.migraineEnd(it.key, System.currentTimeMillis() - 60_000) }
        tap("taken")
        see("Not noted")
    }

    /** Opened with the key of an attack that is a minute old, as from the widget or the Migraine page: the start can be taken back. */
    @Test fun byMistake() = shot("quiet-by-mistake", prepare = { startAttack(it, 1) }) { _, _ -> see("Aus Versehen gestartet") }
    @Test fun byMistakeNight() = shot("quiet-by-mistake-night", night = true, prepare = { startAttack(it, 1) }) { _, _ -> see("Aus Versehen gestartet") }
    @Test fun byMistakeLarge() = shot("quiet-large-by-mistake", large = true, prepare = { startAttack(it, 1) }) { _, _ -> see("Started by mistake") }

    /** Somebody in the first weeks has one medicine: another one can be noted all the same. */
    @Test fun oneMedicine() = shot("quiet-one-medicine", diary = false, prepare = { core ->
        kotlinx.coroutines.runBlocking {
            core.migraineTurnOn("ada", java.time.LocalDate.now().toString())
            core.saveMigraineMedicine("ada", io.generalpawz.lafamilia.core.MigraineMedicineDraft("", "Ibuprofen", "400 mg", true))
        }
        startAttack(core, 40)
    }) { _, _ -> see("Anderes Medikament"); tap("Anderes Medikament"); see("Ein anderes, Name später") }
    @Test fun oneMedicineMain() = shot("quiet-one-medicine-main", diary = false, prepare = { core ->
        kotlinx.coroutines.runBlocking {
            core.migraineTurnOn("ada", java.time.LocalDate.now().toString())
            core.saveMigraineMedicine("ada", io.generalpawz.lafamilia.core.MigraineMedicineDraft("", "Ibuprofen", "400 mg", true))
        }
        startAttack(core, 40)
    }) { _, _ -> see("Anderes Medikament") }

    /** An attack that nobody ended for a day: whole days can be stepped over, and the end of another day reads as a day and a time. */
    @Test fun unsureTime() = shot("quiet-unsure-time", prepare = { startAttack(it, 30 * 60) }) { _, _ -> tap("War vorbei um"); tap("1 Tag früher"); see("1 Tag später") }
    @Test fun endedOtherDay() = shot("quiet-ended-other-day", prepare = { startAttack(it, 30 * 60) }) { _, _ ->
        tap("War vorbei um")
        tap("1 Tag früher")
        tap("Das stimmt")
        see("Vorbei:")
    }
    @Test fun endedOtherDayLarge() = shot("quiet-large-ended-other-day", large = true, prepare = { startAttack(it, 30 * 60) }) { _, _ ->
        tap("It was over at")
        tap("1 day earlier")
        tap("That is right")
        see("Over:")
    }

    @Test fun nothingRuns() = shot("quiet-idle", prepare = { "mig|none|none" }) { _, _ -> see("Gerade läuft kein Anfall") }
    @Test fun diaryOff() = shot("quiet-off", diary = false) { _, _ -> see("ist aus") }

    /** Tapping an answer that was said takes it back; the mark goes. */
    @Test fun answersAreTakenBack() = shot("quiet-how-taken-back", prepare = { running(it) }) { core, _ ->
        val seen = { core.migraineNow(System.currentTimeMillis()).running.single().attack }
        tap("Wie ist es?")
        tap("Mittel")
        tap("Links")
        tap("Ja")
        assertTrue(seen().pain == io.generalpawz.lafamilia.core.Pain.MODERATE)
        assertTrue(seen().aura == io.generalpawz.lafamilia.core.Said.YES)
        tap("Mittel")
        tap("Ja")
        assertTrue(seen().pain == io.generalpawz.lafamilia.core.Pain.NOT_SAID)
        assertTrue(seen().aura == io.generalpawz.lafamilia.core.Said.NOT_SAID)
        assertTrue(seen().side == io.generalpawz.lafamilia.core.Side.LEFT)
    }
    @Test fun howNight() = shot("quiet-how-night", night = true, prepare = { running(it) }) { _, _ -> tap("Wie ist es?"); tap("Mittel"); tap("Links") }
    @Test fun tapsAreSaved() = shot("quiet-saved-check", prepare = { running(it) }) { core, _ ->
        tap("Wie ist es?")
        tap("Mittel")
        tap("Zurück")
        val seen = core.migraineNow(System.currentTimeMillis()).running.single().attack
        assertTrue(seen.pain == io.generalpawz.lafamilia.core.Pain.MODERATE)
        assertTrue(seen.doses.size == 1)
    }
}
