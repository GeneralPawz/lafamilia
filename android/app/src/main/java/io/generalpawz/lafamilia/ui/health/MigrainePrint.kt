package io.generalpawz.lafamilia.ui.health

import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.unit.dp
import io.generalpawz.lafamilia.R
import io.generalpawz.lafamilia.today
import io.generalpawz.lafamilia.ui.Scope
import io.generalpawz.lafamilia.ui.kit.Choice
import io.generalpawz.lafamilia.ui.kit.Choices
import io.generalpawz.lafamilia.ui.kit.Look
import io.generalpawz.lafamilia.ui.kit.Sheet
import io.generalpawz.lafamilia.ui.kit.Space
import io.generalpawz.lafamilia.ui.kit.SwitchLine
import io.generalpawz.lafamilia.ui.member
import io.generalpawz.lafamilia.ui.loaded
import java.time.LocalDate
import java.time.YearMonth
import kotlinx.coroutines.launch

/** What goes on paper: how many months, and what is left out unless asked for. Both extras start off each time. */
@Composable
fun PrintSheet(scope: Scope, person: String, onDismiss: () -> Unit) {
    val context = LocalContext.current
    val work = rememberCoroutineScope()
    val holdsCycle = scope.loaded(person) { core, _ -> core.migraineCycleDays(person, today(), today()) != null } == true
    var months by rememberSaveable { mutableStateOf(3) }
    var notes by rememberSaveable { mutableStateOf(false) }
    var cycle by rememberSaveable { mutableStateOf(false) }
    val name = scope.member(person)?.name.orEmpty()
    Sheet(
        stringResource(R.string.health_migraine_print_title), onDismiss, save = stringResource(R.string.health_migraine_print_do),
        onSave = {
            work.launch {
                val to = LocalDate.now()
                // Whole months: the rows of the page count a month as a whole, so the range must not cut the first one.
                val from = YearMonth.from(to).minusMonths(months - 1L).atDay(1)
                val report = scope.model.read { core, _ -> core.migraineReport(person, from.toString(), to.toString(), System.currentTimeMillis(), here(), notes, cycle && holdsCycle) }
                if (report != null) printMigraine(context, report, name)
                onDismiss()
            }
        },
    ) {
        Text(stringResource(R.string.health_migraine_print_text), style = MaterialTheme.typography.bodyLarge)
        Choices(null) {
            for (each in listOf(3, 6, 12)) Choice(stringResource(R.string.health_migraine_range, each.toString()), months == each, { months = each }, Modifier.heightIn(min = 48.dp))
        }
        SwitchLine(stringResource(R.string.health_migraine_print_notes), notes, { notes = it })
        if (holdsCycle) SwitchLine(stringResource(R.string.health_migraine_print_cycle), cycle, { cycle = it })
        Text(stringResource(R.string.health_migraine_print_warning), style = MaterialTheme.typography.bodyMedium, color = Look.tones.inkSoft, modifier = Modifier.padding(top = Space.xs))
    }
}
