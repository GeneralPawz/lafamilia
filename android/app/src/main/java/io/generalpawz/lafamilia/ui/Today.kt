package io.generalpawz.lafamilia.ui

import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.lazy.LazyRow
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.Build
import androidx.compose.material.icons.filled.CloudOff
import androidx.compose.material.icons.filled.HourglassBottom
import androidx.compose.material.icons.filled.ProductionQuantityLimits
import androidx.compose.material.icons.outlined.WbSunny
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.layout.layout
import androidx.compose.ui.res.pluralStringResource
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.dp
import io.generalpawz.lafamilia.R
import io.generalpawz.lafamilia.core.MaintenanceState
import io.generalpawz.lafamilia.ui.family.NoteCard
import io.generalpawz.lafamilia.ui.kit.Avatar
import io.generalpawz.lafamilia.ui.kit.Badge
import io.generalpawz.lafamilia.ui.kit.Empty
import io.generalpawz.lafamilia.ui.kit.ListRow
import io.generalpawz.lafamilia.ui.kit.Look
import io.generalpawz.lafamilia.ui.kit.Mood
import io.generalpawz.lafamilia.ui.kit.Page
import io.generalpawz.lafamilia.ui.kit.Pill
import io.generalpawz.lafamilia.ui.kit.Space
import io.generalpawz.lafamilia.ui.kit.group
import io.generalpawz.lafamilia.ui.kit.section
import java.time.LocalDate
import java.time.LocalTime
import java.time.format.DateTimeFormatter
import java.time.format.FormatStyle

/** One thing that wants a look, and the screen that shows it. */
private class Hint(val section: String, val module: String, val icon: ImageVector, val text: String)

/** The day of the person who holds the phone. */
@Composable
fun Today(scope: Scope) {
    val state = scope.state
    val first = scope.account.name.trim().substringBefore(' ')
    val greeting = when (LocalTime.now().hour) {
        in 4..10 -> R.string.shell_morning
        in 11..17 -> R.string.shell_day
        else -> R.string.shell_evening
    }
    val due = state.jobs.count { it.state == MaintenanceState.DUE }
    val hints = listOfNotNull(
        Hint(
            "inventory_expiring", "inventory", Icons.Filled.HourglassBottom,
            pluralStringResource(R.plurals.stock_today_expiring, state.expiringSoon, state.expiringSoon.toString()),
        ).takeIf { state.expiringSoon > 0 },
        Hint(
            "inventory_low_stock", "inventory", Icons.Filled.ProductionQuantityLimits,
            pluralStringResource(R.plurals.stock_today_low, state.runningLow, state.runningLow.toString()),
        ).takeIf { state.runningLow > 0 },
        Hint(
            "home_maintenance", "home", Icons.Filled.Build,
            pluralStringResource(R.plurals.shell_jobs_due, due, due.toString()),
        ).takeIf { due > 0 },
    )
    val glance = stringResource(R.string.shell_glance)
    val board = stringResource(R.string.shell_board)

    Page(
        title = stringResource(greeting, first),
        subtitle = LocalDate.now().format(DateTimeFormatter.ofLocalizedDate(FormatStyle.FULL)),
        actions = {
            Avatar(
                scope.account.name,
                scope.account.personId,
                size = 48.dp,
                modifier = Modifier.clip(CircleShape).clickable { scope.nav.start(INBOX) },
            )
        },
    ) {
        if (state.online == false) {
            item(key = "offline") {
                Row(Modifier.fillMaxWidth().padding(bottom = Space.s)) {
                    Pill(stringResource(R.string.shell_offline_short), Mood.Warn, icon = Icons.Filled.CloudOff)
                }
            }
        }
        if (hints.isNotEmpty()) {
            section(glance)
            group(hints, key = { it.section }) { hint, shape ->
                ListRow(
                    hint.text,
                    shape = shape,
                    leading = { Badge(hint.icon, module = hint.module) },
                    onClick = { scope.nav.open(hint.section) },
                )
            }
        }
        if (state.notes.isNotEmpty()) {
            section(board)
            item(key = "notes") {
                // The notes run from edge to edge of the screen.
                LazyRow(
                    contentPadding = PaddingValues(horizontal = Space.page),
                    horizontalArrangement = Arrangement.spacedBy(10.dp),
                    modifier = Modifier.bleed(Space.page),
                ) {
                    items(state.notes.take(6), key = { it.id }) { note ->
                        NoteCard(note, lines = 5, onClick = { scope.nav.open("family_board") }, modifier = Modifier.width(232.dp))
                    }
                }
            }
        }
        if (hints.isEmpty() && state.notes.isEmpty()) {
            item(key = "quiet") {
                Empty(Icons.Outlined.WbSunny, stringResource(R.string.shell_all_quiet), stringResource(R.string.shell_all_quiet_text))
            }
        }
    }
}

/** Reaches over the page's margin on both sides. */
fun Modifier.bleed(margin: androidx.compose.ui.unit.Dp): Modifier = layout { measurable, constraints ->
    val extra = margin.roundToPx()
    val placeable = measurable.measure(constraints.copy(minWidth = 0, maxWidth = constraints.maxWidth + 2 * extra))
    layout(constraints.maxWidth, placeable.height) { placeable.place(-extra, 0) }
}
