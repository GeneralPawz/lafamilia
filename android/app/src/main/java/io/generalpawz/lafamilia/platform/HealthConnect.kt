package io.generalpawz.lafamilia.platform

import android.content.Context
import androidx.health.connect.client.HealthConnectClient
import androidx.health.connect.client.permission.HealthPermission
import androidx.health.connect.client.records.ExerciseSessionRecord
import androidx.health.connect.client.records.Record
import androidx.health.connect.client.records.SleepSessionRecord
import androidx.health.connect.client.records.StepsRecord
import androidx.health.connect.client.records.WeightRecord
import androidx.health.connect.client.request.AggregateGroupByPeriodRequest
import androidx.health.connect.client.request.ReadRecordsRequest
import androidx.health.connect.client.time.TimeRangeFilter
import io.generalpawz.lafamilia.core.ImportedData
import io.generalpawz.lafamilia.core.ImportedEntry
import java.time.Instant
import java.time.LocalDate
import java.time.LocalDateTime
import java.time.Period
import kotlin.math.roundToInt
import kotlin.reflect.KClass

/**
 * What watches, scales and other apps have noted on this phone. It is only
 * read, only after the person has said yes to Android, and goes straight
 * into their sealed records: the core decides what is new.
 */
class HealthConnect(private val context: Context) {
    /** Part of Android since version 14; before that an app that may not be there. */
    val available: Boolean get() = HealthConnectClient.getSdkStatus(context) == HealthConnectClient.SDK_AVAILABLE

    private val client by lazy { HealthConnectClient.getOrCreate(context) }

    suspend fun allowed(): Set<String> = client.permissionController.getGrantedPermissions() intersect PERMISSIONS

    /** What was noted since [days] days ago, of the kinds that are [allowed]. */
    suspend fun read(days: Long): List<ImportedEntry> {
        val allowed = allowed()
        val from = LocalDate.now().minusDays(days).atStartOfDay()
        return buildList {
            if (permission(ExerciseSessionRecord::class) in allowed) {
                for (each in all(ExerciseSessionRecord::class, from)) {
                    val minutes = minutes(each.startTime, each.endTime)
                    if (minutes in 1..DAY) add(ImportedEntry(each.metadata.id, ImportedData.Workout(sport(each.exerciseType), each.startTime.toEpochMilli(), minutes.toUInt(), 0u, 0u)))
                }
            }
            if (permission(WeightRecord::class) in allowed) {
                for (each in all(WeightRecord::class, from)) {
                    val grams = each.weight.inGrams.roundToInt()
                    if (grams in 1_000..500_000) add(ImportedEntry(each.metadata.id, ImportedData.Weight(each.time.toEpochMilli(), grams.toUInt())))
                }
            }
            if (permission(SleepSessionRecord::class) in allowed) {
                for (each in all(SleepSessionRecord::class, from)) {
                    if (minutes(each.startTime, each.endTime) in 1..DAY) add(ImportedEntry(each.metadata.id, ImportedData.Sleep(each.startTime.toEpochMilli(), each.endTime.toEpochMilli())))
                }
            }
            if (permission(StepsRecord::class) in allowed) {
                // Health Connect adds up phone and watch without counting a step twice.
                val perDay = client.aggregateGroupByPeriod(
                    AggregateGroupByPeriodRequest(setOf(StepsRecord.COUNT_TOTAL), TimeRangeFilter.between(from, LocalDateTime.now()), Period.ofDays(1)),
                )
                for (each in perDay) {
                    val count = each.result[StepsRecord.COUNT_TOTAL] ?: continue
                    val day = each.startTime.toLocalDate().toString()
                    if (count in 1..200_000) add(ImportedEntry("steps-$day", ImportedData.Steps(day, count.toUInt())))
                }
            }
        }
    }

    private suspend fun <T : Record> all(kind: KClass<T>, from: LocalDateTime): List<T> = buildList {
        var page: String? = null
        do {
            val answer = client.readRecords(ReadRecordsRequest(kind, TimeRangeFilter.after(from), pageToken = page))
            addAll(answer.records)
            page = answer.pageToken
        } while (!page.isNullOrEmpty() && size < MOST)
    }

    private fun minutes(from: Instant, to: Instant): Int = ((to.toEpochMilli() - from.toEpochMilli()) / 60_000).toInt()

    companion object {
        /** Minutes of a day. */
        private const val DAY = 1440
        private const val MOST = 450

        private fun permission(kind: KClass<out Record>): String = HealthPermission.getReadPermission(kind)

        val PERMISSIONS: Set<String> = setOf(
            permission(ExerciseSessionRecord::class), permission(StepsRecord::class), permission(WeightRecord::class), permission(SleepSessionRecord::class),
        )

        private fun sport(type: Int): String = when (type) {
            ExerciseSessionRecord.EXERCISE_TYPE_WALKING -> "walk"
            ExerciseSessionRecord.EXERCISE_TYPE_RUNNING, ExerciseSessionRecord.EXERCISE_TYPE_RUNNING_TREADMILL -> "run"
            ExerciseSessionRecord.EXERCISE_TYPE_BIKING, ExerciseSessionRecord.EXERCISE_TYPE_BIKING_STATIONARY -> "cycle"
            ExerciseSessionRecord.EXERCISE_TYPE_SWIMMING_POOL, ExerciseSessionRecord.EXERCISE_TYPE_SWIMMING_OPEN_WATER -> "swim"
            ExerciseSessionRecord.EXERCISE_TYPE_STRENGTH_TRAINING, ExerciseSessionRecord.EXERCISE_TYPE_WEIGHTLIFTING, ExerciseSessionRecord.EXERCISE_TYPE_CALISTHENICS -> "strength"
            ExerciseSessionRecord.EXERCISE_TYPE_YOGA, ExerciseSessionRecord.EXERCISE_TYPE_PILATES, ExerciseSessionRecord.EXERCISE_TYPE_STRETCHING -> "yoga"
            ExerciseSessionRecord.EXERCISE_TYPE_SOCCER, ExerciseSessionRecord.EXERCISE_TYPE_BASKETBALL, ExerciseSessionRecord.EXERCISE_TYPE_VOLLEYBALL,
            ExerciseSessionRecord.EXERCISE_TYPE_HANDBALL, ExerciseSessionRecord.EXERCISE_TYPE_TENNIS, ExerciseSessionRecord.EXERCISE_TYPE_TABLE_TENNIS,
            ExerciseSessionRecord.EXERCISE_TYPE_BADMINTON,
            -> "ball"
            ExerciseSessionRecord.EXERCISE_TYPE_HIKING -> "hike"
            else -> "other"
        }
    }
}
