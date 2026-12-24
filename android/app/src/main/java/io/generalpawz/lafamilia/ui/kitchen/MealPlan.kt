package io.generalpawz.lafamilia.ui.kitchen

import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.width
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.filled.KeyboardArrowLeft
import androidx.compose.material.icons.automirrored.filled.KeyboardArrowRight
import androidx.compose.material.icons.filled.Add
import androidx.compose.material.icons.filled.AddShoppingCart
import androidx.compose.material.icons.filled.BakeryDining
import androidx.compose.material.icons.filled.DinnerDining
import androidx.compose.material.icons.filled.Event
import androidx.compose.material.icons.filled.Icecream
import androidx.compose.material.icons.filled.LunchDining
import androidx.compose.material.icons.filled.Restaurant
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.unit.dp
import io.generalpawz.lafamilia.R
import io.generalpawz.lafamilia.core.MealDraft
import io.generalpawz.lafamilia.core.MealInfo
import io.generalpawz.lafamilia.core.MealSlot
import io.generalpawz.lafamilia.core.Need
import io.generalpawz.lafamilia.today
import io.generalpawz.lafamilia.ui.People
import io.generalpawz.lafamilia.ui.Scope
import io.generalpawz.lafamilia.ui.WhoPicker
import io.generalpawz.lafamilia.ui.dayText
import io.generalpawz.lafamilia.ui.home.number
import io.generalpawz.lafamilia.ui.kit.Badge
import io.generalpawz.lafamilia.ui.kit.Choice
import io.generalpawz.lafamilia.ui.kit.Choices
import io.generalpawz.lafamilia.ui.kit.Field
import io.generalpawz.lafamilia.ui.kit.ListRow
import io.generalpawz.lafamilia.ui.kit.Look
import io.generalpawz.lafamilia.ui.kit.Page
import io.generalpawz.lafamilia.ui.kit.PickLine
import io.generalpawz.lafamilia.ui.kit.RoundButton
import io.generalpawz.lafamilia.ui.kit.Sheet
import io.generalpawz.lafamilia.ui.kit.SideButton
import io.generalpawz.lafamilia.ui.kit.Space
import io.generalpawz.lafamilia.ui.kit.Stepper
import io.generalpawz.lafamilia.ui.kit.TitleFace
import io.generalpawz.lafamilia.ui.kit.groupShape
import io.generalpawz.lafamilia.ui.loaded
import io.generalpawz.lafamilia.ui.stock.DayPicker
import io.generalpawz.lafamilia.ui.weekdayText
import java.time.LocalDate
import java.time.format.DateTimeFormatter
import java.time.temporal.IsoFields
import java.util.Locale

@Composable
fun slotName(slot: MealSlot): String = stringResource(
    when (slot) {
        MealSlot.BREAKFAST -> R.string.kitchen_breakfast
        MealSlot.LUNCH -> R.string.kitchen_lunch
        MealSlot.DINNER -> R.string.kitchen_dinner
        MealSlot.SNACK -> R.string.kitchen_snack
    },
)

fun slotIcon(slot: MealSlot): ImageVector = when (slot) {
    MealSlot.BREAKFAST -> Icons.Filled.BakeryDining
    MealSlot.LUNCH -> Icons.Filled.LunchDining
    MealSlot.DINNER -> Icons.Filled.DinnerDining
    MealSlot.SNACK -> Icons.Filled.Icecream
}

/** A planned meal in a list. */
@Composable
fun MealRow(scope: Scope, meal: MealInfo, shape: androidx.compose.ui.graphics.Shape, onOpen: () -> Unit) = ListRow(
    meal.title,
    supporting = listOfNotNull(slotName(meal.slot), minutesText(meal.minutes).takeIf { meal.minutes > 0u }).joinToString(" · "),
    shape = shape,
    quiet = meal.done,
    leading = { Badge(slotIcon(meal.slot), module = "kitchen") },
    trailing = { People(scope, listOfNotNull(meal.cook)) },
    onClick = onOpen,
)

/** What there is to eat this week, and one button that buys what is missing for it. */
@Composable
fun MealPlan(scope: Scope) {
    val monday = remember { LocalDate.now().let { it.minusDays((it.dayOfWeek.value - 1).toLong()) } }
    var week by rememberSaveable { mutableIntStateOf(0) }
    val first = monday.plusWeeks(week.toLong())
    val meals = scope.loaded(first) { core, space -> core.meals(space, first.toString(), first.plusDays(6).toString()) }
    var editing by remember { mutableStateOf<MealInfo?>(null) }
    var adding by remember { mutableStateOf<String?>(null) }
    val short = DateTimeFormatter.ofPattern(android.text.format.DateFormat.getBestDateTimePattern(Locale.getDefault(), "dMMM"))
    val listName = stringResource(R.string.nav_lists_shopping)
    val added = stringResource(R.string.kitchen_added_missing)
    Page(
        stringResource(R.string.nav_kitchen_meal_plan),
        subtitle = stringResource(R.string.calendar_week_number, first.get(IsoFields.WEEK_OF_WEEK_BASED_YEAR).toString()) + " · ${first.format(short)} – ${first.plusDays(6).format(short)}",
        actions = {
            RoundButton(Icons.AutoMirrored.Filled.KeyboardArrowLeft, stringResource(R.string.kitchen_week_before), { week -= 1 })
            RoundButton(Icons.AutoMirrored.Filled.KeyboardArrowRight, stringResource(R.string.kitchen_week_after), { week += 1 })
        },
    ) {
        meals ?: return@Page
        for (i in 0L..6L) {
            val date = first.plusDays(i)
            val day = date.toString()
            val planned = meals.filter { it.day == day }
            item(key = day) {
                val now = date == LocalDate.now()
                val past = date.isBefore(LocalDate.now())
                Row(Modifier.fillMaxWidth().padding(bottom = Space.m)) {
                    Column(Modifier.width(52.dp).padding(top = Space.m), horizontalAlignment = Alignment.CenterHorizontally) {
                        Text(weekdayText(date.dayOfWeek.value), style = MaterialTheme.typography.labelMedium, color = if (now) Look.tones.accent else Look.tones.inkSoft)
                        Text(date.dayOfMonth.toString(), fontFamily = TitleFace, style = MaterialTheme.typography.titleLarge, color = if (now) Look.tones.accent else Look.tones.ink)
                    }
                    Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(3.dp)) {
                        planned.forEachIndexed { index, meal ->
                            MealRow(scope, meal, groupShape(index, planned.size + if (scope.canEdit && !past) 1 else 0)) { editing = meal }
                        }
                        if (scope.canEdit && !past) {
                            Row(
                                Modifier.fillMaxWidth().clickable { adding = day }.heightIn(min = 46.dp).padding(horizontal = Space.l),
                                verticalAlignment = Alignment.CenterVertically,
                                horizontalArrangement = Arrangement.spacedBy(Space.s),
                            ) {
                                Icon(Icons.Filled.Add, contentDescription = null, tint = Look.tones.accent)
                                Text(stringResource(R.string.kitchen_meal_add), style = MaterialTheme.typography.labelLarge, color = Look.tones.accent)
                            }
                        } else if (planned.isEmpty()) {
                            Box(Modifier.heightIn(min = 46.dp))
                        }
                    }
                }
            }
        }
        val needs = meals.filter { !it.done && it.recipe != null && it.day >= today() }.map { Need(it.recipe!!, it.servings) }
        if (needs.isNotEmpty() && scope.canEdit) {
            item(key = "shop") {
                SideButton(
                    stringResource(R.string.kitchen_shop_week),
                    {
                        scope.model.change(added) { core, space ->
                            core.addMissing(space, core.shoppingList(space, listName), needs, scope.account.personId, today())
                        }
                    },
                    icon = Icons.Filled.AddShoppingCart, wide = true,
                )
            }
        }
    }
    editing?.let { meal -> MealSheet(scope, meal, meal.day, meal.recipe, meal.title, meal.servings, above = null, onDismiss = { editing = null }) }
    adding?.let { day -> MealSheet(scope, null, day, null, "", null, above = null, onDismiss = { adding = null }) }
}

/** Plans a meal: a recipe, or just a word for it. */
@Composable
fun MealSheet(
    scope: Scope,
    meal: MealInfo?,
    onDay: String,
    recipe: String?,
    title: String,
    servings: Double?,
    above: (@Composable () -> Unit)?,
    onDismiss: () -> Unit,
) {
    var text by rememberSaveable { mutableStateOf(title) }
    var chosen by rememberSaveable { mutableStateOf(recipe) }
    var day by rememberSaveable { mutableStateOf(onDay) }
    var slot by rememberSaveable { mutableStateOf(meal?.slot ?: MealSlot.DINNER) }
    var people by rememberSaveable { mutableStateOf(servings ?: scope.household.members.size.coerceAtMost(8).toDouble()) }
    var cook by rememberSaveable { mutableStateOf(meal?.cook) }
    var picking by remember { mutableStateOf(false) }
    // Typing looks among the recipes; a tap takes one.
    val ideas = scope.loaded(text, chosen) { core, space -> if (chosen != null) emptyList() else core.recipes(space, text, null).take(6) }
    val deleted = stringResource(R.string.shell_deleted, title)
    Sheet(
        meal?.title ?: stringResource(R.string.kitchen_meal_new),
        onDismiss,
        save = stringResource(R.string.shell_save).takeIf { scope.canEdit },
        canSave = text.isNotBlank(),
        onSave = {
            onDismiss()
            val draft = MealDraft(meal?.id.orEmpty(), day, slot, chosen, if (chosen == null) text.trim() else "", people, cook)
            scope.model.change(onDone = { if (meal == null && scope.nav.section !in setOf("kitchen_meal_plan", "today")) scope.nav.open("kitchen_meal_plan") }) { core, space ->
                core.saveMeal(space, draft)
            }
        },
        onDelete = meal?.takeIf { scope.canEdit }?.let {
            {
                onDismiss()
                scope.model.change(deleted) { core, space -> core.deleteMeal(space, it.id) }
            }
        },
        above = above,
    ) {
        Field(text, { text = it; chosen = null }, stringResource(R.string.kitchen_meal_what), first = meal == null && recipe == null)
        if (!ideas.isNullOrEmpty()) {
            Choices(null) { for (idea in ideas) Choice(idea.title, chosen = false, onClick = { chosen = idea.id; text = idea.title }) }
        }
        if (meal != null && meal.recipe != null && !meal.done) {
            SideButton(stringResource(R.string.kitchen_cook_now), {
                onDismiss()
                scope.nav.open("kitchen_cook", "${meal.recipe}/${meal.id}/${meal.servings}")
            }, icon = Icons.Filled.Restaurant, wide = true)
        }
        PickLine(Icons.Filled.Event, stringResource(R.string.tasks_day), dayText(day), { picking = true })
        Choices(null) { for (each in MealSlot.entries) Choice(slotName(each), slot == each, { slot = each }, icon = slotIcon(each)) }
        Row(verticalAlignment = Alignment.CenterVertically) {
            Text(stringResource(R.string.kitchen_for), style = MaterialTheme.typography.bodyLarge, modifier = Modifier.weight(1f))
            Stepper(
                "${number(people)} ${stringResource(R.string.kitchen_servings)}", stringResource(R.string.kitchen_servings_less), stringResource(R.string.kitchen_servings_more),
                onLess = { people -= 1 }.takeIf { people > 1 }, onMore = { people += 1 },
            )
        }
        WhoPicker(scope, stringResource(R.string.kitchen_who_cooks), listOfNotNull(cook), stringResource(R.string.kitchen_nobody_yet), { cook = it.firstOrNull() }, single = true)
    }
    if (picking) DayPicker(day, onDismiss = { picking = false }) { day = it }
}
