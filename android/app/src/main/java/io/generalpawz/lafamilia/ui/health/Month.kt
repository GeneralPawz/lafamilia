package io.generalpawz.lafamilia.ui.health

import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.RowScope
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.width
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.filled.KeyboardArrowLeft
import androidx.compose.material.icons.automirrored.filled.KeyboardArrowRight
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import io.generalpawz.lafamilia.R
import io.generalpawz.lafamilia.ui.kit.Look
import io.generalpawz.lafamilia.ui.kit.RoundButton
import io.generalpawz.lafamilia.ui.kit.Space
import io.generalpawz.lafamilia.ui.weekdayText
import java.time.LocalDate
import java.time.YearMonth
import java.time.format.DateTimeFormatter
import java.time.format.TextStyle

/** The Monday on or before the first of [month]: where the grid of its weeks begins. */
internal fun gridStart(month: YearMonth): LocalDate = month.atDay(1).let { it.minusDays((it.dayOfWeek.value - 1).toLong()) }

/** How many days a grid of any month covers at most: six weeks. */
internal const val GRID_DAYS = 42

/**
 * The weeks of a month under its name and two arrows. What a day looks like
 * is the caller's: [cell] draws one inside the week's row and gives itself
 * the weight of a seventh.
 */
@Composable
internal fun MonthGrid(month: YearMonth, onMonth: (YearMonth) -> Unit, cell: @Composable RowScope.(LocalDate) -> Unit) {
    val first = gridStart(month)
    val weeks = if (first.plusDays(35).month == month.month) 6 else 5
    Column {
        Row(verticalAlignment = Alignment.CenterVertically) {
            Text(month.format(DateTimeFormatter.ofPattern("LLLL y")).replaceFirstChar { it.titlecase() }, style = MaterialTheme.typography.titleLarge, modifier = Modifier.weight(1f))
            RoundButton(Icons.AutoMirrored.Filled.KeyboardArrowLeft, stringResource(R.string.health_month_before), { onMonth(month.minusMonths(1)) }, size = 48.dp)
            Box(Modifier.width(Space.s))
            RoundButton(Icons.AutoMirrored.Filled.KeyboardArrowRight, stringResource(R.string.health_month_after), { onMonth(month.plusMonths(1)) }, size = 48.dp)
        }
        Row(Modifier.fillMaxWidth().padding(top = Space.s)) {
            // At large type a weekday gets one letter: "Wed" would be broken in two.
            val style = if (LocalDensity.current.fontScale > 1.3f) TextStyle.NARROW else TextStyle.SHORT
            for (day in 1..7) Text(weekdayText(day, style), style = MaterialTheme.typography.labelMedium, color = Look.tones.inkSoft, textAlign = TextAlign.Center, modifier = Modifier.weight(1f))
        }
        for (week in 0 until weeks) {
            Row(Modifier.fillMaxWidth()) {
                for (weekday in 0 until 7) cell(first.plusDays((week * 7 + weekday).toLong()))
            }
        }
    }
}
