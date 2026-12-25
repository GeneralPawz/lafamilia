package io.generalpawz.lafamilia.platform

import android.app.Notification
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
import io.generalpawz.lafamilia.core.EmergencyCard
import io.generalpawz.lafamilia.core.Status

/** The name of a blood group by the id the core uses; empty for none. */
fun bloodText(context: Context, id: String): String {
    val resource = if (id.isEmpty()) 0 else context.resources.getIdentifier("emergency_blood_$id", "string", context.packageName)
    return if (resource != 0) context.getString(resource) else ""
}

/**
 * The person's own emergency card on the lock screen of this phone: a silent
 * notification that shows everything also while the phone is locked. It is a
 * choice of its own, off until the person makes it here, and kept on this
 * phone only. It is made for one person in one household: whoever signs in
 * next has not made it.
 */
object EmergencyLock {
    private const val CHANNEL = "emergency"
    private const val STORE = "emergency"
    private const val FOR = "for"
    const val ID = 0x3E4

    private fun store(context: Context) = context.getSharedPreferences(STORE, Context.MODE_PRIVATE)

    @Synchronized
    fun isOn(context: Context): Boolean = store(context).contains(FOR)

    /** Who has the phone, and their household's space; `null` without a sign-in or a household. */
    private fun whose(core: Core): Pair<String, String>? {
        val me = (core.status() as? Status.SignedIn)?.account?.personId ?: return null
        return core.households().firstOrNull()?.let { me to it.sharedSpace }
    }

    @Synchronized
    fun set(context: Context, core: Core, on: Boolean) {
        val whose = try {
            if (on) whose(core) else null
        } catch (_: CoreException) {
            null
        }
        if (whose == null) return clear(context)
        store(context).edit().putString(FOR, "${whose.first} ${whose.second}").apply()
        refresh(context, core)
    }

    /**
     * Shows what the card says now. The choice ends with what it was made
     * for: the sign-in, the household, the card, or the leave to show
     * notifications. When the core does not answer, what stands there stays.
     */
    @Synchronized
    fun refresh(context: Context, core: Core) {
        val chosen = store(context).getString(FOR, null) ?: return
        val mine = try {
            whose(core)?.takeIf { (me, space) -> "$me $space" == chosen }?.let { (me, space) -> core.emergencyCards(space).firstOrNull { it.person == me } }
        } catch (_: CoreException) {
            return
        }
        val card = mine?.card
        if (card == null || !Reminders.allowed(context)) return clear(context)
        val manager = NotificationManagerCompat.from(context)
        manager.createNotificationChannel(
            NotificationChannel(CHANNEL, context.getString(R.string.nav_health_emergency), NotificationManager.IMPORTANCE_DEFAULT).apply {
                setSound(null, null)
                enableVibration(false)
                setShowBadge(false)
                lockscreenVisibility = Notification.VISIBILITY_PUBLIC
            },
        )
        val text = lines(context, card)
        val open = PendingIntent.getActivity(
            context, ID,
            Intent(context, MainActivity::class.java).putExtra(MainActivity.ROUTE, "health_emergency").addFlags(Intent.FLAG_ACTIVITY_NEW_TASK),
            PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_IMMUTABLE,
        )
        try {
            manager.notify(
                ID,
                NotificationCompat.Builder(context, CHANNEL)
                    .setSmallIcon(R.drawable.ic_notification)
                    .setContentTitle(context.getString(R.string.emergency_lock_title, mine.name))
                    .setContentText(text.first())
                    .setStyle(NotificationCompat.BigTextStyle().bigText(text.joinToString("\n")))
                    .setVisibility(NotificationCompat.VISIBILITY_PUBLIC)
                    .setOngoing(true)
                    .setOnlyAlertOnce(true)
                    .setShowWhen(false)
                    .setContentIntent(open)
                    .build(),
            )
        } catch (_: SecurityException) {
            // Taken back between the question and now.
        }
    }

    /** What somebody who helps reads, the most urgent first. A card always says something. */
    private fun lines(context: Context, card: EmergencyCard): List<String> = buildList {
        fun add(label: Int, text: String) {
            if (text.isNotEmpty()) add("${context.getString(label)}: $text")
        }
        add(R.string.emergency_allergies, card.allergies)
        add(R.string.emergency_medication, card.medication)
        add(R.string.emergency_conditions, card.conditions)
        add(R.string.emergency_blood, bloodText(context, card.blood))
        for (each in card.contacts) add(R.string.emergency_call, listOf(each.label, each.number).filter { it.isNotEmpty() }.joinToString(" "))
        add(R.string.emergency_doctor, card.doctor)
        add(R.string.emergency_note, card.note)
    }.ifEmpty { listOf("") }

    /** Takes it down and forgets the choice. */
    @Synchronized
    fun clear(context: Context) {
        store(context).edit().clear().apply()
        NotificationManagerCompat.from(context).cancel(ID)
    }
}
