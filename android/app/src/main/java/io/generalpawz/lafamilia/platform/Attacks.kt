package io.generalpawz.lafamilia.platform

import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.text.format.DateUtils
import androidx.core.app.NotificationCompat
import androidx.core.app.NotificationManagerCompat
import androidx.glance.appwidget.updateAll
import io.generalpawz.lafamilia.LaFamiliaApp
import io.generalpawz.lafamilia.QuietActivity
import io.generalpawz.lafamilia.R
import io.generalpawz.lafamilia.core.AttackState
import io.generalpawz.lafamilia.core.Core
import io.generalpawz.lafamilia.core.CoreException
import io.generalpawz.lafamilia.core.Effect
import io.generalpawz.lafamilia.core.MigraineNow
import io.generalpawz.lafamilia.core.RunningAttack
import java.time.Instant
import java.time.LocalDate
import java.time.ZoneId
import java.time.format.DateTimeFormatter
import java.time.format.FormatStyle
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch

/**
 * What the phone shows of an attack that is on: one silent notification for
 * each, and the widget. The core says what runs (`migraine_now`, which works
 * while the phone is locked); one call feeds both, and nothing it returns is
 * written to the phone: the notification and the widget are redrawn from it,
 * and the only thing kept in memory is the last answer, for a few seconds,
 * so that the widget does not ask again.
 */
object Attacks {
    private const val CHANNEL = "attack"
    private const val STORE = "attacks"
    private const val SHOWN = "shown"
    private const val DISMISSED = "dismissed"
    private const val FRESH_MS = 10_000L

    @Volatile
    private var latest: Pair<Long, MigraineNow>? = null

    /** A tap on the widget that was not saved: the moment of it, so that the screen begins there. */
    @Volatile
    var failedStart: Long? = null

    /** The answer of the refresh that just happened, or none. */
    fun recent(): MigraineNow? = latest?.takeIf { System.currentTimeMillis() - it.first < FRESH_MS }?.second

    /**
     * Reads what runs, redraws the notifications and the widget, and returns
     * when something about it changes by itself (`null`: nothing does). On a
     * failure nothing is changed: a notification must not claim what the core
     * did not say.
     */
    fun refresh(context: Context, core: Core): Long? {
        val at = System.currentTimeMillis()
        val answer = try {
            core.migraineNow(at)
        } catch (_: CoreException) {
            return null
        }
        latest = at to answer
        draw(context, answer)
        CoroutineScope(Dispatchers.Default).launch { QuietWidget().updateAll(context) }
        return answer.nextChangeMs
    }

    private fun id(key: String) = key.hashCode()

    private fun draw(context: Context, answer: MigraineNow) {
        val store = context.getSharedPreferences(STORE, Context.MODE_PRIVATE)
        val manager = NotificationManagerCompat.from(context)
        val running = answer.running.associateBy { id(it.key).toString() }
        val shown = store.getStringSet(SHOWN, emptySet()).orEmpty()
        for (gone in shown - running.keys) manager.cancel(gone.toInt())
        // What was swiped away stays away for as long as that attack runs.
        val dismissed = store.getStringSet(DISMISSED, emptySet()).orEmpty().intersect(running.keys)
        val drawn = mutableSetOf<String>()
        if (Reminders.allowed(context)) {
            manager.createNotificationChannel(
                NotificationChannel(CHANNEL, context.getString(R.string.health_attack_channel), NotificationManager.IMPORTANCE_LOW).apply {
                    setSound(null, null)
                    enableVibration(false)
                    setShowBadge(false)
                },
            )
            for ((code, attack) in running) {
                if (code in dismissed) continue
                try {
                    manager.notify(code.toInt(), build(context, answer, attack).build())
                    drawn += code
                } catch (_: SecurityException) {
                    // Taken back between the question and now.
                }
            }
        }
        store.edit().putStringSet(SHOWN, drawn).putStringSet(DISMISSED, dismissed.toSet()).apply()
    }

    private fun broadcast(context: Context, action: String, key: String, extra: Pair<String, String>? = null): PendingIntent {
        val intent = Intent(context, AttackReceiver::class.java).setAction(action).putExtra(AttackReceiver.KEY, key)
        extra?.let { intent.putExtra(it.first, it.second) }
        return PendingIntent.getBroadcast(
            context, id(key) xor action.hashCode(), intent, PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_IMMUTABLE,
        )
    }

    private fun open(context: Context, key: String): PendingIntent =
        PendingIntent.getActivity(context, id(key), QuietActivity.intent(context, key), PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_IMMUTABLE)

    private fun clock(at: Long): String =
        Instant.ofEpochMilli(at).atZone(ZoneId.systemDefault()).toLocalTime().format(DateTimeFormatter.ofLocalizedTime(FormatStyle.SHORT))

    /** `Seit 14:10`, with the day first when it began on another one. */
    fun since(context: Context, at: Long): String {
        val day = Instant.ofEpochMilli(at).atZone(ZoneId.systemDefault()).toLocalDate()
        return if (day == LocalDate.now()) {
            context.getString(R.string.health_quiet_since, clock(at))
        } else {
            context.getString(R.string.health_quiet_since_day, DateUtils.formatDateTime(context, at, DateUtils.FORMAT_SHOW_DATE or DateUtils.FORMAT_ABBREV_ALL), clock(at))
        }
    }

    private fun builder(context: Context, key: String) = NotificationCompat.Builder(context, CHANNEL)
        .setSmallIcon(R.drawable.ic_notification)
        .setCategory(NotificationCompat.CATEGORY_STATUS)
        .setPriority(NotificationCompat.PRIORITY_LOW)
        .setSilent(true)
        .setOnlyAlertOnce(true)
        .setVisibility(NotificationCompat.VISIBILITY_PRIVATE)
        .setContentIntent(open(context, key))
        .setDeleteIntent(broadcast(context, AttackReceiver.DISMISS, key))

    private fun action(context: Context, text: String, intent: PendingIntent) =
        // Not from a locked phone that somebody else holds.
        NotificationCompat.Action.Builder(0, text, intent).setAuthenticationRequired(true).build()

    private fun build(context: Context, answer: MigraineNow, run: RunningAttack): NotificationCompat.Builder {
        val discreet = answer.discreet
        val builder = builder(context, run.key).setWhen(run.attack.start).setShowWhen(false)
        if (discreet) {
            builder.setContentTitle(context.getString(R.string.health_attack_discreet))
        } else {
            builder.setContentTitle(since(context, run.attack.start))
            run.attack.doses.maxByOrNull { it.at }?.let { last ->
                val name = last.name.takeIf { it.isNotEmpty() && !answer.namesHidden } ?: context.getString(R.string.health_quiet_plain)
                builder.setContentText(context.getString(R.string.health_quiet_last_dose, name, clock(last.at)))
            }
        }
        when {
            // Whether it is on is for the person to say: the screen asks.
            run.attack.state == AttackState.UNSURE -> if (!discreet) builder.setContentText(context.getString(R.string.health_quiet_unsure))
            run.asksEffect -> {
                if (!discreet) builder.setContentText(context.getString(R.string.health_quiet_effect))
                for ((effect, text) in listOf("free" to R.string.health_quiet_free, "better" to R.string.health_quiet_better, "worse" to R.string.health_quiet_worse)) {
                    builder.addAction(action(context, context.getString(text), broadcast(context, AttackReceiver.EFFECT, run.key, AttackReceiver.ANSWER to effect)))
                }
            }
            else -> {
                val first = run.medicines.firstOrNull()
                val taken = when {
                    discreet -> context.getString(R.string.health_attack_taken)
                    first != null && !answer.namesHidden -> context.getString(R.string.health_quiet_taken, first.name)
                    else -> context.getString(R.string.health_quiet_taken_plain)
                }
                builder.addAction(action(context, taken, broadcast(context, AttackReceiver.TAKE, run.key, AttackReceiver.MEDICINE to first?.id.orEmpty())))
                // After hours without a sign, "now" would be a guess: the screen asks for the time.
                val over = if (run.endNeedsTime) open(context, run.key) else broadcast(context, AttackReceiver.END, run.key)
                builder.addAction(action(context, context.getString(R.string.health_quiet_over), over))
            }
        }
        return builder
    }

    /** A tap in a notification that the core did not take: it says so, and never looks as if it had worked. */
    fun failed(context: Context, key: String) {
        if (!Reminders.allowed(context)) return
        try {
            NotificationManagerCompat.from(context).notify(
                id(key),
                builder(context, key).setContentTitle(context.getString(R.string.health_quiet_not_noted)).build(),
            )
        } catch (_: SecurityException) {
            // Taken back between the question and now.
        }
    }

    internal fun dismissed(context: Context, key: String) {
        val store = context.getSharedPreferences(STORE, Context.MODE_PRIVATE)
        store.edit().putStringSet(DISMISSED, store.getStringSet(DISMISSED, emptySet()).orEmpty() + id(key).toString()).apply()
    }
}

/** What the buttons of the notification do, also on a locked phone. */
class AttackReceiver : BroadcastReceiver() {
    override fun onReceive(context: Context, intent: Intent) {
        val app = context.applicationContext as LaFamiliaApp
        val pending = goAsync()
        CoroutineScope(Dispatchers.IO).launch {
            try {
                act(app, intent)
            } finally {
                pending.finish()
            }
        }
    }

    internal fun act(app: LaFamiliaApp, intent: Intent) {
        val key = intent.getStringExtra(KEY) ?: return
        if (intent.action == DISMISS) return Attacks.dismissed(app, key)
        val now = System.currentTimeMillis()
        try {
            when (intent.action) {
                TAKE -> app.core.migraineTake(key, intent.getStringExtra(MEDICINE).orEmpty(), now, ZoneId.systemDefault().id)
                END -> app.core.migraineEnd(key, now)
                EFFECT -> app.core.migraineEffect(
                    key,
                    when (intent.getStringExtra(ANSWER)) {
                        "free" -> Effect.FREE
                        "better" -> Effect.BETTER
                        else -> Effect.NONE
                    },
                    now,
                )
                else -> return
            }
        } catch (_: CoreException) {
            return Attacks.failed(app, key)
        }
        SyncWorker.soon(app)
        Reminders.plan(app, app.core)
    }

    companion object {
        const val KEY = "key"
        const val MEDICINE = "medicine"
        const val ANSWER = "answer"
        const val TAKE = "io.generalpawz.lafamilia.ATTACK_TAKE"
        const val END = "io.generalpawz.lafamilia.ATTACK_END"
        const val EFFECT = "io.generalpawz.lafamilia.ATTACK_EFFECT"
        const val DISMISS = "io.generalpawz.lafamilia.ATTACK_DISMISS"
    }
}
