package io.generalpawz.lafamilia

import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.test.TouchInjectionScope
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.click
import androidx.compose.ui.test.junit4.createComposeRule
import androidx.compose.ui.test.longClick
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.onRoot
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollTo
import androidx.compose.ui.test.performTouchInput
import androidx.compose.ui.unit.dp
import androidx.test.core.app.ApplicationProvider
import io.generalpawz.lafamilia.core.navigation
import io.generalpawz.lafamilia.ui.MenuChoice
import io.generalpawz.lafamilia.ui.Radial
import io.generalpawz.lafamilia.ui.kit.LaFamiliaTheme
import kotlin.math.cos
import kotlin.math.sin
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Before
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import org.robolectric.annotation.GraphicsMode

/** The round menu under a finger: whatever is seen and touched opens, also when the finger is not still. */
@RunWith(RobolectricTestRunner::class)
@GraphicsMode(GraphicsMode.Mode.NATIVE)
@Config(sdk = [36], qualifiers = "de-w360dp-h792dp-480dpi", application = DemoApp::class)
class RadialTest {
    @get:Rule val compose = createComposeRule()

    private val modules = navigation()
    private var current by mutableStateOf<String?>(null)
    private val opened = mutableListOf<String>()

    @Before
    fun show() {
        DemoApp.demo = demoCore(Stage.Fresh)
        compose.setContent { LaFamiliaTheme { Radial(modules, current, onOpen = { opened += it }) } }
    }

    /** A place on a circle around the dial's middle: at [degrees], clockwise from the top. */
    private fun TouchInjectionScope.on(radius: Int, degrees: Float): Offset {
        val angle = Math.toRadians(degrees - 90.0)
        val middle = Offset(width / 2f, height - 284.dp.toPx())
        return middle + Offset(cos(angle).toFloat(), sin(angle).toFloat()) * radius.dp.toPx()
    }

    /** A module on the dial with nothing chosen, which begins at the current one. */
    private fun TouchInjectionScope.module(index: Int, top: Int = 0) = on(128, (index - top) * 360f / modules.size)
    private fun TouchInjectionScope.section(index: Int, count: Int) = on(140, index * 360f / count)

    private fun touch(what: TouchInjectionScope.() -> Unit) {
        compose.onRoot().performTouchInput(what)
        compose.waitForIdle()
    }

    private fun openMenu() {
        compose.onNodeWithContentDescription("Menü").performTouchInput { click() }
        compose.waitForIdle()
    }

    private fun opens(expected: String, what: TouchInjectionScope.() -> Unit) {
        opened.clear()
        touch(what)
        assertEquals(listOf(expected), opened)
        compose.onNodeWithContentDescription("Menü").assertExists()
    }

    private val inventory = modules.indexOfFirst { it.id == "inventory" }
    private val scan = modules[inventory].sections.indexOf("inventory_scan")
    private val count = modules[inventory].sections.size

    private fun openInventory() {
        openMenu()
        touch { click(module(inventory)) }
    }

    @Test
    fun everySectionOpensWithThreeTouches() {
        modules.forEachIndexed { index, module ->
            module.sections.forEachIndexed { at, section ->
                openMenu()
                touch { click(module(index)) }
                opens(section) { click(section(at, module.sections.size)) }
            }
        }
    }

    @Test
    fun theDialBeginsAtTheModuleThatIsOpen() {
        current = "inventory_scan"
        compose.waitForIdle()
        openMenu()
        touch { click(module(inventory, top = inventory)) }
        opens("inventory_places") { click(section(0, count)) }
    }

    @Test
    fun aFingerThatSlipsALittleStillTouches() {
        openInventory()
        opens("inventory_scan") {
            val from = section(scan, count)
            down(from)
            for (step in 1..4) moveTo(from + Offset(3.5.dp.toPx() * step, 0f), delayMillis = 16)
            up()
        }
    }

    @Test
    fun aNameOpensLikeItsIcon() {
        openInventory()
        opens("inventory_scan") { click(section(scan, count) + Offset(0f, 27.dp.toPx() + 13.dp.toPx())) }
    }

    @Test
    fun aNearMissClosesNothing() {
        openInventory()
        touch { click(on(104, 180f)) }
        assertEquals(emptyList<String>(), opened)
        opens("inventory_scan") { click(section(scan, count)) }
    }

    /** The ring turned by a finger brings the next module and its sections. */
    @Test
    fun turningTheRingChangesTheModule() {
        openInventory()
        touch {
            // A little more than half the way to the next one: it settles there.
            down(on(68, 28f))
            for (degrees in 24 downTo 0 step 4) moveTo(on(68, degrees.toFloat()), delayMillis = 40)
            advanceEventTime(200)
            up()
        }
        val next = modules[(inventory + 1) % modules.size]
        opens(next.sections[1]) { click(section(1, next.sections.size)) }
    }

    /** One go: down on the orb, over a module, on to a section, up. */
    @Test
    fun aFingerSlidesFromTheOrbToASection() {
        opened.clear()
        compose.onRoot().performTouchInput {
            down(Offset(width - 46.dp.toPx(), height - 46.dp.toPx()))
            moveBy(Offset(-20.dp.toPx(), -20.dp.toPx()), delayMillis = 50)
            moveTo(module(inventory), delayMillis = 100)
        }
        compose.mainClock.advanceTimeBy(600)
        compose.waitForIdle()
        opens("inventory_scan") {
            moveTo(section(scan, count), delayMillis = 200)
            up()
        }
    }

    @Test
    fun theDialBecomesThePageAndThePageTheDial() {
        openMenu()
        compose.onNodeWithText("Als Seite").performClick()
        compose.waitForIdle()
        compose.onNodeWithText("Alle Bereiche").assertIsDisplayed()
        compose.onNodeWithContentDescription("Als Ring").performClick()
        compose.waitForIdle()
        compose.onNodeWithText("Alle Bereiche").assertDoesNotExist()
        compose.onNodeWithText("Als Seite").performClick()
        opened.clear()
        compose.onNodeWithText("Wird knapp").performScrollTo().performClick()
        compose.waitForIdle()
        assertEquals(listOf("inventory_low_stock"), opened)
    }

    @Test
    fun aLongPressOpensThePage() {
        compose.onNodeWithContentDescription("Menü").performTouchInput { longClick() }
        compose.waitForIdle()
        compose.onNodeWithText("Alle Bereiche").assertIsDisplayed()
    }

    @Test
    fun whoeverPrefersThePageGetsItAtOnce() {
        MenuChoice.set(ApplicationProvider.getApplicationContext(), true)
        openMenu()
        compose.onNodeWithText("Alle Bereiche").assertIsDisplayed()
    }

    @After
    fun forget() = MenuChoice.set(ApplicationProvider.getApplicationContext(), false)
}
