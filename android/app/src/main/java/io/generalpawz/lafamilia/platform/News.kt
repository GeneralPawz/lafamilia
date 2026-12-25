package io.generalpawz.lafamilia.platform

import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.content.Context
import android.content.Intent
import androidx.core.app.NotificationCompat
import androidx.core.app.NotificationManagerCompat
import io.generalpawz.lafamilia.MainActivity
import io.generalpawz.lafamilia.R
import io.generalpawz.lafamilia.core.Core
import io.generalpawz.lafamilia.core.CoreException
import io.generalpawz.lafamilia.core.NewsItem
import io.generalpawz.lafamilia.core.NewsKind
import io.generalpawz.lafamilia.today
import java.time.LocalTime

/** Tells the person, after a sync in the background, what others have done that concerns them. What that is the core decides. */
object News {
    private const val CHANNEL = "news"

    fun tell(context: Context, core: Core) {
        if (!Reminders.allowed(context)) return
        try {
            val household = core.households().firstOrNull() ?: return
            for (item in core.news(household.sharedSpace, today(), LocalTime.now().hour.toUByte())) {
                show(context, item, household.members.firstOrNull { it.personId == item.by }?.name?.substringBefore(' '))
            }
        } catch (_: CoreException) {
            // No news then.
        }
    }

    private fun id(kind: NewsKind, what: String) = "$kind$what".hashCode()

    /** The task rings now: that it is new need not be said beside it. */
    fun rings(context: Context, task: String) = NotificationManagerCompat.from(context).cancel(id(NewsKind.TASK_GIVEN, task))

    private fun show(context: Context, item: NewsItem, by: String?) {
        val somebody = by ?: context.getString(R.string.folks_somebody)
        val (title, route) = when (item.kind) {
            NewsKind.TASK_GIVEN -> context.getString(R.string.shell_news_task) to "tasks_my_day"
            NewsKind.TO_CHECK -> context.getString(R.string.shell_news_check, somebody) to "inbox"
            NewsKind.NOTE_PINNED -> context.getString(R.string.shell_news_note, somebody) to "family_board"
        }
        val manager = NotificationManagerCompat.from(context)
        manager.createNotificationChannel(NotificationChannel(CHANNEL, context.getString(R.string.shell_news), NotificationManager.IMPORTANCE_DEFAULT))
        val id = id(item.kind, item.id)
        val open = PendingIntent.getActivity(
            context, id,
            Intent(context, MainActivity::class.java).putExtra(MainActivity.ROUTE, route).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK),
            PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_IMMUTABLE,
        )
        val text = item.title.ifEmpty { context.getString(R.string.shell_news_photo) }
        val notification = NotificationCompat.Builder(context, CHANNEL)
            .setSmallIcon(R.drawable.ic_notification)
            .setContentTitle(title)
            .setContentText(text)
            .setStyle(NotificationCompat.BigTextStyle().bigText(text))
            // On a locked phone only that there is something.
            .setVisibility(NotificationCompat.VISIBILITY_PRIVATE)
            .setContentIntent(open)
            .setAutoCancel(true)
            .build()
        try {
            manager.notify(id, notification)
        } catch (_: SecurityException) {
            // Taken back between the question and now.
        }
    }
}
