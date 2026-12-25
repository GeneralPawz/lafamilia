package io.generalpawz.lafamilia.ui

import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.filled.MenuBook
import androidx.compose.material.icons.automirrored.filled.StickyNote2
import androidx.compose.material.icons.filled.Bedtime
import androidx.compose.material.icons.filled.Build
import androidx.compose.material.icons.filled.Cake
import androidx.compose.material.icons.filled.Category
import androidx.compose.material.icons.filled.Checklist
import androidx.compose.material.icons.filled.Contacts
import androidx.compose.material.icons.filled.Description
import androidx.compose.material.icons.filled.DinnerDining
import androidx.compose.material.icons.filled.Event
import androidx.compose.material.icons.filled.FitnessCenter
import androidx.compose.material.icons.filled.Inventory2
import androidx.compose.material.icons.filled.MedicalServices
import androidx.compose.material.icons.filled.Medication
import androidx.compose.material.icons.filled.MeetingRoom
import androidx.compose.material.icons.filled.MonitorWeight
import androidx.compose.material.icons.filled.ShoppingCart
import androidx.compose.material.icons.filled.Psychology
import androidx.compose.material.icons.filled.Sick
import androidx.compose.material.icons.filled.Speed
import androidx.compose.material.icons.filled.TaskAlt
import androidx.compose.material.icons.filled.Vaccines
import androidx.compose.material.icons.filled.WbSunny
import androidx.compose.runtime.Composable
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.res.stringResource
import io.generalpawz.lafamilia.R
import io.generalpawz.lafamilia.core.ListKind
import io.generalpawz.lafamilia.today
import io.generalpawz.lafamilia.ui.calendar.BirthdaySheet
import io.generalpawz.lafamilia.ui.calendar.EventEditor
import io.generalpawz.lafamilia.ui.family.ContactSheet
import io.generalpawz.lafamilia.ui.family.DocumentSheet
import io.generalpawz.lafamilia.ui.family.NoteSheet
import io.generalpawz.lafamilia.ui.health.AttackSheet
import io.generalpawz.lafamilia.ui.health.CycleDaySheet
import io.generalpawz.lafamilia.ui.health.EpisodeSheet
import io.generalpawz.lafamilia.ui.health.MedicationSheet
import io.generalpawz.lafamilia.ui.health.SleepSheet
import io.generalpawz.lafamilia.ui.health.VaccinationSheet
import io.generalpawz.lafamilia.ui.health.VisitSheet
import io.generalpawz.lafamilia.ui.health.WeightSheet
import io.generalpawz.lafamilia.ui.health.WorkoutSheet
import io.generalpawz.lafamilia.ui.home.AddRoomSheet
import io.generalpawz.lafamilia.ui.home.JobSheet
import io.generalpawz.lafamilia.ui.home.ManualSheet
import io.generalpawz.lafamilia.ui.home.MeterSheet
import io.generalpawz.lafamilia.ui.kit.Choice
import io.generalpawz.lafamilia.ui.kit.LaFamiliaTheme
import io.generalpawz.lafamilia.ui.kit.Space
import io.generalpawz.lafamilia.ui.kitchen.MealSheet
import io.generalpawz.lafamilia.ui.kitchen.RecipeSheet
import io.generalpawz.lafamilia.ui.lists.ListSheet
import io.generalpawz.lafamilia.ui.lists.ShoppingSheet
import io.generalpawz.lafamilia.ui.lists.WishSheet
import io.generalpawz.lafamilia.ui.stock.BoxSheet
import io.generalpawz.lafamilia.ui.stock.Editing
import io.generalpawz.lafamilia.ui.stock.ItemSheet
import io.generalpawz.lafamilia.ui.tasks.RoutineSheet
import io.generalpawz.lafamilia.ui.tasks.TaskEditor

/** Something the button in the middle of the bar can make. */
private class Kind(val id: String, val module: String, val name: Int, val icon: ImageVector)

private val Kinds = listOf(
    Kind("task", "tasks", R.string.tasks_kind, Icons.Filled.TaskAlt),
    Kind("event", "calendar", R.string.calendar_kind, Icons.Filled.Event),
    Kind("note", "family", R.string.shell_note, Icons.AutoMirrored.Filled.StickyNote2),
    Kind("shopping", "lists", R.string.lists_kind_shopping_entry, Icons.Filled.ShoppingCart),
    Kind("meal", "kitchen", R.string.kitchen_meal_kind, Icons.Filled.DinnerDining),
    Kind("recipe", "kitchen", R.string.kitchen_recipe_kind, Icons.AutoMirrored.Filled.MenuBook),
    Kind("list", "lists", R.string.lists_kind_list, Icons.Filled.Checklist),
    Kind("routine", "tasks", R.string.tasks_routine_kind, Icons.Filled.WbSunny),
    Kind("birthday", "calendar", R.string.calendar_birthday, Icons.Filled.Cake),
    Kind("contact", "family", R.string.folks_contact_kind, Icons.Filled.Contacts),
    Kind("document", "family", R.string.folks_document_kind, Icons.Filled.Description),
    Kind("item", "inventory", R.string.stock_item, Icons.Filled.Category),
    Kind("box", "inventory", R.string.stock_box, Icons.Filled.Inventory2),
    Kind("room", "home", R.string.home_room, Icons.Filled.MeetingRoom),
    Kind("job", "home", R.string.home_maintenance_kind, Icons.Filled.Build),
    Kind("meter", "home", R.string.home_meter_kind, Icons.Filled.Speed),
    Kind("manual", "home", R.string.home_manual_kind, Icons.AutoMirrored.Filled.MenuBook),
)

/** Offered among the health screens only: elsewhere they would be in the way, and on show. */
private val HealthKinds = listOf(
    Kind("workout", "health", R.string.health_workout, Icons.Filled.FitnessCenter),
    Kind("weight", "health", R.string.health_weight, Icons.Filled.MonitorWeight),
    Kind("sleep", "health", R.string.health_sleep, Icons.Filled.Bedtime),
    Kind("episode", "health", R.string.health_episode, Icons.Filled.Sick),
    Kind("medication", "health", R.string.health_medication, Icons.Filled.Medication),
    Kind("visit", "health", R.string.health_visit, Icons.Filled.MedicalServices),
    Kind("vaccination", "health", R.string.health_vaccination, Icons.Filled.Vaccines),
    Kind("attack", "health", R.string.health_migraine_attack, Icons.Filled.Psychology),
)

/** What is most likely meant on a screen when somebody taps New. */
fun kindFor(scope: Scope, section: String): String = when (section) {
    "today" -> "task"
    "tasks_routines" -> "routine"
    "calendar_birthdays" -> "birthday"
    "lists_custom" -> "list"
    "family_contacts" -> "contact"
    "family_documents" -> "document"
    "lists_wishlists", "lists_gifts" -> if (scope.nav.argument != null) "wish" else "wishlist"
    "kitchen_meal_plan" -> "meal"
    "home_maintenance" -> "job"
    "home_meters" -> "meter"
    "home_manual" -> "manual"
    "health_illness" -> "episode"
    "health_cycle" -> "cycle"
    "health_migraine" -> "attack"
    else -> when (scope.state.moduleOf(section)) {
        "tasks" -> "task"
        "calendar" -> "event"
        "lists" -> "shopping"
        "kitchen" -> "recipe"
        "home" -> "room"
        "inventory" -> "item"
        "health" -> "workout"
        else -> "note"
    }
}

/**
 * Makes something new. What fits the open screen is chosen already; the
 * row at the top turns it into something else.
 */
@Composable
fun AddSheet(scope: Scope, kind: String) {
    val nav = scope.nav
    val close = { nav.adding = null }
    val module = (Kinds + HealthKinds).firstOrNull { it.id == kind }?.module ?: if (kind == "cycle") "health" else "lists"
    val here = scope.state.moduleOf(nav.section)
    val chooser: @Composable () -> Unit = {
        Row(
            Modifier.horizontalScroll(rememberScrollState()).padding(horizontal = Space.xl).padding(bottom = Space.l),
            horizontalArrangement = Arrangement.spacedBy(Space.s),
        ) {
            // The kinds of the open module come first.
            for (each in if (here == "health") HealthKinds else Kinds.sortedByDescending { it.module == here }) {
                Choice(stringResource(each.name), chosen = each.id == kind, onClick = { nav.adding = each.id }, icon = each.icon)
            }
        }
    }
    val person = nav.whose ?: scope.account.personId
    val place = nav.argument.takeIf { nav.section == "inventory_places" }
    LaFamiliaTheme(module) {
        when (kind) {
            "task" -> TaskEditor(scope, null, chooser, close)
            "shopping" -> ShoppingSheet(scope, chooser, close)
            "list" -> ListSheet(scope, null, ListKind.CUSTOM, chooser, close)
            "wishlist" -> ListSheet(scope, null, ListKind.WISHES, null, close)
            "wish" -> scope.nav.argument?.let { WishSheet(scope, it, null, null, close) }
            "meal" -> MealSheet(scope, null, scope.nav.day ?: today(), null, "", null, chooser, close)
            "recipe" -> RecipeSheet(scope, null, chooser, close)
            "routine" -> RoutineSheet(scope, null, chooser, close)
            "event" -> EventEditor(scope, null, 2, null, chooser, close)
            "birthday" -> BirthdaySheet(scope, null, chooser, close)
            "contact" -> ContactSheet(scope, null, chooser, close)
            "document" -> DocumentSheet(scope, null, chooser, close)
            "note" -> NoteSheet(scope, chooser, close)
            "item" -> ItemSheet(scope, Editing.New(place), chooser, close)
            "box" -> BoxSheet(scope, box = null, parent = place, chooser, close)
            "room" -> AddRoomSheet(scope, chooser, close)
            "job" -> JobSheet(scope, null, chooser, close)
            "meter" -> MeterSheet(scope, null, chooser, close)
            "manual" -> ManualSheet(scope, null, chooser, close)
            "workout" -> WorkoutSheet(scope, person, null, chooser, close)
            "weight" -> WeightSheet(scope, person, null, chooser, close)
            "sleep" -> SleepSheet(scope, person, null, chooser, close)
            "episode" -> EpisodeSheet(scope, person, null, chooser, close)
            "medication" -> MedicationSheet(scope, person, null, chooser, close)
            "visit" -> VisitSheet(scope, person, "", null, chooser, close)
            "vaccination" -> VaccinationSheet(scope, person, null, chooser, close)
            "cycle" -> CycleDaySheet(scope, person, today(), close)
            "attack" -> AttackSheet(scope, person, null, null, chooser, close)
        }
    }
}
