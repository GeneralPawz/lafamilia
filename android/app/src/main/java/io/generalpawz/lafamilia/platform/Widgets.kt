package io.generalpawz.lafamilia.platform

import android.content.Context
import android.content.Intent
import androidx.compose.runtime.Composable
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.unit.DpSize
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.glance.ColorFilter
import androidx.glance.GlanceId
import androidx.glance.GlanceModifier
import androidx.glance.Image
import androidx.glance.ImageProvider
import androidx.glance.LocalContext
import androidx.glance.LocalSize
import androidx.glance.action.ActionParameters
import androidx.glance.action.actionParametersOf
import androidx.glance.action.clickable
import androidx.glance.appwidget.GlanceAppWidget
import androidx.glance.appwidget.GlanceAppWidgetReceiver
import androidx.glance.appwidget.SizeMode
import androidx.glance.appwidget.action.ActionCallback
import androidx.glance.appwidget.action.actionRunCallback
import androidx.glance.appwidget.action.actionStartActivity
import androidx.glance.appwidget.cornerRadius
import androidx.glance.appwidget.lazy.LazyColumn
import androidx.glance.appwidget.lazy.items
import androidx.glance.appwidget.provideContent
import androidx.glance.appwidget.updateAll
import androidx.glance.background
import androidx.glance.color.ColorProvider
import androidx.glance.layout.Alignment
import androidx.glance.layout.Column
import androidx.glance.layout.Row
import androidx.glance.layout.Spacer
import androidx.glance.layout.fillMaxSize
import androidx.glance.layout.fillMaxWidth
import androidx.glance.layout.height
import androidx.glance.layout.padding
import androidx.glance.layout.size
import androidx.glance.layout.width
import androidx.glance.text.FontWeight
import androidx.glance.text.Text
import androidx.glance.text.TextStyle
import androidx.glance.unit.ColorProvider
import io.generalpawz.lafamilia.LaFamiliaApp
import io.generalpawz.lafamilia.MainActivity
import io.generalpawz.lafamilia.R
import io.generalpawz.lafamilia.core.AgendaKind
import io.generalpawz.lafamilia.core.Core
import io.generalpawz.lafamilia.core.CoreException
import io.generalpawz.lafamilia.core.ListKind
import io.generalpawz.lafamilia.core.Status
import io.generalpawz.lafamilia.core.TaskState
import io.generalpawz.lafamilia.today
import io.generalpawz.lafamilia.ui.home.number
import io.generalpawz.lafamilia.ui.kit.DarkTones
import io.generalpawz.lafamilia.ui.kit.LightTones
import io.generalpawz.lafamilia.ui.kit.Tones
import java.time.LocalDate
import java.time.LocalTime
import java.time.ZoneId
import java.time.format.DateTimeFormatter
import java.time.format.FormatStyle
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext

/** The home screen's widgets: today, and the shopping list. Both show what this phone knows, also without a network. */
object Widgets {
    /** Draws them anew; call it when records changed. */
    suspend fun update(context: Context) {
        TodayWidget().updateAll(context)
        ShoppingWidget().updateAll(context)
        QuietWidget().updateAll(context)
    }
}

/** A line of a widget. [tick]: what a tap on its ring does. */
private class Line(val id: String, val title: String, val detail: String, val module: String, val tick: Boolean)

/** Who is signed in and the household's space, or nothing. */
private fun <T> Core.here(block: (space: String, person: String) -> T): T? = try {
    val person = (status() as? Status.SignedIn)?.account?.personId
    val space = households().firstOrNull()?.sharedSpace
    if (person == null || space == null) null else block(space, person)
} catch (_: CoreException) {
    null
}

private fun tone(module: String, pick: (Tones) -> Color): ColorProvider =
    ColorProvider(day = pick(LightTones.getValue(module)), night = pick(DarkTones.getValue(module)))

private fun open(context: Context, route: String): Intent =
    Intent(context, MainActivity::class.java).putExtra(MainActivity.ROUTE, route)
        // Another route is another intent, also to Android.
        .setAction("open:$route").addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)

@Composable
private fun Frame(title: String, count: String, module: String, route: String, lines: List<Line>?, empty: String, content: @Composable (Line) -> Unit) {
    val context = LocalContext.current
    Column(
        GlanceModifier.fillMaxSize().cornerRadius(26.dp).background(tone(module) { it.wash }).padding(horizontal = 14.dp).padding(top = 14.dp),
    ) {
        Row(
            GlanceModifier.fillMaxWidth().padding(horizontal = 4.dp).clickable(actionStartActivity(open(context, route))),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Text(title, style = TextStyle(tone(module) { it.ink }, 18.sp, FontWeight.Bold), modifier = GlanceModifier.defaultWeight(), maxLines = 1)
            Text(count, style = TextStyle(tone(module) { it.accent }, 15.sp, FontWeight.Bold))
        }
        Spacer(GlanceModifier.height(8.dp))
        if (lines.isNullOrEmpty()) {
            Text(
                if (lines == null) context.getString(R.string.shell_widget_sign_in) else empty,
                style = TextStyle(tone(module) { it.inkSoft }, 14.sp),
                modifier = GlanceModifier.padding(4.dp).fillMaxSize().clickable(actionStartActivity(open(context, route))),
            )
        } else {
            LazyColumn(GlanceModifier.fillMaxSize()) {
                items(lines, itemId = { it.id.hashCode().toLong() }) { Column { content(it); Spacer(GlanceModifier.height(4.dp)) } }
            }
        }
    }
}

@Composable
private fun Entry(line: Line, route: String, tick: androidx.glance.action.Action?) {
    val context = LocalContext.current
    Row(
        GlanceModifier.fillMaxWidth().cornerRadius(14.dp).background(tone(line.module) { it.surface }),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        if (tick != null) {
            Image(
                ImageProvider(R.drawable.widget_ring), contentDescription = context.getString(R.string.tasks_do),
                colorFilter = ColorFilter.tint(tone(line.module) { it.accent }),
                modifier = GlanceModifier.size(44.dp).padding(11.dp).clickable(tick),
            )
        } else {
            Spacer(GlanceModifier.width(12.dp))
            Spacer(GlanceModifier.width(4.dp).height(26.dp).cornerRadius(2.dp).background(tone(line.module) { it.accent }))
            Spacer(GlanceModifier.width(10.dp))
        }
        Column(GlanceModifier.defaultWeight().padding(vertical = 7.dp).padding(end = 10.dp).clickable(actionStartActivity(open(context, route)))) {
            Text(line.title, style = TextStyle(tone(line.module) { it.ink }, 15.sp, FontWeight.Medium), maxLines = 1)
            if (line.detail.isNotEmpty()) Text(line.detail, style = TextStyle(tone(line.module) { it.inkSoft }, 12.sp), maxLines = 1)
        }
    }
}

private val Id = ActionParameters.Key<String>("id")

/** Today's events and what is to be done. */
class TodayWidget : GlanceAppWidget() {
    override val sizeMode = SizeMode.Responsive(setOf(DpSize(180.dp, 110.dp), DpSize(WIDE.dp, 110.dp)))

    override suspend fun provideGlance(context: Context, id: GlanceId) {
        val lines = withContext(Dispatchers.IO) { (context.applicationContext as LaFamiliaApp).core.here { space, person -> read(context, space, person) } }
        provideContent {
            Frame(
                dayTitle(LocalDate.now(), wide = LocalSize.current.width >= WIDE.dp), lines?.size?.takeIf { it > 0 }?.toString().orEmpty(),
                "neutral", "today", lines, context.getString(R.string.tasks_free),
            ) { line -> Entry(line, if (line.tick) "tasks_my_day" else "calendar_agenda", if (line.tick) actionRunCallback<DoTask>(actionParametersOf(Id to line.id)) else null) }
        }
    }

    internal companion object {
        /** From here on, in dp, the longest day's name fits beside the number, also in large type. */
        const val WIDE = 260

        fun dayTitle(day: LocalDate, wide: Boolean): String = day.format(DateTimeFormatter.ofPattern(if (wide) "EEEE, d." else "EEE, d."))

        private fun read(context: Context, space: String, person: String): List<Line> {
            val core = (context.applicationContext as LaFamiliaApp).core
            val clock = DateTimeFormatter.ofLocalizedTime(FormatStyle.SHORT)
            val now = System.currentTimeMillis()
            val events = core.agenda(space, today(), today(), today(), ZoneId.systemDefault().id).firstOrNull()?.entries.orEmpty()
                .filter { (it.kind == AgendaKind.EVENT || it.kind == AgendaKind.BIRTHDAY || it.kind == AgendaKind.OUTSIDE) && (it.allDay || it.endMs > now) }
                .map { entry ->
                    val time = entry.starts?.let { LocalTime.parse(it).format(clock) } ?: context.getString(R.string.calendar_all_day)
                    Line("${entry.id}${entry.seriesDay}", entry.title, listOf(time, entry.place).filter { it.isNotEmpty() }.joinToString(" · "), if (entry.kind == AgendaKind.BIRTHDAY) "health" else "calendar", false)
                }
            val tasks = core.myDay(space, person, today()).tasks.filter { it.state == TaskState.OVERDUE || it.state == TaskState.TODAY }
                .map { Line(it.id, it.name, listOfNotNull(it.time?.let { time -> LocalTime.parse(time).format(clock) }, it.roomName).joinToString(" · "), "tasks", true) }
            return events + tasks
        }
    }
}

/** What is missing, to tick in the shop without opening the app. */
class ShoppingWidget : GlanceAppWidget() {
    override suspend fun provideGlance(context: Context, id: GlanceId) {
        val lines = withContext(Dispatchers.IO) {
            val core = (context.applicationContext as LaFamiliaApp).core
            core.here { space, person ->
                val list = core.lists(space, person).firstOrNull { it.kind == ListKind.SHOPPING }
                list?.let { core.list(space, it.id).open }.orEmpty().flatMap { it.entries }.map { entry ->
                    val amount = listOf(entry.quantity?.let { number(it) }.orEmpty(), entry.unit).filter { it.isNotEmpty() }.joinToString(" ")
                    Line(entry.id, entry.name, listOf(amount, entry.note).filter { it.isNotEmpty() }.joinToString(" · "), "lists", true)
                }
            }
        }
        provideContent {
            Frame(
                context.getString(R.string.nav_lists_shopping), lines?.size?.takeIf { it > 0 }?.toString().orEmpty(),
                "lists", "lists_shopping", lines, context.getString(R.string.lists_nothing_open),
            ) { line -> Entry(line, "lists_shopping", actionRunCallback<TickEntry>(actionParametersOf(Id to line.id))) }
        }
    }
}

/** Does something with the core for a tap on a widget, and sends it on. */
private suspend fun act(context: Context, parameters: ActionParameters, block: (Core, String, String, String) -> Unit) {
    val app = context.applicationContext as LaFamiliaApp
    val id = parameters[Id] ?: return
    withContext(Dispatchers.IO) { app.core.here { space, person -> block(app.core, space, person, id) } }
    Widgets.update(context)
    SyncWorker.soon(app)
}

class DoTask : ActionCallback {
    override suspend fun onAction(context: Context, glanceId: GlanceId, parameters: ActionParameters) =
        act(context, parameters) { core, space, person, id -> core.completeTask(space, id, person, today()) }
}

class TickEntry : ActionCallback {
    override suspend fun onAction(context: Context, glanceId: GlanceId, parameters: ActionParameters) =
        act(context, parameters) { core, space, person, id -> core.tickEntry(space, id, person, true) }
}

class TodayReceiver : GlanceAppWidgetReceiver() {
    override val glanceAppWidget: GlanceAppWidget = TodayWidget()
}

class ShoppingReceiver : GlanceAppWidgetReceiver() {
    override val glanceAppWidget: GlanceAppWidget = ShoppingWidget()
}
