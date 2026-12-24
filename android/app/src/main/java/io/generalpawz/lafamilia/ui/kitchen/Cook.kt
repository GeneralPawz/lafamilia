package io.generalpawz.lafamilia.ui.kitchen

import android.app.Activity
import android.content.Intent
import android.provider.AlarmClock
import android.view.WindowManager
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.foundation.pager.HorizontalPager
import androidx.compose.foundation.pager.rememberPagerState
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.filled.ArrowBack
import androidx.compose.material.icons.automirrored.filled.ArrowForward
import androidx.compose.material.icons.filled.Check
import androidx.compose.material.icons.filled.Close
import androidx.compose.material.icons.filled.Timer
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateMapOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import io.generalpawz.lafamilia.R
import io.generalpawz.lafamilia.core.StepView
import io.generalpawz.lafamilia.core.Take
import io.generalpawz.lafamilia.core.unitFor
import io.generalpawz.lafamilia.today
import io.generalpawz.lafamilia.ui.Scope
import io.generalpawz.lafamilia.ui.home.number
import io.generalpawz.lafamilia.ui.kit.Look
import io.generalpawz.lafamilia.ui.kit.MainButton
import io.generalpawz.lafamilia.ui.kit.RoundButton
import io.generalpawz.lafamilia.ui.kit.Sheet
import io.generalpawz.lafamilia.ui.kit.SideButton
import io.generalpawz.lafamilia.ui.kit.Space
import io.generalpawz.lafamilia.ui.kit.Stepper
import io.generalpawz.lafamilia.ui.kit.TitleFace
import io.generalpawz.lafamilia.ui.loaded
import kotlinx.coroutines.launch

/** Keeps the screen on while this is shown: hands are in the dough. */
@Composable
private fun StayAwake() {
    val window = (LocalContext.current as? Activity)?.window
    DisposableEffect(window) {
        window?.addFlags(WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON)
        onDispose { window?.clearFlags(WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON) }
    }
}

/**
 * Cooks a recipe step by step, in letters that are read from across the
 * kitchen. [at] is `recipe/meal/servings`, the meal being the planned one,
 * if any.
 */
@Composable
fun CookMode(scope: Scope, at: String) {
    val parts = at.split('/')
    val id = parts[0]
    val meal = parts.getOrNull(1)?.ifEmpty { null }
    val servings = parts.getOrNull(2)?.toDoubleOrNull()
    val recipe = scope.loaded(at) { core, space -> core.recipe(space, id, servings, today()) } ?: return
    // First what is needed, then the steps.
    val pager = rememberPagerState { recipe.steps.size + 1 }
    val coroutines = rememberCoroutineScope()
    var finishing by rememberSaveable { mutableStateOf(false) }
    StayAwake()
    Column(Modifier.fillMaxSize().statusBarsPadding()) {
        Row(Modifier.fillMaxWidth().padding(horizontal = Space.page, vertical = Space.m), verticalAlignment = Alignment.CenterVertically) {
            Column(Modifier.weight(1f)) {
                Text(recipe.title, style = MaterialTheme.typography.titleLarge, maxLines = 1)
                Text(
                    if (pager.currentPage == 0) stringResource(R.string.kitchen_get_ready) else stringResource(R.string.kitchen_step_of, pager.currentPage.toString(), recipe.steps.size.toString()),
                    style = MaterialTheme.typography.bodyMedium, color = Look.tones.inkSoft,
                )
            }
            RoundButton(Icons.Filled.Close, stringResource(R.string.shell_dismiss), { scope.nav.back() })
        }
        Row(Modifier.fillMaxWidth().padding(horizontal = Space.page), horizontalArrangement = Arrangement.spacedBy(4.dp)) {
            for (page in 0..recipe.steps.size) {
                Box(Modifier.weight(1f).height(5.dp).clip(CircleShape).background(if (page <= pager.currentPage) Look.tones.accent else Look.tones.line))
            }
        }
        HorizontalPager(pager, Modifier.weight(1f)) { page ->
            Column(Modifier.fillMaxSize().verticalScroll(rememberScrollState()).padding(horizontal = Space.xl, vertical = Space.xl)) {
                if (page == 0) Ingredients(recipe.ingredients, large = true) else Step(recipe.title, page, recipe.steps[page - 1])
            }
        }
        val last = pager.currentPage == recipe.steps.size
        Row(
            // The orb keeps its corner.
            Modifier.fillMaxWidth().padding(start = Space.page, end = 96.dp, bottom = 20.dp),
            horizontalArrangement = Arrangement.spacedBy(Space.s),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            if (pager.currentPage > 0) {
                RoundButton(Icons.AutoMirrored.Filled.ArrowBack, stringResource(R.string.kitchen_step_before), { coroutines.launch { pager.animateScrollToPage(pager.currentPage - 1) } })
            }
            MainButton(
                stringResource(if (last) R.string.kitchen_finished else R.string.kitchen_step_next),
                { if (last) finishing = true else coroutines.launch { pager.animateScrollToPage(pager.currentPage + 1) } },
                icon = if (last) Icons.Filled.Check else Icons.AutoMirrored.Filled.ArrowForward,
                modifier = Modifier.weight(1f),
            )
        }
    }
    if (finishing) FinishSheet(scope, id, meal, recipe.servings, onDismiss = { finishing = false })
}

@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun Step(title: String, number: Int, step: StepView) {
    val context = LocalContext.current
    Text(number.toString(), fontFamily = TitleFace, style = MaterialTheme.typography.displayLarge, color = Look.tones.accent)
    Text(step.text, style = MaterialTheme.typography.headlineSmall.copy(fontFamily = MaterialTheme.typography.bodyLarge.fontFamily, fontSize = 24.sp, lineHeight = 34.sp), modifier = Modifier.padding(top = Space.m))
    if (step.timers.isNotEmpty()) {
        FlowRow(Modifier.padding(top = Space.xl), horizontalArrangement = Arrangement.spacedBy(Space.s), verticalArrangement = Arrangement.spacedBy(Space.s)) {
            for (timer in step.timers) {
                val text = stringResource(R.string.kitchen_timer, durationText(timer.seconds.toInt()))
                SideButton(text, {
                    // The phone's own clock counts and rings, whatever else is on the screen.
                    val set = Intent(AlarmClock.ACTION_SET_TIMER)
                        .putExtra(AlarmClock.EXTRA_LENGTH, timer.seconds.toInt())
                        .putExtra(AlarmClock.EXTRA_MESSAGE, title)
                        .putExtra(AlarmClock.EXTRA_SKIP_UI, true)
                    runCatching { context.startActivity(set) }
                }, icon = Icons.Filled.Timer)
            }
        }
    }
}

@Composable
private fun durationText(seconds: Int): String =
    if (seconds % 60 != 0 && seconds < 600) stringResource(R.string.kitchen_seconds, seconds.toString()) else minutesText((seconds / 60).toUInt())

/** After cooking: what it took from the shelves, to be corrected if it was different. */
@Composable
private fun FinishSheet(scope: Scope, recipe: String, meal: String?, servings: Double, onDismiss: () -> Unit) {
    val takes = scope.loaded(recipe) { core, space -> core.takes(space, recipe, servings, today()) } ?: return
    val changed = remember { mutableStateMapOf<String, Double>() }
    val done = stringResource(R.string.kitchen_enjoy)
    Sheet(
        stringResource(R.string.kitchen_enjoy),
        onDismiss,
        save = stringResource(R.string.kitchen_book),
        onSave = {
            onDismiss()
            val take = takes.map { Take(it.item, changed[it.item] ?: it.quantity) }.filter { it.quantity > 0 }
            scope.model.change(done, onDone = { scope.nav.start("today") }) { core, space ->
                core.cook(space, recipe, servings, scope.account.personId, today(), meal, take)
            }
        },
    ) {
        Text(
            stringResource(if (takes.isEmpty()) R.string.kitchen_takes_none else R.string.kitchen_takes),
            style = MaterialTheme.typography.bodyLarge, color = Look.tones.inkSoft,
        )
        for (each in takes) {
            val now = changed[each.item] ?: each.quantity
            // Steps that suit the amount: grams by fifty, pieces by one.
            val by = if (each.quantity >= 100) 50.0 else if (each.quantity < 3 && each.unit in setOf("kg", "l")) 0.1 else 1.0
            Row(verticalAlignment = Alignment.CenterVertically) {
                Column(Modifier.weight(1f)) {
                    Text(each.name, style = MaterialTheme.typography.titleMedium)
                    Text(stringResource(R.string.kitchen_have, "${number(each.have)} ${unitFor(each.unit, each.have)}".trim()), style = MaterialTheme.typography.bodySmall, color = Look.tones.inkSoft)
                }
                Stepper(
                    "${number(now)} ${unitFor(each.unit, now)}".trim(), stringResource(R.string.stock_take), stringResource(R.string.stock_put),
                    onLess = { changed[each.item] = (now - by).coerceAtLeast(0.0) }.takeIf { now > 0 },
                    onMore = { changed[each.item] = (now + by).coerceAtMost(each.have) }.takeIf { now < each.have },
                )
            }
        }
    }
}
