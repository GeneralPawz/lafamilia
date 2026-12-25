package io.generalpawz.lafamilia.platform

import android.content.Context
import androidx.compose.runtime.Composable
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.glance.GlanceId
import androidx.glance.GlanceModifier
import androidx.glance.LocalContext
import androidx.glance.action.ActionParameters
import androidx.glance.action.actionParametersOf
import androidx.glance.action.clickable
import androidx.glance.appwidget.GlanceAppWidget
import androidx.glance.appwidget.GlanceAppWidgetReceiver
import androidx.glance.appwidget.action.ActionCallback
import androidx.glance.appwidget.action.actionRunCallback
import androidx.glance.appwidget.action.actionStartActivity
import androidx.glance.appwidget.cornerRadius
import androidx.glance.appwidget.provideContent
import androidx.glance.appwidget.updateAll
import androidx.glance.background
import androidx.glance.layout.Alignment
import androidx.glance.layout.Box
import androidx.glance.layout.Row
import androidx.glance.layout.fillMaxHeight
import androidx.glance.layout.fillMaxSize
import androidx.glance.layout.fillMaxWidth
import androidx.glance.layout.height
import androidx.glance.layout.padding
import androidx.glance.layout.width
import androidx.glance.text.FontWeight
import androidx.glance.text.Text
import androidx.glance.text.TextAlign
import androidx.glance.text.TextStyle
import androidx.glance.unit.ColorProvider
import io.generalpawz.lafamilia.LaFamiliaApp
import io.generalpawz.lafamilia.QuietActivity
import io.generalpawz.lafamilia.R
import io.generalpawz.lafamilia.core.AttackState
import io.generalpawz.lafamilia.core.Core
import io.generalpawz.lafamilia.core.CoreException
import io.generalpawz.lafamilia.core.RunningAttack
import io.generalpawz.lafamilia.core.Status
import io.generalpawz.lafamilia.ui.health.QuietTones
import java.time.ZoneId
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext

/**
 * One tap to say that an attack begins, and later one to say that it is over,
 * on the other side of the widget. Its name and its words say nothing about
 * health, and it does not write while the core is unsure whether the attack is
 * still on: it opens the screen, which asks.
 */
class QuietWidget : GlanceAppWidget() {
    private class Seen(val mine: RunningAttack?, val enabled: Boolean)

    override suspend fun provideGlance(context: Context, id: GlanceId) {
        val seen = withContext(Dispatchers.IO) { read((context.applicationContext as LaFamiliaApp).core) }
        val failed = Attacks.failedStart
        provideContent { Content(seen, failed) }
    }

    private fun read(core: Core): Seen = try {
        val me = (core.status() as? Status.SignedIn)?.account?.personId
        val now = Attacks.recent() ?: core.migraineNow(System.currentTimeMillis())
        Seen(now.running.firstOrNull { it.person == me }, now.enabled)
    } catch (_: CoreException) {
        Seen(null, false)
    }

    @Composable
    private fun Content(seen: Seen, failedAt: Long?) {
        val context = LocalContext.current
        val tones = QuietTones
        fun colour(c: Color) = ColorProvider(c)
        val mine = seen.mine
        Box(GlanceModifier.fillMaxSize().cornerRadius(26.dp).background(colour(tones.wash)).padding(8.dp), contentAlignment = Alignment.Center) {
            when {
                failedAt != null -> Tile(
                    context.getString(R.string.health_quiet_not_noted), colour(tones.accent), colour(tones.onAccent),
                    GlanceModifier.fillMaxSize().clickable(actionStartActivity(QuietActivity.intent(context, null, failedAt))),
                )
                mine == null -> Tile(
                    context.getString(R.string.health_quiet_widget_start), colour(tones.accent), colour(tones.onAccent),
                    GlanceModifier.fillMaxSize().clickable(if (seen.enabled) actionRunCallback<StartNow>() else actionStartActivity(QuietActivity.intent(context, null))),
                )
                mine.attack.state == AttackState.UNSURE -> Tile(
                    Attacks.since(context, mine.attack.start), colour(tones.raised), colour(tones.ink),
                    GlanceModifier.fillMaxSize().clickable(actionStartActivity(QuietActivity.intent(context, mine.key))),
                )
                else -> Row(GlanceModifier.fillMaxSize(), verticalAlignment = Alignment.CenterVertically) {
                    Tile(
                        Attacks.since(context, mine.attack.start), colour(tones.raised), colour(tones.ink),
                        GlanceModifier.defaultWeight().fillMaxHeight().clickable(actionStartActivity(QuietActivity.intent(context, mine.key))),
                    )
                    // The end is at the other side, with room between: a second tap lands on neither.
                    Box(GlanceModifier.width(28.dp).height(1.dp)) {}
                    Tile(
                        context.getString(R.string.health_quiet_over), colour(tones.soft), colour(tones.onSoft),
                        GlanceModifier.defaultWeight().fillMaxHeight().clickable(
                            // After hours without a sign "now" would be a guess: the screen asks for the time.
                            if (mine.endNeedsTime) actionStartActivity(QuietActivity.intent(context, mine.key)) else actionRunCallback<EndNow>(actionParametersOf(Key to mine.key)),
                        ),
                    )
                }
            }
        }
    }

    @Composable
    private fun Tile(text: String, ground: ColorProvider, ink: ColorProvider, modifier: GlanceModifier) {
        Box(modifier.cornerRadius(20.dp).background(ground), contentAlignment = Alignment.Center) {
            Text(text, style = TextStyle(ink, 20.sp, FontWeight.Bold, textAlign = TextAlign.Center), modifier = GlanceModifier.fillMaxWidth().padding(8.dp))
        }
    }
}

private val Key = ActionParameters.Key<String>("key")

/** "Starts now": the attack begins at the moment of the tap, saved before anything is drawn. */
class StartNow : ActionCallback {
    override suspend fun onAction(context: Context, glanceId: GlanceId, parameters: ActionParameters) {
        val app = context.applicationContext as LaFamiliaApp
        val at = System.currentTimeMillis()
        val saved = withContext(Dispatchers.IO) {
            try {
                val me = (app.core.status() as? Status.SignedIn)?.account?.personId ?: return@withContext false
                app.core.migraineStart(me, at, ZoneId.systemDefault().id, false)
                true
            } catch (_: CoreException) {
                false
            }
        }
        Attacks.failedStart = if (saved) null else at
        if (saved) SyncWorker.soon(app)
        withContext(Dispatchers.IO) { Reminders.plan(app, app.core) }
        QuietWidget().updateAll(context)
    }
}

class EndNow : ActionCallback {
    override suspend fun onAction(context: Context, glanceId: GlanceId, parameters: ActionParameters) {
        val app = context.applicationContext as LaFamiliaApp
        val key = parameters[Key] ?: return
        val saved = withContext(Dispatchers.IO) {
            try {
                app.core.migraineEnd(key, System.currentTimeMillis())
                true
            } catch (_: CoreException) {
                false
            }
        }
        if (saved) SyncWorker.soon(app)
        // Not saved: the widget is drawn again from what the core says, so it still shows the attack as on.
        withContext(Dispatchers.IO) { Reminders.plan(app, app.core) }
        QuietWidget().updateAll(context)
    }
}

class QuietReceiver : GlanceAppWidgetReceiver() {
    override val glanceAppWidget: GlanceAppWidget = QuietWidget()
}
