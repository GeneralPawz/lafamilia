package io.generalpawz.lafamilia.platform

import android.content.Context
import android.os.Build
import androidx.work.BackoffPolicy
import androidx.work.Constraints
import androidx.work.CoroutineWorker
import androidx.work.ExistingPeriodicWorkPolicy
import androidx.work.ExistingWorkPolicy
import androidx.work.NetworkType
import androidx.work.OneTimeWorkRequestBuilder
import androidx.work.OutOfQuotaPolicy
import androidx.work.PeriodicWorkRequestBuilder
import androidx.work.WorkManager
import androidx.work.WorkerParameters
import io.generalpawz.lafamilia.LaFamiliaApp
import io.generalpawz.lafamilia.core.CoreException
import io.generalpawz.lafamilia.core.Status
import java.util.concurrent.TimeUnit

/**
 * Syncs while the app is closed: now and then, and once soon after the app
 * went to the background with edits that had not reached the server. The
 * work is the core's [io.generalpawz.lafamilia.core.Core.sync]; this class
 * only decides when Android runs it.
 */
class SyncWorker(context: Context, params: WorkerParameters) : CoroutineWorker(context, params) {
    override suspend fun doWork(): Result {
        val core = (applicationContext as LaFamiliaApp).core
        return try {
            if (core.status() !is Status.SignedIn) return Result.success()
            core.sync()
            // What others planned rings on this phone too.
            Reminders.plan(applicationContext, core)
            News.tell(applicationContext, core)
            Widgets.update(applicationContext)
            Result.success()
        } catch (_: CoreException.Offline) {
            Result.retry()
        } catch (_: CoreException.SignInRequired) {
            // Nothing to do until somebody signs in; the next period looks again.
            Result.success()
        } catch (_: CoreException) {
            // Refused or failed for another reason; the periodic work tries again later.
            if (runAttemptCount < MAX_ATTEMPTS) Result.retry() else Result.failure()
        } finally {
            // Also when the sign-in has ended: then the card leaves the lock screen.
            EmergencyLock.refresh(applicationContext, core)
        }
    }

    companion object {
        private const val PERIODIC = "lafamilia-sync-periodic"
        internal const val SOON = "lafamilia-sync-soon"
        private const val MAX_ATTEMPTS = 5

        private fun online() = Constraints.Builder().setRequiredNetworkType(NetworkType.CONNECTED)

        /** Every 30 minutes (Android's shortest sensible period) while there is a network and the battery is not low. */
        fun schedule(context: Context) {
            val request = PeriodicWorkRequestBuilder<SyncWorker>(30, TimeUnit.MINUTES)
                .setConstraints(online().setRequiresBatteryNotLow(true).build())
                .setBackoffCriteria(BackoffPolicy.EXPONENTIAL, 1, TimeUnit.MINUTES)
                .build()
            WorkManager.getInstance(context)
                .enqueueUniquePeriodicWork(PERIODIC, ExistingPeriodicWorkPolicy.KEEP, request)
        }

        /** Stops all syncing in the background: for signing out. */
        fun cancel(context: Context) {
            val work = WorkManager.getInstance(context)
            work.cancelUniqueWork(PERIODIC)
            work.cancelUniqueWork(SOON)
        }

        /**
         * One sync as soon as there is a network, for edits still waiting when the
         * app leaves the screen. Expedited where Android lets work be (12 and up;
         * before that expedited work needs a notification, so it is plain work).
         */
        fun soon(context: Context) {
            val builder = OneTimeWorkRequestBuilder<SyncWorker>()
                .setConstraints(online().build())
                .setBackoffCriteria(BackoffPolicy.EXPONENTIAL, 30, TimeUnit.SECONDS)
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.S) {
                builder.setExpedited(OutOfQuotaPolicy.RUN_AS_NON_EXPEDITED_WORK_REQUEST)
            }
            WorkManager.getInstance(context)
                .enqueueUniqueWork(SOON, ExistingWorkPolicy.REPLACE, builder.build())
        }
    }
}
