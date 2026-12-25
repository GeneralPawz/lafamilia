package io.generalpawz.lafamilia

import android.appwidget.AppWidgetHost
import android.appwidget.AppWidgetHostView
import android.appwidget.AppWidgetManager
import android.content.ComponentName
import android.graphics.Paint
import android.graphics.Rect
import android.os.SystemClock
import android.view.Gravity
import android.view.View
import android.view.ViewGroup
import android.widget.AbsListView
import android.widget.FrameLayout
import android.widget.TextView
import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.runner.lifecycle.ActivityLifecycleMonitorRegistry
import androidx.test.runner.lifecycle.Stage
import androidx.test.uiautomator.By
import io.generalpawz.lafamilia.platform.ShoppingReceiver
import io.generalpawz.lafamilia.platform.TodayReceiver
import io.generalpawz.lafamilia.platform.TodayWidget
import java.time.LocalDate
import java.time.format.DateTimeFormatter
import java.util.Locale
import org.junit.After
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith

/**
 * The home screen widgets that show the family's day and its shopping list,
 * hosted as a launcher does: at the smallest size they declare and a common
 * one, in light and dark, and with the font as large as people set it. Their
 * pictures are for a person to look at; what is tested is that the title is
 * there and no text reaches beyond the widget's frame.
 */
@RunWith(AndroidJUnit4::class)
class WidgetTest : Phone() {
    private val manager get() = AppWidgetManager.getInstance(context)

    @After
    fun back() {
        shell("cmd uimode night no")
        shell("settings put system font_scale 1.0")
        device.pressHome()
    }

    @Test
    fun a_theDayWidgetKeepsItsWords() = everywhere(TodayReceiver::class.java, "today") { TodayWidget.dayTitle(LocalDate.now(), it >= TodayWidget.WIDE) }

    @Test
    fun b_theShoppingWidgetKeepsItsWords() = everywhere(ShoppingReceiver::class.java, "shopping") { "Einkauf" }

    private fun everywhere(receiver: Class<*>, name: String, titleAt: (Int) -> String) {
        val trouble = mutableListOf<String>()
        for ((look, night, scale) in listOf(Triple("light", false, 1.0), Triple("dark", true, 1.0), Triple("light-large", false, 1.3), Triple("dark-large", true, 1.3))) {
            shell("cmd uimode night ${if (night) "yes" else "no"}")
            shell("settings put system font_scale $scale")
            open()
            see(By.desc("Menü"))
            host(receiver) { size ->
                // As a launcher does when the widget is given so many cells: the least it declares it can be shrunk to, and four by three.
                for ((label, width, height) in listOf(Triple("smallest", size.smallest.first, size.smallest.second), Triple("common", 300, 200))) {
                    size(width, height)
                    val title = titleAt(width)
                    // The words alone: the page behind the widget has "$title Dezember 2026" in it.
                    see(By.text(title), 30_000)
                    SystemClock.sleep(1_000)
                    shot("w-$name-$look-$label")
                    val seen = size.inspect()
                    android.util.Log.i("LaFamiliaDevice", "$name $look $label: shortened ${seen.shortened}")
                    val where = "$look, $label (${width}x$height dp)"
                    assertTrue("$where: no title was looked at", title in seen.all)
                    // The day's name is another one every day: the longest has to fit as well.
                    if (receiver == TodayReceiver::class.java) seen.free[title]?.let { free ->
                        for (language in listOf(Locale.GERMAN, Locale.ENGLISH)) for (day in 20L..31L) {
                            val other = LocalDate.of(2026, 12, day.toInt()).format(DateTimeFormatter.ofPattern(if (width >= TodayWidget.WIDE) "EEEE, d." else "EEE, d.", language))
                            if (free.paint.measureText(other) > free.width) trouble += "$where: “$other” would not fit"
                        }
                    }
                    seen.clipped.forEach { trouble += "$where: “$it” is clipped by the widget's frame" }
                    // A title that ends in an ellipsis is cut; a row's may be, when the family names things long.
                    if (title in seen.shortened) trouble += "$where: the title “$title” is cut off"
                }
            }
        }
        assertTrue("$name widget: words reach beyond its frame:\n${trouble.joinToString("\n")}", trouble.isEmpty())
    }

    /** What a hosted widget's texts look like: those ended in an ellipsis and those a frame cuts. */
    private class Seen(val shortened: List<String>, val clipped: List<String>, val all: Set<String>, val free: Map<String, Free>)

    /** The width a text has, and what it is drawn with. */
    private class Free(val width: Int, val paint: Paint)

    private class Sizer(val smallest: Pair<Int, Int>, val set: (Int, Int) -> Unit, val inspect: () -> Seen) {
        operator fun invoke(width: Int, height: Int) = set(width, height)
    }

    /** The widget in a box of the app's window, until [body] is done. */
    private fun host(receiver: Class<*>, body: (Sizer) -> Unit) {
        shell("appwidget grantbind --package ${context.packageName} --user 0")
        lateinit var host: AppWidgetHost
        lateinit var view: AppWidgetHostView
        var id = 0
        instrumentation.runOnMainSync {
            host = AppWidgetHost(context, 8)
            id = host.allocateAppWidgetId()
        }
        assertTrue("the widget may not be bound", manager.bindAppWidgetIdIfAllowed(id, ComponentName(context, receiver)))
        instrumentation.runOnMainSync {
            val activity = ActivityLifecycleMonitorRegistry.getInstance().getActivitiesInStage(Stage.RESUMED).first()
            host.startListening()
            view = host.createView(activity, id, manager.getAppWidgetInfo(id))
            val box = FrameLayout(activity).apply { setBackgroundColor(0xff5577aa.toInt()) }
            box.addView(view)
            activity.addContentView(box, FrameLayout.LayoutParams(FrameLayout.LayoutParams.MATCH_PARENT, FrameLayout.LayoutParams.MATCH_PARENT))
        }
        val least = manager.getAppWidgetInfo(id).let { (it.minResizeWidth / context.resources.displayMetrics.density).toInt() to (it.minResizeHeight / context.resources.displayMetrics.density).toInt() }
        val sizer = Sizer(
            least,
            { width, height ->
                instrumentation.runOnMainSync {
                    val dp = context.resources.displayMetrics.density
                    view.updateAppWidgetSize(null, width, height, width, height)
                    view.layoutParams = FrameLayout.LayoutParams((width * dp).toInt(), (height * dp).toInt(), Gravity.CENTER)
                }
            },
            {
                lateinit var seen: Seen
                instrumentation.runOnMainSync { seen = inspect(view) }
                seen
            },
        )
        try {
            body(sizer)
        } finally {
            instrumentation.runOnMainSync { host.deleteHost() }
        }
    }

    /** The texts of the views under [root]: as the layout shows them, and cut by a frame. Rows of a list slide out of its frame by design. */
    private fun inspect(root: View): Seen {
        val shortened = mutableListOf<String>()
        val clipped = mutableListOf<String>()
        val free = mutableMapOf<String, Free>()
        fun walk(view: View, inList: Boolean) {
            if (view is TextView && view.layout != null && view.isShown) {
                val layout = view.layout
                free[view.text.toString()] = Free(view.width - view.paddingLeft - view.paddingRight, view.paint)
                if ((0 until layout.lineCount).any { layout.getEllipsisCount(it) > 0 }) shortened += view.text.toString()
                val visible = Rect()
                val showing = view.getGlobalVisibleRect(visible)
                if (!inList && (!showing || visible.width() < view.width - 2 || visible.height() < view.height - 2)) clipped += layout.text.toString()
            }
            if (view is ViewGroup) for (i in 0 until view.childCount) walk(view.getChildAt(i), inList || view is AbsListView)
        }
        walk(root, false)
        return Seen(shortened, clipped, free.keys, free)
    }
}
