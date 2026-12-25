package io.generalpawz.lafamilia

import android.content.Intent
import android.graphics.Bitmap
import android.graphics.BitmapFactory
import android.graphics.Color
import android.graphics.Point
import android.graphics.Rect
import android.os.SystemClock
import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.platform.app.InstrumentationRegistry
import androidx.test.uiautomator.By
import androidx.test.uiautomator.BySelector
import androidx.test.uiautomator.UiDevice
import androidx.test.uiautomator.UiObject2
import androidx.test.uiautomator.StaleObjectException
import androidx.test.uiautomator.Until
import io.generalpawz.lafamilia.core.Core
import io.generalpawz.lafamilia.core.OpeningType
import io.generalpawz.lafamilia.core.RoomInfo
import kotlin.math.abs
import kotlin.math.roundToInt
import org.junit.After
import org.junit.AfterClass
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.BeforeClass
import org.junit.FixMethodOrder
import org.junit.Test
import org.junit.runner.RunWith
import org.junit.runners.MethodSorters

/**
 * A flat drawn on the phone with a finger and nothing else, on a storey that
 * the demo family has not used: the rooms from the sheet and its presets, a
 * room dragged to its neighbour, a wall and a corner pulled, a door, a
 * window and a bed, and then a thing put into the bed, searched for and seen
 * in the 3D view. What was drawn is read back from the core; the pictures are
 * for a person to look at.
 *
 * The tests build on each other, in the order of their names, on a family of
 * their own: the other tests of the device keep the one they have.
 */
@RunWith(AndroidJUnit4::class)
@FixMethodOrder(MethodSorters.NAME_ASCENDING)
class PlanTest {
    private val instrumentation = InstrumentationRegistry.getInstrumentation()
    private val device = UiDevice.getInstance(instrumentation)
    private val context get() = instrumentation.targetContext
    private val core get() = DemoApp.demo
    private val density get() = context.resources.displayMetrics.density

    private fun shell(command: String): String = device.executeShellCommand(command)

    @Before
    fun setUp() {
        shell("mkdir -p $SHOTS")
        shell("cmd locale set-app-locales ${context.packageName} --locales de-DE")
        if (!device.isScreenOn) device.wakeUp()
        shell("wm dismiss-keyguard")
        device.setOrientationNatural()
    }

    @After
    fun leave() {
        device.pressHome()
    }

    private fun shot(name: String) {
        shell("screencap -p $SHOTS/$name.png")
    }

    private fun picture(name: String): Bitmap {
        shot(name)
        val bytes = instrumentation.uiAutomation.executeShellCommand("cat $SHOTS/$name.png")
            .let { android.os.ParcelFileDescriptor.AutoCloseInputStream(it).use { stream -> stream.readBytes() } }
        return BitmapFactory.decodeByteArray(bytes, 0, bytes.size)
    }

    private fun open(route: String) {
        context.startActivity(
            Intent(context, MainActivity::class.java).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK or Intent.FLAG_ACTIVITY_CLEAR_TASK)
                .putExtra(MainActivity.ROUTE, route),
        )
        assertTrue("the app did not come", device.wait(Until.hasObject(By.pkg(context.packageName).depth(0)), 20_000))
    }

    private fun see(what: BySelector, millis: Long = 15_000): UiObject2 {
        val found = device.wait(Until.findObject(what), millis)
        if (found == null) shot("missing-${System.currentTimeMillis() % 100_000}")
        assertNotNull("not on screen: $what", found)
        return found!!
    }

    private fun text(part: String) = By.textContains(part)

    /** Does what touches a node that was found: the screen may change between finding it and touching it. */
    private fun <T> steady(what: String, block: () -> T): T {
        var last: Exception? = null
        repeat(6) {
            try {
                return block()
            } catch (stale: StaleObjectException) {
                last = stale
                SystemClock.sleep(300)
            }
        }
        throw AssertionError("could not $what", last)
    }

    private fun press(what: BySelector) = steady("press $what") { see(what).click() }

    private fun note(line: String) = shell("log -t LaFamiliaPlan $line")

    /** Waits for what the app does after a touch, which it tells the core in its own time. */
    private fun until(why: String, millis: Long = 12_000, what: () -> Boolean) {
        val end = SystemClock.uptimeMillis() + millis
        while (!what()) {
            if (SystemClock.uptimeMillis() > end) {
                shot("late-${System.currentTimeMillis() % 100_000}")
                throw AssertionError("did not happen: $why")
            }
            SystemClock.sleep(200)
        }
    }

    /** The one that sits lowest on the screen: the button of a sheet, not what lies behind it. */
    private fun lowest(what: BySelector): UiObject2 {
        until("on screen: $what") { device.hasObject(what) }
        return device.findObjects(what).maxByOrNull { it.visibleCenter.y }!!
    }

    private fun hideKeyboard() {
        if (shell("dumpsys input_method").contains("mInputShown=true")) device.pressBack()
        SystemClock.sleep(400)
    }

    // --- the plan, as the core has it --------------------------------------------

    private fun rooms(): List<RoomInfo> = core.homePlan(SPACE).rooms.filter { it.level == STOREY }

    private fun room(name: String): RoomInfo = rooms().first { it.name == name }

    private fun RoomInfo.left() = outline.minOf { it.x }
    private fun RoomInfo.top() = outline.minOf { it.y }
    private fun RoomInfo.right() = outline.maxOf { it.x }
    private fun RoomInfo.bottom() = outline.maxOf { it.y }

    /** Where the plan's centimetres are on the screen, read from where the app draws a room. */
    private class Frame(val scale: Double, val originX: Double, val originY: Double) {
        fun x(cm: Int) = (originX + cm * scale).roundToInt()
        fun y(cm: Int) = (originY + cm * scale).roundToInt()
        fun cm(pixels: Int) = pixels / scale
    }

    private fun frame(name: String): Frame {
        val room = room(name)
        // The plan is fitted to the screen after it has come: where it rests is what counts.
        var bounds = see(By.descStartsWith("$name, ")).visibleBounds
        do {
            val before = bounds
            SystemClock.sleep(700)
            bounds = see(By.descStartsWith("$name, ")).visibleBounds
        } while (bounds != before)
        val scale = bounds.width().toDouble() / (room.right() - room.left())
        return Frame(scale, bounds.left - room.left() * scale, bounds.top - room.top() * scale)
    }

    // --- touching ---------------------------------------------------------------------

    private fun openPlan() {
        open("home_plan")
        see(text("Erdgeschoss"))
        press(By.desc("Eine Etage höher"))
        see(text("1. Obergeschoss"))
        SystemClock.sleep(800)
    }

    /** A tap in the middle of a room's floor, where nothing else lies; the bar below then says the room's name. */
    private fun select(name: String) {
        val room = room(name)
        val frame = frame(name)
        device.click(frame.x(room.middle.x), frame.y(room.middle.y))
        until("$name is chosen") { device.hasObject(By.text(name)) }
    }

    private fun tapPlan(frame: Frame, x: Int, y: Int) = device.click(frame.x(x), frame.y(y))

    private fun type(field: Int, value: String) {
        until("a field to write in") { device.findObjects(By.clazz("android.widget.EditText")).size > field }
        device.findObjects(By.clazz("android.widget.EditText"))[field].text = value
    }

    /** The tile of a preset, not the name that was written in the field above it. */
    private fun tile(label: String): UiObject2? =
        device.findObjects(By.textStartsWith(label)).firstOrNull { it.className != "android.widget.EditText" }

    /** A preset tile of the sheet, which scrolls sideways. */
    private fun preset(label: String) {
        val y = see(By.textStartsWith("Mittel")).visibleCenter.y
        var tries = 0
        while (tile(label) == null && tries++ < 5) {
            device.swipe(device.displayWidth * 4 / 5, y, device.displayWidth / 5, y, 12)
            SystemClock.sleep(400)
        }
        val found = tile(label)
        assertNotNull("no tile for $label", found)
        found!!.click()
    }

    /**
     * A finger that goes from one point to another in a third of a second, as a
     * thumb does, and rests there before it lets go: the app counts what it
     * has seen up to the lifting, which is not always the last step of a swipe.
     */
    private fun drag(from: Point, to: Point) {
        val path = ArrayList<Point>()
        for (i in 0..20) path += Point(from.x + (to.x - from.x) * i / 20, from.y + (to.y - from.y) * i / 20)
        repeat(30) { path += to }
        device.swipe(path.toTypedArray(), 3)
        SystemClock.sleep(500)
    }

    private fun addRoom(name: String, preset: String, first: Boolean) {
        if (first) press(text("Raum hinzufügen")) else press(By.desc("Neu"))
        type(0, name)
        hideKeyboard()
        preset(preset)
        shot("p1-sheet-${name.lowercase()}")
        steady("save the room") { lowest(By.text("Raum hinzufügen")).click() }
        until("$name is in the core") { rooms().any { it.name == name } }
        see(By.descStartsWith("$name, "))
        SystemClock.sleep(500)
    }

    /** A thumb must reach every handle of the chosen room: whole, and away from the round menu and the buttons. */
    private fun assertReachable(corners: Int, buttons: List<String>) {
        val least = (48 * density).roundToInt() - 2
        val orb = see(By.desc("Menü")).visibleBounds
        val under = buttons.map { see(By.text(it)).visibleBounds }
        for (i in 1..corners) {
            val bounds = see(By.desc("Ecke $i")).visibleBounds
            assertTrue("corner $i is given ${bounds.width()} × ${bounds.height()} px, less than 48 dp, or cut off", bounds.width() >= least && bounds.height() >= least)
            val (x, y) = bounds.centerX() to bounds.centerY()
            assertFalse("corner $i lies under the round menu", orb.contains(x, y))
            for (button in under) assertFalse("corner $i lies under a button of the chosen room", Rect(button).apply { inset(-8, -8) }.contains(x, y))
        }
    }

    // --- the drawing ------------------------------------------------------------------

    @Test
    fun p1_roomsFromTheSheetAndItsPresets() {
        openPlan()
        see(text("Noch kein Grundriss"))
        shot("p1-empty-storey")
        assertTrue("the storey is not empty", rooms().isEmpty())

        addRoom("Wohnen", "Groß", first = true)
        addRoom("Bad", "Klein", first = false)
        addRoom("Flur", "Flur", first = false)
        addRoom("Schlafen", "L-Form", first = false)
        shot("p1-four-rooms")

        // What the core has: each room next to the one before, at the size of its preset.
        val all = rooms().sortedBy { it.left() }
        assertEquals(listOf("Wohnen", "Bad", "Flur", "Schlafen"), all.map { it.name })
        val sizes = listOf(550 to 450, 300 to 250, 150 to 400, 500 to 450)
        var next = 0
        for ((room, size) in all.zip(sizes)) {
            assertEquals("${room.name} starts where the one before ends", next, room.left())
            assertEquals(0, room.top())
            assertEquals(size.first, room.right() - room.left())
            assertEquals(size.second, room.bottom() - room.top())
            next = room.right()
        }
        // The core rounds areas to a hundredth of a square metre.
        for ((room, area) in all.zip(listOf(24.75, 7.5, 6.0, 16.875))) assertEquals(room.name, area, room.area, 0.01)
        assertEquals("the L has six corners", 6, all.last().outline.size)
        // The room that was made last is the one that is chosen, ready to be pulled into shape.
        assertTrue("the new room is not the chosen one", device.hasObject(By.text("Schlafen")))
        assertFalse(device.hasObject(By.text("Wohnen")))
    }

    @Test
    fun p2_aRoomDraggedNearItsNeighbourSnapsOntoIt() {
        openPlan()
        select("Wohnen")
        shot("p2-wohnen-chosen")
        val wohnen = room("Wohnen")
        val bad = room("Bad")
        val frame = frame("Wohnen")
        // Wohnen's top right corner is to land on the bottom left corner of Bad, below it.
        // The finger is 12 cm and 9 cm off, as a finger is.
        val by = (bad.left() - wohnen.right() + 12) to (bad.bottom() - wohnen.top() - 9)
        val from = Point(frame.x(wohnen.middle.x), frame.y(wohnen.middle.y))
        note("p2 scale ${frame.scale} from $from by $by cm")
        drag(from, Point(from.x + (by.first * frame.scale).roundToInt(), from.y + (by.second * frame.scale).roundToInt()))
        until("Wohnen has moved") { room("Wohnen").top() > 0 }
        val moved = room("Wohnen")
        assertEquals("Wohnen did not snap onto the corner of Bad: ${moved.outline}", 0, moved.left())
        assertEquals(bad.bottom(), moved.top())
        assertEquals("the corner is on the corner", bad.left(), moved.right())
        assertEquals(wohnen.right() - wohnen.left(), moved.right() - moved.left())
        assertEquals(wohnen.bottom() - wohnen.top(), moved.bottom() - moved.top())
        assertEquals(wohnen.area, moved.area, 0.01)
        SystemClock.sleep(600)
        shot("p2-wohnen-snapped")
    }

    @Test
    fun p3_aWallAndACornerPulledChangeTheSize() {
        openPlan()
        // Flur is narrower on this plan than a thumb reaches to both sides: a touch in its middle is Flur all the same.
        val flur = room("Flur")
        // (Android widens so narrow a node to a thumb's width, so the scale is measured on a large room.)
        frame("Wohnen").let { note("Flur at scale ${it.scale}, touched at ${it.x((flur.left() + flur.right()) / 2)} ${it.y(flur.bottom() - 60)}"); device.click(it.x((flur.left() + flur.right()) / 2), it.y(flur.bottom() - 60)) }
        see(By.text("Möbel"))
        see(By.text("Flur"))
        // A wall: the right wall of Wohnen, a metre outwards.
        select("Wohnen")
        assertReachable(corners = 4, buttons = listOf("Möbel", "Eigenschaften", "Inhalt"))
        val before = room("Wohnen")
        val frame = frame("Wohnen")
        val wall = Point(frame.x(before.right()), frame.y((before.top() + before.bottom()) / 2))
        note("p3 wall scale ${frame.scale} at $wall")
        drag(wall, Point(wall.x + (107 * frame.scale).roundToInt(), wall.y))
        until("the wall has moved") { room("Wohnen").right() > before.right() }
        val wider = room("Wohnen")
        shot("p3-wall-pulled")
        assertTrue("the wall came to rest at ${wider.right()}, not about a metre further", wider.right() in before.right() + 90..before.right() + 120)
        assertEquals("the walls rest on the grid", 0, wider.right() % 5)
        assertEquals(before.bottom(), wider.bottom())
        assertEquals(before.left(), wider.left())
        assertEquals((wider.right() - wider.left()) * (wider.bottom() - wider.top()) / 10_000.0, wider.area, 0.01)
        assertTrue(wider.area > before.area)

        // A corner: the bottom right one of Wohnen, taken hold of 23 dp above it, a thumb's breadth, and pulled down.
        val frameNow = frame("Wohnen")
        val corner = see(By.desc("Ecke 3")).visibleBounds
        val grip = Point(corner.centerX(), corner.centerY() - (23 * density).roundToInt())
        shot("p3-corner-handle")
        drag(grip, Point(grip.x, grip.y + (131 * frameNow.scale).roundToInt()))
        until("the corner has moved") { room("Wohnen").bottom() > wider.bottom() }
        val longer = room("Wohnen")
        shot("p3-corner-pulled")
        assertTrue("the corner came to rest at ${longer.bottom()}, not about 130 cm further", longer.bottom() in wider.bottom() + 110..wider.bottom() + 150)
        // One corner of a rectangle pulled makes a quadrilateral, which is what the polygon of a room is for:
        // that corner went down, and the other three stayed where they were.
        assertEquals(wider.outline.size, longer.outline.size)
        for (i in wider.outline.indices) {
            if (i != 2) assertEquals("corner ${i + 1} stayed", wider.outline[i], longer.outline[i])
        }
        assertEquals("the corner went down and nowhere else", wider.outline[2].x, longer.outline[2].x)
        assertEquals(shoelace(longer) / 20_000.0, longer.area, 0.01)
        assertTrue(longer.area > wider.area)
    }

    /** Twice the floor's area in square centimetres. */
    private fun shoelace(room: RoomInfo): Long {
        var sum = 0L
        for (i in room.outline.indices) {
            val (a, b) = room.outline[i] to room.outline[(i + 1) % room.outline.size]
            sum += a.x.toLong() * b.y - b.x.toLong() * a.y
        }
        return abs(sum)
    }

    @Test
    fun p4_aDoorAWindowAndABedThatTurnsAndMoves() {
        openPlan()
        val wohnen = room("Wohnen")
        select("Wohnen")
        val frame = frame("Wohnen")

        // A door in the top wall, a window in the bottom one.
        tapPlan(frame, 320, wohnen.top())
        press(By.text("Tür"))
        until("a door in Wohnen") { room("Wohnen").openings.any { it.kind == OpeningType.DOOR } }
        val door = room("Wohnen").openings.single()
        assertEquals(0u, door.wall)
        assertEquals(90, door.width)
        assertTrue("the door is not where it was touched: ${door.at}", abs(door.at - 320) <= 15)
        shot("p4-door")

        tapPlan(frame, 300, wohnen.bottom())
        press(By.text("Fenster"))
        until("a window in Wohnen") { room("Wohnen").openings.any { it.kind == OpeningType.WINDOW } }
        val window = room("Wohnen").openings.first { it.kind == OpeningType.WINDOW }
        assertEquals(2u, window.wall)
        assertEquals(120, window.width)
        press(By.text("Breiter"))
        until("the window is wider") { room("Wohnen").openings.first { it.kind == OpeningType.WINDOW }.width == 130 }
        SystemClock.sleep(1_500)
        shot("p4-window")

        // A bed, which comes to the middle of the room, turns by 45 degrees a tap, and is dragged.
        device.click(frame.x(200), frame.y(wohnen.top() + 225))
        press(By.text("Möbel"))
        press(By.textStartsWith("Doppelbett"))
        until("a bed in Wohnen") { room("Wohnen").furniture.size == 1 }
        val bed = room("Wohnen").furniture.single()
        assertEquals("bed", bed.shape)
        assertEquals(160 to 200, bed.width to bed.depth)
        assertEquals(wohnen.middle.x to wohnen.middle.y, bed.x to bed.y)
        assertEquals(0, bed.turn)
        for (turned in listOf(45, 90)) {
            press(By.text("Drehen"))
            until("the bed is turned to $turned") { room("Wohnen").furniture.single().turn == turned }
        }
        SystemClock.sleep(1_500)
        shot("p4-bed-turned")
        val centre = see(By.desc("Doppelbett")).visibleCenter
        drag(Point(centre.x, centre.y), Point(centre.x + (90 * frame.scale).roundToInt(), centre.y + (60 * frame.scale).roundToInt()))
        until("the bed has moved") { room("Wohnen").furniture.single().x != bed.x }
        val moved = room("Wohnen").furniture.single()
        assertTrue("the bed moved by ${moved.x - bed.x} cm, not 90", abs(moved.x - bed.x - 90) <= 4)
        assertTrue("the bed moved by ${moved.y - bed.y} cm, not 60", abs(moved.y - bed.y - 60) <= 4)
        assertEquals(90, moved.turn)
        shot("p4-bed-moved")

        // Taking back: the door is deleted, and the bar that says so brings it back.
        val doorSpot = room("Wohnen").openings.first { it.kind == OpeningType.DOOR }
        tapPlan(frame, doorSpot.at, wohnen.top())
        press(By.text("Löschen"))
        until("the door is gone") { room("Wohnen").openings.none { it.kind == OpeningType.DOOR } }
        SystemClock.sleep(1_500)
        shot("p4-door-deleted")
        press(By.text("Rückgängig"))
        until("the door is back") { room("Wohnen").openings.count { it.kind == OpeningType.DOOR } == 1 }
        assertEquals(doorSpot.id, room("Wohnen").openings.first { it.kind == OpeningType.DOOR }.id)
        assertEquals("the bed and the window stayed", 1 to 2, room("Wohnen").furniture.size to room("Wohnen").openings.size)
        see(By.descStartsWith("Tür"))
        SystemClock.sleep(1_500)
        shot("p4-door-back")
    }

    @Test
    fun p5_aThingInTheBedIsFoundAndMarkedIn3D() {
        // Into the bed, from the plan: choose it, and its contents.
        openPlan()
        // The bed lies over the middle of the room by now: the room is chosen by its empty corner.
        tapPlan(frame("Wohnen"), 250, room("Wohnen").top() + 150)
        until("Wohnen is chosen") { device.hasObject(By.text("Wohnen")) }
        press(By.desc("Doppelbett"))
        press(By.text("Inhalt"))
        see(text("Hier ist noch Platz"))
        shot("p5-bed-empty")
        press(By.text("Neuer Gegenstand"))
        type(0, THING)
        hideKeyboard()
        shot("p5-thing-sheet")
        steady("save") { lowest(By.text("Speichern")).click() }
        val bed = room("Wohnen").furniture.single()
        until("the thing is in the core") { core.findThings(SPACE, THING, today()).items.isNotEmpty() }
        val thing = core.findThings(SPACE, THING, today()).items.single()
        assertEquals("the thing is not in the bed", bed.id, thing.place)
        assertEquals("the thing is not on the new storey", STOREY, thing.level)
        see(text(THING))
        shot("p5-bed-with-thing")

        // The 3D view of the home without a mark first: nothing in it is the signal colour.
        open("home_view_3d")
        val plain = orange(drawn("p5-3d-plain"))

        // And the search: the word, the row, the way into the home.
        open("inventory_search")
        type(0, THING)
        hideKeyboard()
        until("a row for the thing") { device.findObjects(text(THING)).any { it.className != "android.widget.EditText" } }
        shot("p5-found")
        steady("open the row") { device.findObjects(text(THING)).first { it.className != "android.widget.EditText" }.click() }
        steady("show it in the home") { scrollTo("Im Zuhause zeigen").click() }
        see(By.text("Fertig"))
        see(text(THING))
        val view = drawn("p5-3d-marked")
        val marked = orange(view)
        note("signal colour: $plain pixels without a mark, $marked with it")
        assertTrue("the marker is not in the picture: $marked pixels of the signal colour", marked >= 300)
        assertTrue("the signal colour is there without a mark as well: $plain against $marked", plain * 20 <= marked)
        assertTrue("the view is black", black(view) < 0.02)
    }

    /** Brings a button of a sheet that is longer than the screen into view. */
    private fun scrollTo(label: String): UiObject2 {
        var tries = 0
        while (!device.hasObject(By.text(label)) && tries++ < 8) {
            device.swipe(device.displayWidth / 2, device.displayHeight * 3 / 4, device.displayWidth / 2, device.displayHeight / 3, 12)
            SystemClock.sleep(400)
        }
        return see(By.text(label))
    }

    /**
     * How many pixels of the 3D view's middle are the marker's orange, which the light turns to a clear
     * yellow-orange: the floors and the wood are as brown as they are dark.
     */
    /** A picture with a home in it: a slow phone shows the empty page for a while. */
    private fun drawn(name: String): Bitmap {
        val end = SystemClock.elapsedRealtime() + 60_000
        while (true) {
            SystemClock.sleep(3_000)
            val seen = picture(name)
            val ground = seen.getPixel(4, seen.height / 2)
            var other = 0
            var all = 0
            for (y in seen.height / 4 until seen.height * 3 / 4 step 9) for (x in 0 until seen.width step 9) {
                all++
                if (seen.getPixel(x, y) != ground) other++
            }
            if (other > all / 10) {
                // The last of a few pictures that are drawn one after the other.
                SystemClock.sleep(2_000)
                return picture(name)
            }
            assertTrue("no home is drawn in $name", SystemClock.elapsedRealtime() < end)
        }
    }

    private fun orange(picture: Bitmap): Int {
        var count = 0
        val hsv = FloatArray(3)
        for (y in picture.height * 12 / 100 until picture.height * 78 / 100 step 2) {
            for (x in 0 until picture.width step 2) {
                Color.colorToHSV(picture.getPixel(x, y), hsv)
                if (hsv[0] in 30f..55f && hsv[1] >= 0.9f && hsv[2] >= 0.72f) count++
            }
        }
        return count
    }

    private fun black(picture: Bitmap): Double {
        var dark = 0
        var all = 0
        for (x in picture.width / 8 until picture.width * 7 / 8 step 7) {
            for (y in picture.height / 5 until picture.height * 3 / 4 step 7) {
                all++
                if (Color.luminance(picture.getPixel(x, y)) < 0.021f) dark++
            }
        }
        return dark.toDouble() / all
    }

    companion object {
        private const val SHOTS = "/data/local/tmp/lafamilia-shots"

        /** The storey of the demo family that nobody has used. */
        private const val STOREY = 1
        private const val THING = "Taschenlampe"

        private var before: Core? = null

        @BeforeClass
        @JvmStatic
        fun aFamilyOfOurOwn() {
            before = DemoApp.demo
            DemoApp.demo = demoCore(Stage.Full)
        }

        @AfterClass
        @JvmStatic
        fun theFamilyOfTheOthers() {
            before?.let { DemoApp.demo = it }
        }
    }
}
