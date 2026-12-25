package io.generalpawz.lafamilia

import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.test.TouchInjectionScope
import androidx.compose.ui.test.click
import androidx.compose.ui.test.junit4.createComposeRule
import androidx.compose.ui.test.longClick
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.onRoot
import androidx.compose.ui.test.performTouchInput
import androidx.compose.ui.unit.dp
import io.generalpawz.lafamilia.core.navigation
import io.generalpawz.lafamilia.ui.Radial
import io.generalpawz.lafamilia.ui.kit.LaFamiliaTheme
import kotlin.math.cos
import kotlin.math.sin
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

    /** A place on a ring: [steps] items from the middle, clockwise. */
    private fun TouchInjectionScope.on(radius: Int, step: Int, steps: Int): Offset {
        val angle = Math.toRadians(225.0 + steps * step)
        val orb = Offset(width - 46.dp.toPx(), height - 46.dp.toPx())
        return orb + Offset(cos(angle).toFloat(), sin(angle).toFloat()) * radius.dp.toPx()
    }

    private fun TouchInjectionScope.module(steps: Int) = on(108, 30, steps)
    private fun TouchInjectionScope.section(steps: Int) = on(192, 18, steps)

    /** Opens the menu with the sections of a module around it. */
    private fun around(module: Int) {
        current = modules[module].sections.first()
        compose.waitForIdle()
        compose.onNodeWithContentDescription("Menü").performTouchInput { click() }
        compose.waitForIdle()
        compose.onRoot().performTouchInput { click(module(0)) }
        compose.waitForIdle()
    }

    private fun opens(expected: String, touch: TouchInjectionScope.() -> Unit) {
        opened.clear()
        compose.onRoot().performTouchInput(touch)
        compose.waitForIdle()
        assertEquals(listOf(expected), opened)
    }

    @Test
    fun everySectionOpensWhenItsIconIsTouched() {
        modules.forEachIndexed { index, module ->
            val middle = (module.sections.size - 1) / 2
            module.sections.forEachIndexed { at, section ->
                around(index)
                opens(section) { click(section(at - middle)) }
            }
        }
    }

    @Test
    fun aFingerThatSlipsALittleStillTouches() {
        around(5)
        opens("inventory_scan") {
            val from = section(0)
            down(from)
            for (step in 1..4) moveTo(from + Offset(3.5.dp.toPx() * step, 0f), delayMillis = 16)
            up()
        }
    }

    @Test
    fun theNameBesideTheMiddleOpensIt() {
        around(5)
        opens("inventory_scan") { click(positionOf("Scannen")) }
    }

    @Test
    fun everyNameOpensWhatItSays() {
        for ((name, section) in listOf("Nach Ort" to "inventory_places", "Scannen" to "inventory_scan", "Läuft ab" to "inventory_expiring")) {
            current = "inventory_places"
            compose.waitForIdle()
            compose.onNodeWithContentDescription("Menü").performTouchInput { longClick() }
            compose.waitForIdle()
            compose.onRoot().performTouchInput { click(module(0)) }
            compose.waitForIdle()
            opens(section) { click(positionOf(name)) }
        }
    }

    @Test
    fun aTouchBetweenTheIconsOfARingKeepsItOpen() {
        around(5)
        compose.onRoot().performTouchInput { click(on(218, 9, 1)) }
        compose.waitForIdle()
        assertEquals(emptyList<String>(), opened)
        opens("inventory_scan") { click(section(0)) }
    }

    private fun positionOf(text: String): Offset = compose.onNodeWithText(text).fetchSemanticsNode().boundsInRoot.center
}
