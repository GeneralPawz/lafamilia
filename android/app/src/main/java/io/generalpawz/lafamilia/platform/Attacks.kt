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
import io.generalpawz.lafamilia.core.HealthProblem
import io.generalpawz.lafamilia.core.MigraineNow
import io.generalpawz.lafamilia.core.RunningAttack
import io.generalpawz.lafamilia.core.Status
import java.time.Instant
import java.time.LocalDate
import java.time.ZoneId
import java.time.format.DateTimeFormatter
import java.time.format.FormatStyle
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.update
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
    private const val FAILED_MS = 10 * 60_000L

    /**
     * What the widget draws, as a value that it watches: a widget that is
     * already on screen does not read again when it is redrawn, so a tap that
     * changes what it shows must change this.
     */
    class View(val at: Long, val mine: RunningAttack?, val enabled: Boolean, val ownEnabled: Boolean, val failedAt: Long?)

    private val shown = MutableStateFlow<View?>(null)
    val view: StateFlow<View?> get() = shown

    /** A tap on the widget that was not saved: the moment of it, so that the screen begins there. Forgotten after a while. */
    var failedStart: Long?
        get() = shown.value?.failedAt?.takeIf { System.currentTimeMillis() - it < FAILED_MS }
        set(value) = shown.update { (it ?: View(0L, null, false, false, null)).let { v -> View(v.at, v.mine, v.enabled, v.ownEnabled, value) } }

    /** The answer of the refresh that just happened, or none. */
    fun recent(): View? = shown.value?.takeIf { System.currentTimeMillis() - it.at < FRESH_MS }

    /** The widget's view: the last one if it is fresh, else read from the core. */
    fun current(core: Core): View = recent() ?: try {
        publish(core, core.migraineNow(System.currentTimeMillis()), System.currentTimeMillis())
    } catch (_: CoreException) {
        View(System.currentTimeMillis(), null, false, false, failedStart)
    }

    private fun publish(core: Core, answer: MigraineNow, at: Long): View {
        val me = personOf(core)
        val mine = answer.running.firstOrNull { it.person == me }
        // An attack of the person that runs is the proof that a start was saved after all.
        val failed = if (mine != null) null else failedStart
        val made = View(at, mine, answer.enabled, answer.ownEnabled, failed)
        shown.value = made
        return made
    }

    private fun personOf(core: Core): String? = try {
        (core.status() as? Status.SignedIn)?.account?.personId
    } catch (_: CoreException) {
        null
    }

    /** The first names of the household, to tell whose an attack is. */
    private fun namesOf(core: Core): Map<String, String> = try {
        core.households().flatMap { it.members }.associate { it.personId to it.name.substringBefore(' ') }
    } catch (_: CoreException) {
        emptyMap()
    }

    /**
     * Reads what runs, redraws the notifications and the widget, and returns
     * when something about it changes by itself (`null`: nothing does). On a
     * failure nothing is changed: a notification must not claim what the core
     * did not say. Without a sign-in or without keys there is nothing to
     * show, and what was shown goes.
     */
    fun refresh(context: Context, core: Core): Long? {
        val at = System.currentTimeMillis()
        val answer = try {
            core.migraineNow(at)
        } catch (_: CoreException.SignInRequired) {
            clear(context)
            return null
        } catch (e: CoreException.Health) {
            if (e.problem == HealthProblem.NO_KEYS) clear(context)
            return null
        } catch (_: CoreException) {
            return null
        }
        publish(core, answer, at)
        draw(context, answer, personOf(core), namesOf(core))
        CoroutineScope(Dispatchers.Default).launch { QuietWidget().updateAll(context) }
        return answer.nextChangeMs
    }

    /** Takes down every notification of an attack and forgets the answer: for signing out and forgetting the server. */
    fun clear(context: Context) {
        val store = context.getSharedPreferences(STORE, Context.MODE_PRIVATE)
        val manager = NotificationManagerCompat.from(context)
        for (gone in store.getStringSet(SHOWN, emptySet()).orEmpty()) manager.cancel(gone.toInt())
        store.edit().clear().apply()
        shown.value = null
        CoroutineScope(Dispatchers.Default).launch { QuietWidget().updateAll(context) }
    }

    private fun id(key: String) = key.hashCode()

    private fun draw(context: Context, answer: MigraineNow, me: String?, names: Map<String, String>) {
        val store = context.getSharedPreferences(STORE, Context.MODE_PRIVATE)
        val manager = NotificationManagerCompat.from(context)
        val running = answer.running.associateBy { id(it.key).toString() }
        val before = store.getStringSet(SHOWN, emptySet()).orEmpty()
        for (gone in before - running.keys) manager.cancel(gone.toInt())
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
                    manager.notify(code.toInt(), build(context, answer, attack) { person -> names[person].takeIf { person != me } }.build())
                    drawn += code
                } catch (_: SecurityException) {
                    // Taken back between the question and now.
                }
            }
        }
        store.edit().putStringSet(SHOWN, drawn).putStringSet(DISMISSED, dismissed.toSet()).apply()
    }

    /** Every answer is an action of its own: Android takes intents that differ only in an extra for one and the same. */
    private fun broadcast(context: Context, action: String, key: String, medicine: String? = null): PendingIntent {
        val intent = Intent(context, AttackReceiver::class.java).setAction(action).putExtra(AttackReceiver.KEY, key)
        medicine?.let { intent.putExtra(AttackReceiver.MEDICINE, it) }
        return PendingIntent.getBroadcast(
            context, id(key) xor action.hashCode(), intent, PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_IMMUTABLE,
        )
    }

    private fun open(context: Context, key: String, end: Boolean = false): PendingIntent {
        val intent = QuietActivity.intent(context, key, end = end)
        return PendingIntent.getActivity(context, id(key) xor intent.action.hashCode(), intent, PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_IMMUTABLE)
    }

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

    /** [other] gives the first name of somebody else, or `null` for oneself: with two people's attacks on one phone, it is what tells them apart. */
    private fun build(context: Context, answer: MigraineNow, run: RunningAttack, other: (String) -> String?): NotificationCompat.Builder {
        val whose = other(run.person)
        val discreet = answer.discreet
        val builder = builder(context, run.key).setWhen(run.attack.start).setShowWhen(false)
        if (discreet) {
            // The name alone says nothing about health.
            builder.setContentTitle(if (whose != null) context.getString(R.string.health_attack_discreet_for, whose) else context.getString(R.string.health_attack_discreet))
        } else {
            builder.setContentTitle(since(context, run.attack.start).let { if (whose != null) "$whose: $it" else it })
            run.attack.doses.maxByOrNull { it.at }?.let { last ->
                val name = last.name.takeIf { it.isNotEmpty() && !answer.namesHidden } ?: context.getString(R.string.health_quiet_plain)
                val dose = context.getString(R.string.health_quiet_last_dose, name, clock(last.at))
                // Who gave it: the other parent may have, and a second dose follows from not seeing that.
                builder.setContentText(other(last.by)?.let { context.getString(R.string.health_quiet_dose_by, dose, it) } ?: dose)
            }
        }
        when {
            // Whether it is on is for the person to say: the screen asks.
            run.attack.state == AttackState.UNSURE -> if (!discreet) builder.setContentText(context.getString(R.string.health_quiet_unsure))
            // A discreet notification names nothing of health, and its buttons would: the tap opens the screen, which asks.
            run.asksEffect -> if (!discreet) {
                builder.setContentText(context.getString(R.string.health_quiet_effect))
                for ((action, text) in listOf(
                    AttackReceiver.FREE to R.string.health_quiet_free, AttackReceiver.BETTER to R.string.health_quiet_better, AttackReceiver.WORSE to R.string.health_quiet_worse,
                )) {
                    builder.addAction(action(context, context.getString(text), broadcast(context, action, run.key)))
                }
            }
            else -> {
                val first = run.medicines.firstOrNull()
                val taken = when {
                    discreet -> context.getString(R.string.health_attack_taken)
                    first != null && !answer.namesHidden -> context.getString(R.string.health_quiet_taken, first.name)
                    else -> context.getString(R.string.health_quiet_taken_plain)
                }
                // The button of a discreet notification does not say which medicine: it does not guess one, the name is added later.
                val medicine = if (discreet) "" else first?.id.orEmpty()
                builder.addAction(action(context, taken, broadcast(context, AttackReceiver.TAKE, run.key, medicine)))
                // Ending is a question of its own (when, and whether it helped): the screen asks, and a slip can be taken back there.
                builder.addAction(action(context, context.getString(R.string.health_quiet_over), open(context, run.key, end = true)))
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
                // What is not one of the three answers writes nothing.
                FREE -> app.core.migraineEffect(key, Effect.FREE, now)
                BETTER -> app.core.migraineEffect(key, Effect.BETTER, now)
                WORSE -> app.core.migraineEffect(key, Effect.NONE, now)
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
        const val TAKE = "io.generalpawz.lafamilia.ATTACK_TAKE"
        const val FREE = "io.generalpawz.lafamilia.ATTACK_FREE"
        const val BETTER = "io.generalpawz.lafamilia.ATTACK_BETTER"
        const val WORSE = "io.generalpawz.lafamilia.ATTACK_WORSE"
        const val DISMISS = "io.generalpawz.lafamilia.ATTACK_DISMISS"
    }
}
