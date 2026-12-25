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

/** What a test wants on top of the calm half year: `running` (an attack since this morning) or `many` (painkillers on many recent days). */
var migraineScene: String = ""

private val ZONE = ZoneId.systemDefault().id

/** One attack of the half year: days ago, hour, minutes (0: never ended), pain, side, aura, ticks and the doses that followed (minutes after the start, medicine, answer). */
private class Past(
    val ago: Long, val hour: Int, val minutes: Int, val pain: Pain, val side: Side = Side.NOT_SAID, val aura: Said = Said.NOT_SAID, val nausea: Said = Said.NOT_SAID,
    val light: Said = Said.NOT_SAID, val ticks: List<String> = emptyList(), val headache: Boolean = false, val doses: List<Triple<Int, Int, Effect>> = emptyList(), val note: String = "",
)

/** Half a year of Ada's migraine diary, in the style a person who has two or three attacks a month keeps it. */
fun fillMigraine(core: Core, me: String) = runBlocking {
    val today = LocalDate.now()
    fun at(day: Long, hour: Int, minute: Int = 0) = today.minusDays(day).atTime(hour, minute).atZone(ZoneId.systemDefault()).toInstant().toEpochMilli()
    core.migraineTurnOn(me, today.minusDays(185).toString())
    val ibuprofen = core.saveMigraineMedicine(me, MigraineMedicineDraft("", "Ibuprofen", "400 mg", true))
    val triptan = core.saveMigraineMedicine(me, MigraineMedicineDraft("", "Sumatriptan", "50 mg", true))
    core.saveMigraineMedicine(me, MigraineMedicineDraft("", "Magnesium", "300 mg", false))
    val medicines = listOf(ibuprofen, triptan)
    val yes = Said.YES
    val past = listOf(
        Past(176, 8, 300, Pain.SEVERE, Side.LEFT, yes, yes, yes, listOf("stress"), doses = listOf(Triple(40, 0, Effect.BETTER), Triple(190, 1, Effect.FREE))),
        Past(161, 19, 190, Pain.MODERATE, Side.RIGHT, Said.NO, yes, yes, listOf("sleep"), doses = listOf(Triple(30, 0, Effect.NONE))),
        Past(142, 6, 560, Pain.SEVERE, Side.BOTH, yes, yes, yes, listOf("weather", "sleep"), doses = listOf(Triple(35, 1, Effect.FREE))),
        Past(127, 14, 260, Pain.MODERATE, Side.LEFT, Said.NO, Said.NO, yes, emptyList(), doses = listOf(Triple(45, 0, Effect.BETTER))),
        Past(118, 21, 120, Pain.MILD, Side.BOTH, headache = true, doses = listOf(Triple(20, 0, Effect.FREE))),
        Past(104, 7, 410, Pain.SEVERE, Side.RIGHT, yes, yes, yes, listOf("stress", "food"), doses = listOf(Triple(50, 1, Effect.BETTER))),
        Past(90, 17, 150, Pain.MODERATE, Side.LEFT, doses = listOf(Triple(25, 0, Effect.BETTER)), note = "Nach dem langen Tag am Bildschirm."),
        Past(77, 5, 480, Pain.SEVERE, Side.LEFT, yes, yes, yes, listOf("sleep", "alcohol"), doses = listOf(Triple(30, 1, Effect.FREE))),
        Past(63, 12, 200, Pain.MODERATE, Side.RIGHT, Said.NO, yes, Said.NO, listOf("weather"), doses = listOf(Triple(40, 0, Effect.NONE), Triple(150, 1, Effect.BETTER))),
        Past(52, 9, 270, Pain.MODERATE, Side.BOTH, doses = listOf(Triple(35, 0, Effect.BETTER))),
        Past(44, 20, 100, Pain.MILD, Side.RIGHT, headache = true),
        Past(33, 6, 520, Pain.SEVERE, Side.LEFT, yes, yes, yes, listOf("stress", "sleep"), doses = listOf(Triple(25, 1, Effect.FREE))),
        Past(21, 15, 180, Pain.MODERATE, Side.RIGHT, Said.NO, yes, yes, listOf("food"), doses = listOf(Triple(40, 0, Effect.BETTER))),
        Past(11, 7, 330, Pain.SEVERE, Side.LEFT, yes, yes, yes, listOf("stress"), doses = listOf(Triple(30, 1, Effect.FREE))),
        Past(4, 18, 140, Pain.MODERATE, Side.BOTH, doses = listOf(Triple(30, 0, Effect.NOT_SAID))),
    )
    for (each in past) {
        val start = at(each.ago, each.hour)
        core.saveMigraineAttack(
            me,
            AttackDraft(
                "", start, each.minutes.takeIf { it > 0 }?.let { start + it * 60_000L }, null, ZONE, each.headache, each.pain, each.side.takeIf { it != Side.NOT_SAID },
                each.aura.takeIf { it != Said.NOT_SAID }, each.nausea.takeIf { it != Said.NOT_SAID }, each.light.takeIf { it != Said.NOT_SAID }, null, each.ticks, each.note,
            ),
        )
        for ((after, medicine, effect) in each.doses) {
            core.saveMigraineDose(me, MigraineDoseDraft("", medicines[medicine], "", "", true, start + after * 60_000L, ZONE, effect))
        }
    }
    // One whose end nobody said.
    core.saveMigraineAttack(me, AttackDraft("", at(7, 8), null, null, ZONE, null, Pain.MODERATE, Side.LEFT, null, null, null, null, listOf("sleep"), ""))
    // A painkiller for some other headache, on its own.
    for (ago in listOf(150L, 97L, 70L, 26L, 17L, 9L)) core.saveMigraineDose(me, MigraineDoseDraft("", ibuprofen, "", "", true, at(ago, 10), ZONE, Effect.NOT_SAID))
    if (migraineScene == "many") {
        for (ago in listOf(1L, 3L, 5L, 7L, 8L, 10L, 13L, 14L, 16L, 18L, 20L, 22L)) core.saveMigraineDose(me, MigraineDoseDraft("", ibuprofen, "", "", true, at(ago, 11), ZONE, Effect.NOT_SAID))
    }
    if (migraineScene == "running") core.migraineStart(me, System.currentTimeMillis() - 95 * 60_000L, ZONE, false)
}
