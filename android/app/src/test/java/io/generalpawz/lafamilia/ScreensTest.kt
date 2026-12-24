package io.generalpawz.lafamilia

import androidx.compose.ui.test.ExperimentalTestApi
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
@Config(sdk = [35], qualifiers = PHONE, application = DemoApp::class)
class ScreensTest {
    @get:Rule
    val compose = createEmptyComposeRule()

    private fun shot(name: String, stage: Stage = Stage.Full, night: Boolean = false, act: () -> Unit = {}) {
        assumeTrue(name.contains(System.getProperty("lafamilia.only").orEmpty()))
        if (night) RuntimeEnvironment.setQualifiers("+night")
        DemoApp.demo = demoCore(stage)
        ActivityScenario.launch(MainActivity::class.java).use {
            compose.waitForIdle()
            act()
            compose.waitForIdle()
            captureScreenRoboImage(File(System.getProperty("lafamilia.shots")!!, "$name.png").path)
        }
    }

    /** Waits until a text is on screen: what the core answers comes from another thread. */
    private fun see(text: String) =
        compose.waitUntilAtLeastOneExists(hasText(text, substring = true), timeoutMillis = 10_000)

    private fun tap(text: String) {
        see(text)
        compose.onAllNodesWithText(text, substring = true)[0].performClick()
    }

    @Test fun connect() = shot("connect", Stage.Fresh)
    @Test fun signIn() = shot("sign-in", Stage.SignedOut) { see("Familien-Login") }
    @Test fun noHousehold() = shot("no-household", Stage.NoHousehold) { see("Haushalt") }
    @Test fun today() = shot("today") { see("Ada") }
    @Test fun todayNight() = shot("today-night", night = true) { see("Ada") }
    @Test fun inbox() = shot("inbox") { tap("Eingang") }
    @Test fun radial() = shot("radial-names") {
        see("Ada")
        compose.onNodeWithContentDescription("Menü").performTouchInput { longClick() }
    }
}
