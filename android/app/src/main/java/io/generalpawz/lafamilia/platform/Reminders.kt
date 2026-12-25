package io.generalpawz.lafamilia.platform

import android.Manifest
import android.app.AlarmManager
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.content.pm.PackageManager
import android.os.Build
import androidx.core.app.NotificationCompat
import androidx.core.app.NotificationManagerCompat
import androidx.core.content.ContextCompat
import io.generalpawz.lafamilia.LaFamiliaApp
import io.generalpawz.lafamilia.MainActivity
import io.generalpawz.lafamilia.R
import io.generalpawz.lafamilia.core.AgendaKind
import io.generalpawz.lafamilia.core.Core
import io.generalpawz.lafamilia.core.CoreException
import io.generalpawz.lafamilia.core.Reminder
import io.generalpawz.lafamilia.core.Status
import io.generalpawz.lafamilia.today
import java.time.Instant
import java.time.ZoneId
import java.time.format.DateTimeFormatter
import java.time.format.FormatStyle
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch

/**
 * Rings for events, birthdays and tasks. The core says what rings and when;
 * this keeps one alarm for the next of them, shows what is due when it goes
 * off, and sets the next.
 */
object Reminders {
    private const val CHANNEL = "reminders"
    private const val STORE = "reminders"
    private const val SHOWN = "shown_until"
    private const val DAY = 24 * 60 * 60 * 1000L

    /** After a long time without a phone, what is older than this rings no more. */
    private const val STALE = DAY / 2

    fun allowed(context: Context): Boolean =
        NotificationManagerCompat.from(context).areNotificationsEnabled() &&
            (Build.VERSION.SDK_INT < Build.VERSION_CODES.TIRAMISU ||
                ContextCompat.checkSelfPermission(context, Manifest.permission.POST_NOTIFICATIONS) == PackageManager.PERMISSION_GRANTED)

    /** Shows what is due and sets the alarm for what comes next. Call it when records changed; it is cheap. */
    fun plan(context: Context, core: Core) {
        val store = context.getSharedPreferences(STORE, Context.MODE_PRIVATE)
        val now = System.currentTimeMillis()
        val since = store.getLong(SHOWN, now).coerceIn(now - STALE, now)
        val (due, coming) = upcoming(core, since, now + 7 * DAY).partition { it.atMs <= now }
        if (allowed(context)) due.forEach { show(context, it, whose(core, it)) }
        store.edit().putLong(SHOWN, now).apply()

        val alarms = context.getSystemService(AlarmManager::class.java)
        val alarm = PendingIntent.getBroadcast(
            context, 0, Intent(context, ReminderReceiver::class.java), PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_IMMUTABLE,
        )
        // One alarm for both: the next reminder, and when something about a running attack changes by itself.
        val change = Attacks.refresh(context, core)
        EmergencyLock.refresh(context, core)
        // Without anything to come, look again in a week.
        val next = listOfNotNull(coming.minOfOrNull { it.atMs }, change).minOrNull() ?: (now + 6 * DAY)
        if (Build.VERSION.SDK_INT < Build.VERSION_CODES.S || alarms.canScheduleExactAlarms()) {
            alarms.setExactAndAllowWhileIdle(AlarmManager.RTC_WAKEUP, next, alarm)
        } else {
            alarms.setAndAllowWhileIdle(AlarmManager.RTC_WAKEUP, next, alarm)
        }
    }

    private fun upcoming(core: Core, from: Long, to: Long): List<Reminder> = try {
        val me = (core.status() as? Status.SignedIn)?.account?.personId
        val space = core.households().firstOrNull()?.sharedSpace
        // The core's range starts with `from`, which has rung already.
        if (me == null || space == null) emptyList() else core.reminders(space, me, from + 1, to, ZoneId.systemDefault().id)
    } catch (_: CoreException) {
        emptyList()
    }

    /** The first name of somebody else whose medicine it is; `null` for one's own. */
    private fun whose(core: Core, reminder: Reminder): String? = try {
        val me = (core.status() as? Status.SignedIn)?.account?.personId
        core.households().flatMap { it.members }.firstOrNull { it.personId == reminder.person && it.personId != me }?.name?.substringBefore(' ')
    } catch (_: CoreException) {
        null
    }

    private fun medicineTitle(context: Context, reminder: Reminder, whose: String?): String = when {
        whose == null -> reminder.title.ifEmpty { context.getString(R.string.health_reminder) }
        reminder.title.isEmpty() -> context.getString(R.string.health_reminder_for, whose)
        else -> "$whose: ${reminder.title}"
    }

    private fun show(context: Context, reminder: Reminder, whose: String?) {
        val manager = NotificationManagerCompat.from(context)
        manager.createNotificationChannel(
            NotificationChannel(CHANNEL, context.getString(R.string.shell_reminders), NotificationManager.IMPORTANCE_HIGH),
        )
        val route = when (reminder.kind) {
            AgendaKind.TASK -> "tasks_my_day"
            AgendaKind.BIRTHDAY -> "calendar_birthdays"
            AgendaKind.MAINTENANCE -> "home_maintenance"
            AgendaKind.DOCUMENT -> "family_documents"
            AgendaKind.EVENT, AgendaKind.OUTSIDE -> "calendar_agenda"
            AgendaKind.MEDICATION -> "health_illness"
        }
        val id = reminder.key.hashCode()
        val open = PendingIntent.getActivity(
            context, id,
            Intent(context, MainActivity::class.java).putExtra(MainActivity.ROUTE, route).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK),
            PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_IMMUTABLE,
        )
        val start = Instant.ofEpochMilli(reminder.startMs).atZone(ZoneId.systemDefault())
        val time = if (reminder.allDay) null else start.format(DateTimeFormatter.ofLocalizedTime(FormatStyle.SHORT))
        val kind = when (reminder.kind) {
            AgendaKind.BIRTHDAY -> context.getString(R.string.calendar_birthday)
            AgendaKind.TASK -> context.getString(R.string.calendar_task)
            AgendaKind.DOCUMENT -> context.getString(R.string.folks_runs_out)
            else -> null
        }
        val builder = NotificationCompat.Builder(context, CHANNEL)
            .setSmallIcon(R.drawable.ic_notification)
            // A discreet medication reminder has no title: it says only that there is one.
            .setContentTitle(if (reminder.kind == AgendaKind.MEDICATION) medicineTitle(context, reminder, whose) else reminder.title)
            .setContentText(listOfNotNull(kind, time, reminder.place.ifEmpty { null }).joinToString(" · "))
            .setWhen(reminder.startMs)
            .setCategory(if (reminder.kind == AgendaKind.TASK) NotificationCompat.CATEGORY_REMINDER else NotificationCompat.CATEGORY_EVENT)
            .setPriority(NotificationCompat.PRIORITY_HIGH)
            // On a locked phone only that there is something: the family's plans are nobody else's business.
            .setVisibility(NotificationCompat.VISIBILITY_PRIVATE)
            .setContentIntent(open)
            .setAutoCancel(true)
        if (reminder.kind == AgendaKind.TASK) {
            val done = Intent(context, ReminderReceiver::class.java)
                .setAction(ReminderReceiver.DONE).putExtra(ReminderReceiver.TASK, reminder.id).putExtra(ReminderReceiver.NOTIFICATION, id)
            builder.addAction(
                0, context.getString(R.string.tasks_do),
                PendingIntent.getBroadcast(context, id, done, PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_IMMUTABLE),
            )
        }
        if (reminder.kind == AgendaKind.MEDICATION) {
            for ((action, text) in listOf(ReminderReceiver.TAKEN to R.string.health_dose_taken, ReminderReceiver.SKIPPED to R.string.health_dose_skipped)) {
                val answer = Intent(context, ReminderReceiver::class.java)
                    .setAction(action).putExtra(ReminderReceiver.DOSE, reminder.key).putExtra(ReminderReceiver.NOTIFICATION, id)
                builder.addAction(
                    NotificationCompat.Action.Builder(0, context.getString(text), PendingIntent.getBroadcast(context, id, answer, PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_IMMUTABLE))
                        // Not from a locked phone that somebody else holds.
                        .setAuthenticationRequired(true).build(),
                )
            }
        }
        try {
            manager.notify(id, builder.build())
            if (reminder.kind == AgendaKind.TASK) News.rings(context, reminder.id)
        } catch (_: SecurityException) {
            // Taken back between the question and now.
        }
    }
}

/** Wakes for the next reminder, after a restart or a change of the clock, and when a task is ticked in its notification. */
class ReminderReceiver : BroadcastReceiver() {
    override fun onReceive(context: Context, intent: Intent) {
        val app = context.applicationContext as LaFamiliaApp
        val pending = goAsync()
        CoroutineScope(Dispatchers.IO).launch {
            try {
                when (intent.action) {
                    DONE -> finish(app, intent)
                    TAKEN -> answer(app, intent, taken = true)
                    SKIPPED -> answer(app, intent, taken = false)
                }
                Reminders.plan(app, app.core)
            } finally {
                pending.finish()
            }
        }
    }

    private fun finish(app: LaFamiliaApp, intent: Intent) {
        val task = intent.getStringExtra(TASK) ?: return
        val core = app.core
        try {
            val me = (core.status() as? Status.SignedIn)?.account?.personId ?: return
            val space = core.households().firstOrNull()?.sharedSpace ?: return
            core.completeTask(space, task, me, today())
            SyncWorker.soon(app)
        } catch (_: CoreException) {
            // Somebody was faster.
        }
        NotificationManagerCompat.from(app).cancel(intent.getIntExtra(NOTIFICATION, 0))
    }

    /** A dose taken or left out, right from its notification; the records stay locked for the screens. */
    private fun answer(app: LaFamiliaApp, intent: Intent, taken: Boolean) {
        val dose = intent.getStringExtra(DOSE) ?: return
        try {
            app.core.answerDose(dose, taken)
            SyncWorker.soon(app)
        } catch (_: CoreException) {
            // Not noted: the notification stays, so that nobody believes it was.
            return
        }
        NotificationManagerCompat.from(app).cancel(intent.getIntExtra(NOTIFICATION, 0))
    }

    companion object {
        const val TAKEN = "io.generalpawz.lafamilia.DOSE_TAKEN"
        const val SKIPPED = "io.generalpawz.lafamilia.DOSE_SKIPPED"
        const val DOSE = "dose"
        const val DONE = "io.generalpawz.lafamilia.TASK_DONE"
        const val TASK = "task"
        const val NOTIFICATION = "notification"
    }
}
