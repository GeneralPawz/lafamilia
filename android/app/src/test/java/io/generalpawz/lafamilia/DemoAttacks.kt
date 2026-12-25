package io.generalpawz.lafamilia

import io.generalpawz.lafamilia.core.AttackDraft
import io.generalpawz.lafamilia.core.Core
import io.generalpawz.lafamilia.core.Effect
import io.generalpawz.lafamilia.core.MigraineDoseDraft
import io.generalpawz.lafamilia.core.MigraineMedicineDraft
import io.generalpawz.lafamilia.core.Pain
import io.generalpawz.lafamilia.core.Said
import io.generalpawz.lafamilia.core.Side
import java.time.LocalDate
import java.time.ZoneId
import kotlinx.coroutines.runBlocking

private const val MINUTE = 60_000L
private const val HOUR = 60 * MINUTE

/** One finished attack of the demo half year: how many days ago it began, at which hour, how long it lasted. */
private class PastAttack(val daysAgo: Long, val hour: Int, val hours: Long, val pain: Pain, val side: Side, val aura: Said, val nausea: Said, val took: String, val effect: Effect)

/**
 * A half year of Ada's migraine diary: three medicines and about fifteen
 * finished attacks, none within the last five days, so that a running attack
 * can be made beside them (see [startAttack]).
 */
fun fillAttacks(core: Core) = runBlocking {
    val me = "ada"
    val zone = ZoneId.systemDefault().id
    core.migraineTurnOn(me, LocalDate.now().minusDays(190).toString())
    val ibuprofen = core.saveMigraineMedicine(me, MigraineMedicineDraft("", "Ibuprofen", "400 mg", true))
    val triptan = core.saveMigraineMedicine(me, MigraineMedicineDraft("", "Sumatriptan", "50 mg", true))
    core.saveMigraineMedicine(me, MigraineMedicineDraft("", "Paracetamol", "500 mg", true))
    val medicine = mapOf("ibuprofen" to ibuprofen, "triptan" to triptan)
    val past = listOf(
        PastAttack(178, 7, 9, Pain.MODERATE, Side.LEFT, Said.NO, Said.YES, "ibuprofen", Effect.BETTER),
        PastAttack(160, 21, 11, Pain.SEVERE, Side.BOTH, Said.YES, Said.YES, "triptan", Effect.FREE),
        PastAttack(149, 14, 6, Pain.MILD, Side.RIGHT, Said.NO, Said.NO, "ibuprofen", Effect.FREE),
        PastAttack(131, 6, 14, Pain.SEVERE, Side.LEFT, Said.NO, Said.YES, "triptan", Effect.BETTER),
        PastAttack(122, 18, 5, Pain.MODERATE, Side.LEFT, Said.YES, Said.NO, "ibuprofen", Effect.BETTER),
        PastAttack(104, 9, 8, Pain.MODERATE, Side.RIGHT, Said.NO, Said.YES, "ibuprofen", Effect.NONE),
        PastAttack(97, 22, 10, Pain.SEVERE, Side.LEFT, Said.YES, Said.YES, "triptan", Effect.FREE),
        PastAttack(83, 12, 4, Pain.MILD, Side.BOTH, Said.NO, Said.NO, "ibuprofen", Effect.FREE),
        PastAttack(71, 5, 12, Pain.SEVERE, Side.LEFT, Said.NO, Said.YES, "triptan", Effect.BETTER),
        PastAttack(58, 16, 7, Pain.MODERATE, Side.RIGHT, Said.NO, Said.NO, "ibuprofen", Effect.BETTER),
        PastAttack(49, 8, 9, Pain.MODERATE, Side.LEFT, Said.YES, Said.YES, "ibuprofen", Effect.NONE),
        PastAttack(36, 19, 6, Pain.MILD, Side.LEFT, Said.NO, Said.NO, "ibuprofen", Effect.FREE),
        PastAttack(27, 7, 13, Pain.SEVERE, Side.BOTH, Said.NO, Said.YES, "triptan", Effect.BETTER),
        PastAttack(15, 13, 5, Pain.MODERATE, Side.RIGHT, Said.NO, Said.NO, "ibuprofen", Effect.BETTER),
        PastAttack(8, 6, 10, Pain.MODERATE, Side.LEFT, Said.YES, Said.YES, "triptan", Effect.FREE),
    )
    for (one in past) {
        val start = LocalDate.now().minusDays(one.daysAgo).atTime(one.hour, 20).atZone(ZoneId.systemDefault()).toInstant().toEpochMilli()
        core.saveMigraineAttack(
            me,
            AttackDraft("", start, start + one.hours * HOUR, false, zone, false, one.pain, one.side, one.aura, one.nausea, Said.NO, Said.NO, emptyList(), ""),
        )
        core.saveMigraineDose(me, MigraineDoseDraft("", medicine.getValue(one.took), "", "", true, start + 40 * MINUTE, zone, one.effect))
    }
}

/**
 * An attack that began [minutesAgo] minutes ago on this phone, its first dose
 * [doseAfter] minutes later (none for a negative number). Returns its key.
 */
fun startAttack(core: Core, minutesAgo: Long, doseAfter: Long = -1): String {
    val now = System.currentTimeMillis()
    val key = core.migraineStart("ada", now - minutesAgo * MINUTE, ZoneId.systemDefault().id, false)
    if (doseAfter >= 0) {
        val ibuprofen = core.migraineMedicines("ada").first { it.name == "Ibuprofen" }.id
        core.migraineTake(key, ibuprofen, now - (minutesAgo - doseAfter) * MINUTE, ZoneId.systemDefault().id)
    }
    return key
}
