package io.generalpawz.lafamilia.platform

import android.content.Context
import androidx.compose.runtime.Composable
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.unit.DpSize
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.glance.GlanceId
import androidx.glance.GlanceModifier
import androidx.glance.LocalContext
import androidx.glance.LocalSize
import androidx.glance.action.ActionParameters
import androidx.glance.action.clickable
import androidx.glance.appwidget.GlanceAppWidget
import androidx.glance.appwidget.GlanceAppWidgetReceiver
import androidx.glance.appwidget.SizeMode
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
import io.generalpawz.lafamilia.core.CoreException
import io.generalpawz.lafamilia.core.Status
import io.generalpawz.lafamilia.ui.health.QuietTones
import java.time.ZoneId
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext

/**
 * One tap to say that an attack begins, and later one on the other side of
 * the widget that opens the page that asks how it ended. Its name and its words say nothing about
 * health, and it does not write while the core is unsure whether the attack is
 * still on: it opens the screen, which asks.
 */
class QuietWidget : GlanceAppWidget() {
    override val sizeMode = SizeMode.Responsive(setOf(NARROW, WIDE))

    override suspend fun provideGlance(context: Context, id: GlanceId) {
        val first = withContext(Dispatchers.IO) { Attacks.current((context.applicationContext as LaFamiliaApp).core) }
        provideContent {
            // Watched, not read once: a live widget session does not run provideGlance again for each tap.
            val seen by Attacks.view.collectAsState()
            Content(seen ?: first)
        }
    }

    @Composable
    private fun Content(seen: Attacks.View) {
        val context = LocalContext.current
        val tones = QuietTones
        fun colour(c: Color) = ColorProvider(c)
        val mine = seen.mine
        val failedAt = seen.failedAt
        Box(GlanceModifier.fillMaxSize().cornerRadius(26.dp).background(colour(tones.wash)).padding(8.dp), contentAlignment = Alignment.Center) {
            when {
                failedAt != null -> Tile(
                    context.getString(R.string.health_quiet_not_noted), colour(tones.accent), colour(tones.onAccent),
                    GlanceModifier.fillMaxSize().clickable(actionStartActivity(QuietActivity.intent(context, null, failedAt))),
                )
                mine == null -> Tile(
                    context.getString(R.string.health_quiet_widget_start), colour(tones.accent), colour(tones.onAccent),
                    // Only the person's own diary can be begun here; for a child's alone the screen says what is possible.
                    GlanceModifier.fillMaxSize().clickable(if (seen.ownEnabled) actionRunCallback<StartNow>() else actionStartActivity(QuietActivity.intent(context, null))),
                )
                // On two cells there is no room for two halves whose words can be read: one, and the screen has the rest.
                mine.attack.state == AttackState.UNSURE || LocalSize.current.width < WIDE.width -> Tile(
                    Attacks.since(context, mine.attack.start), colour(tones.raised), colour(tones.ink),
                    GlanceModifier.fillMaxSize().clickable(actionStartActivity(QuietActivity.intent(context, mine.key))),
                )
                else -> Row(GlanceModifier.fillMaxSize(), verticalAlignment = Alignment.CenterVertically) {
                    Tile(
                        Attacks.since(context, mine.attack.start), colour(tones.raised), colour(tones.ink),
                        GlanceModifier.defaultWeight().fillMaxHeight().clickable(actionStartActivity(QuietActivity.intent(context, mine.key))),
                    )
                    Box(GlanceModifier.width(28.dp).height(1.dp)) {}
                    // Ending is asked on the screen, where a slip can be taken back: a second tap here never ends what the first began.
                    Tile(
                        context.getString(R.string.health_quiet_over), colour(tones.soft), colour(tones.onSoft),
                        GlanceModifier.defaultWeight().fillMaxHeight().clickable(actionStartActivity(QuietActivity.intent(context, mine.key, end = true))),
                    )
                }
            }
        }
    }

    @Composable
    private fun Tile(text: String, ground: ColorProvider, ink: ColorProvider, modifier: GlanceModifier) {
        Box(modifier.cornerRadius(20.dp).background(ground), contentAlignment = Alignment.Center) {
            Text(text, style = TextStyle(ink, 20.sp, FontWeight.Bold, textAlign = TextAlign.Center), maxLines = 2, modifier = GlanceModifier.fillMaxWidth().padding(horizontal = 8.dp))
        }
    }

    private companion object {
        val NARROW = DpSize(110.dp, 60.dp)

        /** From here on both halves hold their words. */
        val WIDE = DpSize(270.dp, 60.dp)
    }
}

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
        // The widget watches this: what it shows follows the tap even while its session is alive.
        Attacks.failedStart = if (saved) null else at
        if (saved) SyncWorker.soon(app)
        withContext(Dispatchers.IO) { Reminders.plan(app, app.core) }
        QuietWidget().updateAll(context)
    }
}

class QuietReceiver : GlanceAppWidgetReceiver() {
    override val glanceAppWidget: GlanceAppWidget = QuietWidget()
}
