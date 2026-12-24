package io.generalpawz.lafamilia

import android.content.Intent
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.test.ExperimentalTestApi
import androidx.compose.ui.test.click
import androidx.compose.ui.test.hasContentDescription
import androidx.compose.ui.test.hasSetTextAction
import androidx.compose.ui.test.onAllNodesWithContentDescription
import androidx.compose.ui.test.onRoot
import androidx.compose.ui.test.performTextInput
import androidx.compose.ui.unit.dp
import androidx.test.core.app.ApplicationProvider
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.junit4.createEmptyComposeRule
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performTouchInput
import androidx.compose.ui.test.longClick
import androidx.test.core.app.ActivityScenario
import com.github.takahirom.roborazzi.ExperimentalRoborazziApi
import com.github.takahirom.roborazzi.captureScreenRoboImage
import java.io.File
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

    private fun shot(name: String, stage: Stage = Stage.Full, route: String? = null, night: Boolean = false, act: () -> Unit = {}) {
        assumeTrue(name.contains(System.getProperty("lafamilia.only").orEmpty()))
        if (night) RuntimeEnvironment.setQualifiers("+night")
        DemoApp.demo = demoCore(stage)
        val start = Intent(ApplicationProvider.getApplicationContext(), MainActivity::class.java)
        if (route != null) start.putExtra(MainActivity.ROUTE, route)
        ActivityScenario.launch<MainActivity>(start).use {
            compose.waitForIdle()
            act()
            compose.waitForIdle()
            captureScreenRoboImage(File(System.getProperty("lafamilia.shots")!!, "$name.png").path)
        }
    }

    /** Waits until a text is on screen: what the core answers comes from another thread. */
    private fun see(text: String) =
        compose.waitUntilAtLeastOneExists(hasText(text, substring = true), timeoutMillis = 10_000)

    private fun described(text: String) = compose.onNodeWithContentDescription(text)

    private fun tap(text: String) {
        see(text)
        compose.onAllNodesWithText(text, substring = true)[0].performClick()
    }

    @Test fun connect() = shot("connect", Stage.Fresh) { see("Server") }
    @Test fun signIn() = shot("sign-in", Stage.SignedOut) { see("Familien-Login") }
    @Test fun noHousehold() = shot("no-household", Stage.NoHousehold) { see("Haushalt") }

    @Test fun today() = shot("today") { see("Ada") }
    @Test fun todayNight() = shot("today-night", night = true) { see("Ada") }
    @Test fun todayEmpty() = shot("today-empty", Stage.EmptyHome) { see("Ada") }
    @Test fun inbox() = shot("inbox", route = "inbox") { see("Konto") }
    @Test fun add() = shot("add") { see("Ada"); described("Neu").performClick(); see("Anpinnen") }

    @Test fun radial() = shot("radial-1") { see("Ada"); described("Menü").performClick() }
    @Test fun radialSections() = shot("radial-2", route = "home_rooms") {
        see("Flur")
        described("Menü").performClick()
        // The module in the middle of the wheel is the open one.
        compose.onRoot().performTouchInput { click(Offset(width - 46.dp.toPx() - 76.dp.toPx(), height - 46.dp.toPx() - 72.dp.toPx() - 76.dp.toPx())) }
    }
    @Test fun radialNames() = shot("radial-names", night = true) { see("Ada"); described("Menü").performTouchInput { longClick() } }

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
    @Test fun item() = shot("stock-item-sheet", route = "inventory_places/seed-thing-fridge") { tap("Milch"); see("Mindestbestand") }
    @Test fun search() = shot("stock-search", route = "inventory_search") {
        see("Was suchst du")
        compose.onNode(hasSetTextAction()).performTextInput("ke")
        see("Kaffee")
    }
    @Test fun scan() = shot("stock-scan", route = "inventory_scan") { see("Barcode") }
    @Test fun expiring() = shot("stock-expiring", route = "inventory_expiring") { see("Joghurt") }
    @Test fun low() = shot("stock-low", route = "inventory_low_stock") { see("Kaffee") }
    @Test fun coming() = shot("coming", route = "health_overview") { see("Kommt noch") }
}
