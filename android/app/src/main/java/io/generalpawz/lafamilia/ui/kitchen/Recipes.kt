package io.generalpawz.lafamilia.ui.kitchen

import android.content.Intent
import android.net.Uri
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyRow
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.filled.MenuBook
import androidx.compose.material.icons.automirrored.filled.OpenInNew
import androidx.compose.material.icons.filled.AddShoppingCart
import androidx.compose.material.icons.filled.CalendarMonth
import androidx.compose.material.icons.filled.ContentPaste
import androidx.compose.material.icons.filled.Edit
import androidx.compose.material.icons.filled.Favorite
import androidx.compose.material.icons.filled.FavoriteBorder
import androidx.compose.material.icons.filled.Restaurant
import androidx.compose.material.icons.filled.Schedule
import androidx.compose.material.icons.filled.Search
import androidx.compose.material.icons.outlined.SoupKitchen
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.pluralStringResource
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.unit.dp
import io.generalpawz.lafamilia.MainActivity
import io.generalpawz.lafamilia.R
import io.generalpawz.lafamilia.core.AmountView
import io.generalpawz.lafamilia.core.IngredientDraft
import io.generalpawz.lafamilia.core.IngredientView
import io.generalpawz.lafamilia.core.Need
import io.generalpawz.lafamilia.core.RecipeCard
import io.generalpawz.lafamilia.core.RecipeDraft
import io.generalpawz.lafamilia.core.StockState
import io.generalpawz.lafamilia.core.unitFor
import io.generalpawz.lafamilia.today
import io.generalpawz.lafamilia.ui.Scope
import io.generalpawz.lafamilia.ui.bleed
import io.generalpawz.lafamilia.ui.home.number
import io.generalpawz.lafamilia.ui.kit.Card
import io.generalpawz.lafamilia.ui.kit.Choice
import io.generalpawz.lafamilia.ui.kit.Empty
import io.generalpawz.lafamilia.ui.kit.Field
import io.generalpawz.lafamilia.ui.kit.ListRow
import io.generalpawz.lafamilia.ui.kit.LocalPageMargin
import io.generalpawz.lafamilia.ui.kit.Look
import io.generalpawz.lafamilia.ui.kit.MainButton
import io.generalpawz.lafamilia.ui.kit.Mood
import io.generalpawz.lafamilia.ui.kit.Page
import io.generalpawz.lafamilia.ui.kit.Photo
import io.generalpawz.lafamilia.ui.kit.PhotoField
import io.generalpawz.lafamilia.ui.kit.PhotoViewer
import io.generalpawz.lafamilia.ui.kit.Pill
import io.generalpawz.lafamilia.ui.kit.ProgressRing
import io.generalpawz.lafamilia.ui.kit.Radius
import io.generalpawz.lafamilia.ui.kit.RoundButton
import io.generalpawz.lafamilia.ui.kit.Sheet
import io.generalpawz.lafamilia.ui.kit.SideButton
import io.generalpawz.lafamilia.ui.kit.Space
import io.generalpawz.lafamilia.ui.kit.Stepper
import io.generalpawz.lafamilia.ui.kit.TitleFace
import io.generalpawz.lafamilia.ui.kit.group
import io.generalpawz.lafamilia.ui.kit.section
import io.generalpawz.lafamilia.ui.loaded
import kotlinx.coroutines.launch

/** `45 Min.`, `1 Std. 20 Min.` */
@Composable
fun minutesText(minutes: UInt): String {
    val hours = (minutes / 60u).toString()
    val rest = (minutes % 60u).toString()
    return when {
        minutes < 60u -> stringResource(R.string.kitchen_minutes, rest)
        minutes % 60u == 0u -> stringResource(R.string.kitchen_hours, hours)
        else -> stringResource(R.string.kitchen_hours_minutes, hours, rest)
    }
}

/** A recipe in a list; the ring shows how much of it is in the house. */
@Composable
private fun RecipeRow(scope: Scope, card: RecipeCard, shape: androidx.compose.ui.graphics.Shape) {
    val share = if (card.ingredients == 0u) 0f else card.inStock.toInt() / card.ingredients.toFloat()
    ListRow(
        card.title,
        supporting = listOfNotNull(
            minutesText(card.minutes).takeIf { card.minutes > 0u },
            stringResource(R.string.kitchen_in_stock, card.inStock.toString(), card.ingredients.toString()).takeIf { card.ingredients > 0u },
        ).joinToString(" · "),
        shape = shape,
        leading = {
            ProgressRing(share, size = 48.dp, color = if (share >= 1f) Look.states.good.text else Look.tones.accent) {
                if (card.photo.isNotEmpty()) {
                    Photo(scope, card.photo, Modifier.size(34.dp).clip(CircleShape), longest = 160)
                } else {
                    Text(card.title.trim().take(1).uppercase(), fontFamily = TitleFace, style = MaterialTheme.typography.titleLarge)
                }
            }
        },
        trailing = {
            IconButton(onClick = { scope.model.change { core, space -> core.favouriteRecipe(space, card.id, !card.favourite) } }, enabled = scope.canEdit) {
                Icon(
                    if (card.favourite) Icons.Filled.Favorite else Icons.Filled.FavoriteBorder,
                    contentDescription = stringResource(if (card.favourite) R.string.kitchen_unfavourite else R.string.kitchen_favourite),
                    tint = if (card.favourite) Look.tones.accent else Look.tones.inkSoft,
                )
            }
        },
        onClick = { scope.nav.open("kitchen_recipes", card.id) },
    )
}

/** The household's recipes, or one of them. */
@Composable
fun Recipes(scope: Scope, at: String?) {
    if (at != null) {
        RecipePage(scope, at)
        return
    }
    var query by rememberSaveable { mutableStateOf("") }
    var tag by rememberSaveable { mutableStateOf<String?>(null) }
    val recipes = scope.loaded(query, tag) { core, space -> core.recipes(space, query, tag) }
    val tags = scope.loaded { core, space -> core.recipeTags(space) }.orEmpty()
    Page(stringResource(R.string.nav_kitchen_recipes)) {
        recipes ?: return@Page
        if (recipes.isEmpty() && query.isBlank() && tag == null) {
            item(key = "empty") {
                Empty(
                    Icons.AutoMirrored.Filled.MenuBook,
                    stringResource(R.string.kitchen_recipes_empty_title),
                    stringResource(R.string.kitchen_recipes_empty),
                    action = stringResource(R.string.kitchen_import_title).takeIf { scope.canEdit },
                    onAction = { scope.nav.open("kitchen_import") },
                )
            }
            return@Page
        }
        item(key = "search") { Field(query, { query = it }, stringResource(R.string.kitchen_search), leading = Icons.Filled.Search) }
        if (tags.isNotEmpty()) {
            item(key = "tags") {
                LazyRow(
                    contentPadding = PaddingValues(horizontal = LocalPageMargin.current),
                    horizontalArrangement = Arrangement.spacedBy(Space.s),
                    modifier = Modifier.bleed(LocalPageMargin.current).padding(top = Space.m),
                ) { items(tags, key = { it }) { each -> Choice(each, tag == each, { tag = if (tag == each) null else each }) } }
            }
        }
        item(key = "gap") { Box(Modifier.size(Space.m)) }
        group(recipes, key = { it.id }) { card, shape -> RecipeRow(scope, card, shape) }
        if (recipes.isEmpty()) item(key = "none") { Empty(Icons.Filled.Search, stringResource(R.string.stock_search_empty), stringResource(R.string.kitchen_none_found)) }
    }
}

/** What can be cooked from what is in the house, the fullest pot first. */
@Composable
fun Cookable(scope: Scope) {
    val meals = scope.loaded { core, space -> core.meals(space, today(), today()).filter { !it.done && it.recipe != null } }
    val recipes = scope.loaded { core, space ->
        core.recipes(space, "", null).filter { it.ingredients > 0u }.sortedByDescending { it.inStock.toInt() / it.ingredients.toFloat() }
    }
    val planned = stringResource(R.string.kitchen_planned_today)
    val all = stringResource(R.string.kitchen_everything_there)
    val almost = stringResource(R.string.kitchen_almost)
    val rest = stringResource(R.string.kitchen_needs_shopping)
    Page(stringResource(R.string.nav_kitchen_cook), subtitle = stringResource(R.string.kitchen_cook_text)) {
        recipes ?: return@Page
        if (recipes.isEmpty()) {
            item(key = "empty") {
                Empty(
                    Icons.Outlined.SoupKitchen, stringResource(R.string.kitchen_recipes_empty_title), stringResource(R.string.kitchen_recipes_empty),
                    action = stringResource(R.string.kitchen_import_title).takeIf { scope.canEdit }, onAction = { scope.nav.open("kitchen_import") },
                )
            }
        }
        if (!meals.isNullOrEmpty()) {
            section(planned)
            group(meals, key = { it.id }) { meal, shape ->
                ListRow(meal.title, supporting = slotName(meal.slot), shape = shape, onClick = { scope.nav.open("kitchen_cook", "${meal.recipe}/${meal.id}/${meal.servings}") }, trailing = { Pill(stringResource(R.string.kitchen_cook_now), Mood.Accent) })
            }
        }
        fun missing(card: RecipeCard) = (card.ingredients - card.inStock).toInt()
        for ((heading, some) in listOf(
            all to recipes.filter { missing(it) == 0 },
            almost to recipes.filter { missing(it) in 1..2 },
            rest to recipes.filter { missing(it) > 2 },
        )) {
            if (some.isEmpty()) continue
            section(heading)
            group(some, key = { it.id }) { card, shape -> RecipeRow(scope, card, shape) }
        }
    }
}

/** An amount as cooks write it: `1 ½ TL`, `200–250 g`. */
fun amount(amount: AmountView): String {
    val fraction = when {
        amount.den == 0u -> null
        amount.num == 0u -> amount.whole.toString()
        else -> {
            val part = when (amount.num to amount.den) {
                1u to 2u -> "½"
                1u to 3u -> "⅓"
                2u to 3u -> "⅔"
                1u to 4u -> "¼"
                3u to 4u -> "¾"
                else -> "${amount.num}/${amount.den}"
            }
            if (amount.whole == 0u) part else "${amount.whole} $part"
        }
    }
    val value = fraction ?: amount.value?.let { number(it) } ?: return amount.unit
    val range = amount.to?.let { "–${number(it)}" }.orEmpty()
    return listOf(value + range, unitFor(amount.unit, amount.to ?: amount.value ?: 1.0)).filter { it.isNotEmpty() }.joinToString(" ")
}

/** Ingredients with their amounts in a column of their own, and whether they are in the house. */
@Composable
fun Ingredients(ingredients: List<IngredientView>, large: Boolean = false) {
    var group: String? = null
    val style = if (large) MaterialTheme.typography.titleLarge else MaterialTheme.typography.bodyLarge
    Column(verticalArrangement = Arrangement.spacedBy(if (large) Space.m else Space.s)) {
        for (each in ingredients) {
            if (each.group != group && each.group.isNotEmpty()) {
                Text(each.group, style = MaterialTheme.typography.titleSmall, color = Look.tones.accent, modifier = Modifier.padding(top = Space.s))
            }
            group = each.group
            Row {
                Text(
                    amount(each.amount),
                    style = style, fontWeight = FontWeight(600), color = Look.tones.accent,
                    modifier = Modifier.width(if (large) 116.dp else 92.dp).padding(end = Space.m),
                )
                Column(Modifier.weight(1f)) {
                    Text(each.name, style = style)
                    if (each.note.isNotEmpty()) Text(each.note, style = MaterialTheme.typography.bodyMedium, color = Look.tones.inkSoft)
                }
                val (color, words) = when (each.stock) {
                    StockState.ENOUGH -> Look.states.good.text to R.string.kitchen_stock_enough
                    StockState.SOME -> Look.states.warn.text to R.string.kitchen_stock_some
                    StockState.NONE -> Look.tones.line to R.string.kitchen_stock_none
                    StockState.UNKNOWN -> Look.states.good.text.copy(alpha = 0.4f) to R.string.kitchen_stock_there
                }
                val said = stringResource(words)
                Box(
                    Modifier.padding(top = 7.dp).size(10.dp).clip(CircleShape).background(color).semantics { contentDescription = said },
                )
            }
        }
    }
}

/** One recipe, for as many people as there are today. */
@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun RecipePage(scope: Scope, id: String) {
    val context = LocalContext.current
    var servings by rememberSaveable(id) { mutableStateOf<Double?>(null) }
    val recipe = scope.loaded(id, servings) { core, space -> core.recipe(space, id, servings, today()) } ?: return
    var editing by remember { mutableStateOf<RecipeDraft?>(null) }
    var planning by remember { mutableStateOf(false) }
    var viewing by remember { mutableStateOf(false) }
    val coroutines = rememberCoroutineScope()
    val listName = stringResource(R.string.nav_lists_shopping)
    val added = stringResource(R.string.kitchen_added_missing)
    val steps = stringResource(R.string.kitchen_steps)
    val ingredients = stringResource(R.string.kitchen_ingredients)
    val lacking = recipe.ingredients.count { it.stock == StockState.NONE || it.stock == StockState.SOME }
    Page(
        recipe.title,
        actions = {
            if (scope.canEdit) {
                RoundButton(
                    if (recipe.favourite) Icons.Filled.Favorite else Icons.Filled.FavoriteBorder,
                    stringResource(if (recipe.favourite) R.string.kitchen_unfavourite else R.string.kitchen_favourite),
                    { scope.model.change { core, space -> core.favouriteRecipe(space, id, !recipe.favourite) } },
                )
                RoundButton(Icons.Filled.Edit, stringResource(R.string.shell_edit), {
                    coroutines.launch { editing = scope.model.read { core, space -> core.recipeDraft(space, id) } }
                })
            }
        },
    ) {
        if (recipe.photo.isNotEmpty()) {
            item(key = "photo") {
                val look = stringResource(R.string.shell_photo_open)
                Photo(
                    scope, recipe.photo,
                    Modifier
                        .padding(bottom = Space.m)
                        .fillMaxWidth()
                        .height(210.dp)
                        .clip(RoundedCornerShape(Radius.card))
                        .clickable(role = Role.Button, onClickLabel = look) { viewing = true },
                )
            }
        }
        item(key = "facts") {
            FlowRow(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(Space.s), verticalArrangement = Arrangement.spacedBy(Space.s)) {
                val minutes = recipe.prepMinutes + recipe.cookMinutes
                if (minutes > 0u) Pill(minutesText(minutes), icon = Icons.Filled.Schedule)
                if (recipe.cooked > 0u) Pill(pluralStringResource(R.plurals.kitchen_cooked, recipe.cooked.toInt(), recipe.cooked.toString()), icon = Icons.Filled.Restaurant)
                for (tag in recipe.tags) Pill(tag)
            }
        }
        if (recipe.note.isNotEmpty()) {
            item(key = "note") { Text(recipe.note, style = MaterialTheme.typography.bodyLarge, modifier = Modifier.fillMaxWidth().padding(top = Space.m)) }
        }
        item(key = "cook") {
            Column(Modifier.padding(top = Space.l), verticalArrangement = Arrangement.spacedBy(Space.s)) {
                MainButton(stringResource(R.string.kitchen_cook_now), { scope.nav.open("kitchen_cook", "$id//${recipe.servings}") }, icon = Icons.Filled.Restaurant)
                if (scope.canEdit) SideButton(stringResource(R.string.kitchen_plan_meal), { planning = true }, icon = Icons.Filled.CalendarMonth, wide = true)
            }
        }
        section(ingredients) {
            Stepper(
                "${number(recipe.servings)} ${recipe.servingsUnit.ifEmpty { stringResource(R.string.kitchen_servings) }}",
                less = stringResource(R.string.kitchen_servings_less),
                more = stringResource(R.string.kitchen_servings_more),
                onLess = { servings = (recipe.servings - 1).coerceAtLeast(1.0) }.takeIf { recipe.servings > 1 },
                onMore = { servings = recipe.servings + 1 },
            )
        }
        item(key = "ingredients") {
            Card { Box(Modifier.padding(Space.l)) { Ingredients(recipe.ingredients) } }
        }
        if (lacking > 0 && scope.canEdit) {
            item(key = "missing") {
                SideButton(
                    pluralStringResource(R.plurals.kitchen_add_missing, lacking, lacking.toString()),
                    {
                        scope.model.change(added) { core, space ->
                            core.addMissing(space, core.shoppingList(space, listName), listOf(Need(id, recipe.servings)), scope.account.personId, today())
                        }
                    },
                    icon = Icons.Filled.AddShoppingCart, wide = true, modifier = Modifier.padding(top = Space.s),
                )
            }
        }
        if (recipe.steps.isNotEmpty()) section(steps)
        for ((index, step) in recipe.steps.withIndex()) {
            item(key = step.id) {
                Row(Modifier.fillMaxWidth().padding(bottom = Space.l)) {
                    Text((index + 1).toString(), fontFamily = TitleFace, style = MaterialTheme.typography.headlineMedium, color = Look.tones.accent, modifier = Modifier.width(40.dp))
                    Text(step.text, style = MaterialTheme.typography.bodyLarge, modifier = Modifier.weight(1f).padding(top = 5.dp))
                }
            }
        }
        if (recipe.source.isNotEmpty()) {
            item(key = "source") {
                SideButton(
                    Uri.parse(recipe.source).host?.removePrefix("www.") ?: recipe.source,
                    { runCatching { context.startActivity(Intent(Intent.ACTION_VIEW, Uri.parse(recipe.source))) } },
                    icon = Icons.AutoMirrored.Filled.OpenInNew,
                )
            }
        }
    }
    if (viewing) PhotoViewer(scope, recipe.photo, onDismiss = { viewing = false })
    editing?.let { RecipeSheet(scope, it, above = null, onDismiss = { editing = null }) }
    if (planning) MealSheet(scope, null, today(), recipe = id, title = recipe.title, servings = recipe.servings, above = null, onDismiss = { planning = false })
}

/** Writes a recipe down: a line per ingredient, a paragraph per step, as in any cookbook. */
@Composable
fun RecipeSheet(scope: Scope, draft: RecipeDraft?, above: (@Composable () -> Unit)?, onDismiss: () -> Unit) {
    val new = draft == null || draft.id.isEmpty()
    var title by rememberSaveable { mutableStateOf(draft?.title.orEmpty()) }
    var servings by rememberSaveable { mutableStateOf(draft?.servings ?: 4.0) }
    var prep by rememberSaveable { mutableStateOf(draft?.prepMinutes?.takeIf { it > 0u }?.toString().orEmpty()) }
    var cook by rememberSaveable { mutableStateOf(draft?.cookMinutes?.takeIf { it > 0u }?.toString().orEmpty()) }
    var ingredients by rememberSaveable { mutableStateOf(draft?.ingredients?.joinToString("\n") { it.line }.orEmpty()) }
    var steps by rememberSaveable { mutableStateOf(draft?.steps?.joinToString("\n\n").orEmpty()) }
    var tags by rememberSaveable { mutableStateOf(draft?.tags?.joinToString(", ").orEmpty()) }
    var note by rememberSaveable { mutableStateOf(draft?.note.orEmpty()) }
    var photo by rememberSaveable { mutableStateOf(draft?.photo.orEmpty()) }
    val deleted = stringResource(R.string.shell_deleted, draft?.title.orEmpty())
    Sheet(
        stringResource(if (new) R.string.kitchen_recipe_new else R.string.kitchen_recipe_edit),
        onDismiss,
        save = stringResource(R.string.shell_save),
        canSave = title.isNotBlank(),
        onSave = {
            onDismiss()
            // A line that was there before keeps its record.
            val known = draft?.ingredients.orEmpty().filter { it.id.isNotEmpty() }.associate { it.line to it.id }.toMutableMap()
            val lines = ingredients.lines().map { it.trim() }.filter { it.isNotEmpty() }.map { IngredientDraft(known.remove(it).orEmpty(), it) }
            val saved = RecipeDraft(
                draft?.id.orEmpty(), title, note, servings, draft?.servingsUnit.orEmpty(),
                prep.toUIntOrNull() ?: 0u, cook.toUIntOrNull() ?: 0u,
                tags.split(',').map { it.trim() }.filter { it.isNotEmpty() }, draft?.source.orEmpty(), lines,
                steps.split(Regex("\n\\s*\n")).map { it.trim() }.filter { it.isNotEmpty() },
                photo,
            )
            var made: String? = null
            scope.model.change(onDone = { if (new) scope.nav.open("kitchen_recipes", made) }) { core, space -> made = core.saveRecipe(space, saved, scope.account.personId) }
        },
        onDelete = if (new) null else {
            {
                onDismiss()
                scope.nav.back()
                scope.model.change(deleted) { core, space -> core.deleteRecipe(space, draft!!.id) }
            }
        },
        above = above,
    ) {
        Field(title, { title = it }, stringResource(R.string.kitchen_recipe_title), first = draft == null)
        PhotoField(scope, photo, { photo = it })
        Row(verticalAlignment = Alignment.CenterVertically) {
            Text(stringResource(R.string.kitchen_for), style = MaterialTheme.typography.bodyLarge, modifier = Modifier.weight(1f))
            Stepper(
                "${number(servings)} ${stringResource(R.string.kitchen_servings)}", stringResource(R.string.kitchen_servings_less), stringResource(R.string.kitchen_servings_more),
                onLess = { servings -= 1 }.takeIf { servings > 1 }, onMore = { servings += 1 },
            )
        }
        Field(ingredients, { ingredients = it }, stringResource(R.string.kitchen_ingredients), lines = 5)
        Text(stringResource(R.string.kitchen_ingredients_hint), style = MaterialTheme.typography.bodySmall, color = Look.tones.inkSoft)
        Field(steps, { steps = it }, stringResource(R.string.kitchen_steps), lines = 5)
        Text(stringResource(R.string.kitchen_steps_hint), style = MaterialTheme.typography.bodySmall, color = Look.tones.inkSoft)
        Row(horizontalArrangement = Arrangement.spacedBy(Space.m)) {
            Field(prep, { prep = it.filter(Char::isDigit).take(4) }, stringResource(R.string.kitchen_prep), Modifier.weight(1f), keyboard = KeyboardType.Number, suffix = "min")
            Field(cook, { cook = it.filter(Char::isDigit).take(4) }, stringResource(R.string.kitchen_cooking), Modifier.weight(1f), keyboard = KeyboardType.Number, suffix = "min")
        }
        Field(tags, { tags = it }, stringResource(R.string.kitchen_tags))
        Field(note, { note = it }, stringResource(R.string.kitchen_note), lines = 2)
    }
}

/** Takes a recipe over from a web page. */
@Composable
fun Import(scope: Scope, at: String?) {
    val context = LocalContext.current
    val coroutines = rememberCoroutineScope()
    var address by rememberSaveable { mutableStateOf(at?.takeIf { it != MainActivity.NO_ADDRESS }.orEmpty()) }
    var busy by remember { mutableStateOf(false) }
    var found by remember { mutableStateOf<RecipeDraft?>(null) }
    fun fetch() {
        busy = true
        coroutines.launch {
            found = scope.model.read { core, _ -> core.importRecipe(address.trim()) }
            busy = false
        }
    }
    Page(stringResource(R.string.kitchen_import_title), subtitle = stringResource(R.string.kitchen_import_text)) {
        item(key = "address") {
            Column(Modifier.padding(top = Space.m), verticalArrangement = Arrangement.spacedBy(Space.m)) {
                if (at == MainActivity.NO_ADDRESS && address.isBlank()) Text(stringResource(R.string.kitchen_import_no_address), style = MaterialTheme.typography.bodyLarge, color = Look.tones.ink)
                Field(
                    address, { address = it }, stringResource(R.string.kitchen_address), keyboard = KeyboardType.Uri, enabled = !busy && scope.canEdit,
                    onEnter = { if (address.isNotBlank()) fetch() },
                    trailing = {
                        IconButton(onClick = {
                            val clip = context.getSystemService(android.content.ClipboardManager::class.java).primaryClip
                            clip?.getItemAt(0)?.coerceToText(context)?.toString()?.trim()?.let { address = it }
                        }) { Icon(Icons.Filled.ContentPaste, contentDescription = stringResource(R.string.kitchen_paste)) }
                    },
                )
                MainButton(stringResource(R.string.kitchen_import_do), ::fetch, enabled = address.isNotBlank() && !busy && scope.canEdit)
                if (busy) Box(Modifier.fillMaxWidth(), contentAlignment = Alignment.Center) { CircularProgressIndicator() }
                Text(stringResource(R.string.kitchen_import_hint), style = MaterialTheme.typography.bodyMedium, color = Look.tones.inkSoft)
                SideButton(stringResource(R.string.kitchen_write_self), { scope.nav.adding = "recipe" }, icon = Icons.Filled.Edit, wide = true, enabled = scope.canEdit)
            }
        }
    }
    found?.let { RecipeSheet(scope, it, above = null, onDismiss = { found = null }) }
}
