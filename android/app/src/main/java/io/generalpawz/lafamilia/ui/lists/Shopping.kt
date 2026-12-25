package io.generalpawz.lafamilia.ui.lists

import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.lazy.LazyListScope
import androidx.compose.foundation.lazy.LazyRow
import androidx.compose.foundation.lazy.items
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.filled.List
import androidx.compose.material.icons.filled.Add
import androidx.compose.material.icons.filled.Backpack
import androidx.compose.material.icons.filled.Celebration
import androidx.compose.material.icons.filled.CloudOff
import androidx.compose.material.icons.filled.Checklist
import androidx.compose.material.icons.filled.ContentCopy
import androidx.compose.material.icons.filled.Edit
import androidx.compose.material.icons.filled.Flight
import androidx.compose.material.icons.filled.Handyman
import androidx.compose.material.icons.filled.MoreHoriz
import androidx.compose.material.icons.filled.Movie
import androidx.compose.material.icons.filled.ProductionQuantityLimits
import androidx.compose.material.icons.filled.ShoppingCart
import androidx.compose.material.icons.outlined.ShoppingCart
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Shape
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.hapticfeedback.HapticFeedbackType
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalHapticFeedback
import androidx.compose.ui.res.pluralStringResource
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.text.style.TextDecoration
import androidx.compose.ui.unit.dp
import io.generalpawz.lafamilia.R
import io.generalpawz.lafamilia.core.EntryDraft
import io.generalpawz.lafamilia.core.EntryInfo
import io.generalpawz.lafamilia.core.ListDraft
import io.generalpawz.lafamilia.core.ListInfo
import io.generalpawz.lafamilia.core.ListKind
import io.generalpawz.lafamilia.core.ListView
import io.generalpawz.lafamilia.core.shopSections
import io.generalpawz.lafamilia.core.unitFor
import io.generalpawz.lafamilia.today
import io.generalpawz.lafamilia.ui.Scope
import io.generalpawz.lafamilia.ui.bleed
import io.generalpawz.lafamilia.ui.home.number
import io.generalpawz.lafamilia.ui.home.numberToEdit
import io.generalpawz.lafamilia.ui.home.typedNumber
import io.generalpawz.lafamilia.ui.kit.Badge
import io.generalpawz.lafamilia.ui.kit.CheckRing
import io.generalpawz.lafamilia.ui.kit.Choice
import io.generalpawz.lafamilia.ui.kit.Choices
import io.generalpawz.lafamilia.ui.kit.Empty
import io.generalpawz.lafamilia.ui.kit.Field
import io.generalpawz.lafamilia.ui.kit.ListRow
import io.generalpawz.lafamilia.ui.kit.LocalPageMargin
import io.generalpawz.lafamilia.ui.kit.Look
import io.generalpawz.lafamilia.ui.kit.MainButton
import io.generalpawz.lafamilia.ui.kit.Mood
import io.generalpawz.lafamilia.ui.kit.Page
import io.generalpawz.lafamilia.ui.kit.Pill
import io.generalpawz.lafamilia.ui.kit.ProgressRing
import io.generalpawz.lafamilia.ui.kit.RoundButton
import io.generalpawz.lafamilia.ui.kit.Sheet
import io.generalpawz.lafamilia.ui.kit.SideButton
import io.generalpawz.lafamilia.ui.kit.Space
import io.generalpawz.lafamilia.ui.kit.group
import io.generalpawz.lafamilia.ui.kit.section
import io.generalpawz.lafamilia.ui.loaded

/** The name of a part of the shop. */
@Composable
private fun sectionName(id: String): String {
    val context = LocalContext.current
    val resource = context.resources.getIdentifier("lists_section_$id", "string", context.packageName)
    return if (resource != 0) stringResource(resource) else id
}

fun listIcon(id: String): ImageVector = when (id) {
    "cart" -> Icons.Filled.ShoppingCart
    "bag" -> Icons.Filled.Backpack
    "travel" -> Icons.Filled.Flight
    "party" -> Icons.Filled.Celebration
    "tools" -> Icons.Filled.Handyman
    "films" -> Icons.Filled.Movie
    "check" -> Icons.Filled.Checklist
    else -> Icons.AutoMirrored.Filled.List
}

private val ListIcons = listOf("check", "bag", "travel", "party", "tools", "films", "list")

/** How much of it, in front of or behind its name: `500 g`, `3`. */
@Composable
fun amountText(quantity: Double?, unit: String): String =
    listOf(quantity?.let { number(it) }.orEmpty(), unitFor(unit, quantity ?: 1.0)).filter { it.isNotEmpty() }.joinToString(" ")

/** The shopping lists: what is missing, in the order of the shop. */
@Composable
fun Shopping(scope: Scope, at: String?) {
    val name = stringResource(R.string.nav_lists_shopping)
    val lists = scope.loaded { core, space -> core.lists(space, scope.account.personId).filter { it.kind == ListKind.SHOPPING } }
    // The list everybody has is made when it is first needed, the same on every phone.
    LaunchedEffect(lists) {
        if (lists != null && lists.isEmpty() && scope.canEdit) scope.model.change { core, space -> core.shoppingList(space, name) }
    }
    val all = lists ?: return
    val list = all.firstOrNull { it.id == at } ?: all.firstOrNull()
    if (list == null) {
        // A guest makes none: say so rather than show nothing.
        Page(name) {
            if (!scope.canEdit) item(key = "none") { Empty(Icons.Outlined.ShoppingCart, stringResource(R.string.lists_nothing_open), stringResource(R.string.lists_shopping_none)) }
        }
        return
    }
    val view = scope.loaded(list.id) { core, space -> core.list(space, list.id) } ?: return
    var editing by remember { mutableStateOf<EntryInfo?>(null) }
    var editingList by remember { mutableStateOf(false) }
    val low = scope.state.runningLow
    val names = view.open.associate { it.section to sectionName(it.section) }
    val inCart = stringResource(R.string.lists_in_cart)
    val finished = stringResource(R.string.lists_finished)
    val open = view.open.sumOf { it.entries.size }
    Page(
        list.name,
        subtitle = if (open == 0) stringResource(R.string.lists_nothing_open) else pluralStringResource(R.plurals.lists_open, open, open.toString()),
        actions = { if (scope.canEdit) RoundButton(Icons.Filled.Edit, stringResource(R.string.shell_edit), { editingList = true }) },
    ) {
        if (all.size > 1) {
            item(key = "lists") {
                LazyRow(
                    contentPadding = PaddingValues(horizontal = LocalPageMargin.current),
                    horizontalArrangement = Arrangement.spacedBy(Space.s),
                    modifier = Modifier.bleed(LocalPageMargin.current).padding(bottom = Space.m),
                ) {
                    items(all, key = { it.id }) { each -> Choice(each.name, each.id == list.id, { scope.nav.start("lists_shopping"); scope.nav.open("lists_shopping", each.id) }) }
                }
            }
        }
        // In the shop the phone may have no network: what is typed is kept and goes on later, and this says so.
        if (scope.state.online == false) {
            item(key = "offline") {
                Row(Modifier.fillMaxWidth().padding(bottom = Space.s)) {
                    Pill(stringResource(R.string.shell_offline_short), Mood.Warn, icon = Icons.Filled.CloudOff)
                }
            }
        }
        if (scope.canEdit) item(key = "add") { AddLine(scope, view) }
        if (low > 0 && scope.canEdit) {
            item(key = "low") {
                SideButton(
                    pluralStringResource(R.plurals.lists_add_low, low, low.toString()),
                    { scope.model.change { core, space -> core.addLowStock(space, list.id, scope.account.personId, today()) } },
                    icon = Icons.Filled.ProductionQuantityLimits, wide = true, modifier = Modifier.padding(top = Space.m),
                )
            }
        }
        for (part in view.open) {
            section(names.getValue(part.section), key = "section-${part.section}")
            entries(scope, part.entries, onEdit = { editing = it })
        }
        if (view.done.isNotEmpty()) {
            section(inCart, key = "done")
            entries(scope, view.done, onEdit = { editing = it })
            if (scope.canEdit) {
                item(key = "finish") {
                    MainButton(
                        stringResource(R.string.lists_finish),
                        { scope.model.change(finished) { core, space -> core.finishShopping(space, list.id, scope.account.personId) } },
                        Modifier.padding(top = Space.l),
                    )
                }
            }
        }
        if (open == 0 && view.done.isEmpty()) {
            item(key = "empty") { Empty(Icons.Outlined.ShoppingCart, stringResource(R.string.lists_shopping_empty_title), stringResource(R.string.lists_shopping_empty)) }
        }
    }
    editing?.let { EntrySheet(scope, view.info, it, onDismiss = { editing = null }) }
    if (editingList) ListSheet(scope, list, ListKind.SHOPPING, onDismiss = { editingList = false })
}

/** One line to write things down, one after the other; what is bought often is a tap away. */
@Composable
private fun AddLine(scope: Scope, view: ListView, first: Boolean = false) {
    var line by rememberSaveable { mutableStateOf("") }
    val list = view.info.id
    val ideas = scope.loaded(list, line) { core, space -> core.suggestions(space, list, line, 8u) }
    fun add(text: String) {
        if (text.isBlank()) return
        scope.model.change { core, space -> core.addQuick(space, list, text, scope.account.personId) }
        line = ""
    }
    Column(verticalArrangement = Arrangement.spacedBy(Space.s)) {
        Field(
            line,
            { line = it },
            stringResource(if (view.info.kind == ListKind.SHOPPING) R.string.lists_add_hint else R.string.lists_add_any),
            keepOpen = true,
            first = first,
            onEnter = { add(line) },
            trailing = { IconButton(onClick = { add(line) }, enabled = line.isNotBlank()) { Icon(Icons.Filled.Add, contentDescription = stringResource(R.string.lists_add)) } },
        )
        if (!ideas.isNullOrEmpty()) {
            LazyRow(
                contentPadding = PaddingValues(horizontal = LocalPageMargin.current),
                horizontalArrangement = Arrangement.spacedBy(Space.s),
                modifier = Modifier.bleed(LocalPageMargin.current),
            ) { items(ideas, key = { it }) { idea -> Choice(idea, chosen = false, onClick = { add(idea) }, icon = Icons.Filled.Add) } }
        }
    }
}

/** Writes things on the shopping list from anywhere in the app. */
@Composable
fun ShoppingSheet(scope: Scope, above: @Composable () -> Unit, onDismiss: () -> Unit) {
    val name = stringResource(R.string.nav_lists_shopping)
    var made by remember { mutableStateOf<String?>(null) }
    LaunchedEffect(Unit) { made = scope.model.read { core, space -> core.shoppingList(space, name) } }
    val list = made
    val view = if (list == null) null else scope.loaded(list) { core, space -> core.list(space, list) }
    Sheet(stringResource(R.string.lists_what_missing), onDismiss, save = stringResource(R.string.shell_done), onSave = onDismiss, above = above) {
        view ?: return@Sheet
        AddLine(scope, view, first = true)
        // What is on the list, as a reassurance.
        val latest = view.open.flatMap { it.entries }
        Text(
            if (latest.isEmpty()) stringResource(R.string.lists_nothing_open) else latest.joinToString(", ") { it.name },
            style = MaterialTheme.typography.bodyLarge, color = Look.tones.inkSoft,
        )
    }
}

private fun LazyListScope.entries(scope: Scope, entries: List<EntryInfo>, onEdit: (EntryInfo) -> Unit) =
    group(entries, key = { it.id }) { entry, shape -> EntryRow(scope, entry, shape) { onEdit(entry) } }

/** A thing on a list. The whole row ticks it: in the shop there is one hand free. */
@Composable
private fun EntryRow(scope: Scope, entry: EntryInfo, shape: Shape, onEdit: () -> Unit) {
    val done = entry.doneAt != null
    val haptics = LocalHapticFeedback.current
    val tick = {
        haptics.performHapticFeedback(HapticFeedbackType.LongPress)
        scope.model.change { core, space -> core.tickEntry(space, entry.id, scope.account.personId, !done) }
    }
    Row(
        Modifier
            .fillMaxWidth()
            .clip(shape)
            .background(Look.tones.surface)
            .clickable(enabled = scope.canEdit, role = Role.Checkbox, onClick = tick)
            .heightIn(min = 58.dp)
            .padding(start = Space.s),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        CheckRing(done, entry.name, tick.takeIf { scope.canEdit })
        Column(Modifier.weight(1f).padding(horizontal = Space.s, vertical = Space.s)) {
            Text(
                entry.name,
                style = MaterialTheme.typography.titleMedium,
                color = if (done) Look.tones.inkSoft else Look.tones.ink,
                textDecoration = if (done) TextDecoration.LineThrough else null,
            )
            if (entry.note.isNotEmpty()) Text(entry.note, style = MaterialTheme.typography.bodyMedium, color = Look.tones.inkSoft)
        }
        val amount = amountText(entry.quantity, entry.unit)
        if (amount.isNotEmpty()) Text(amount, style = MaterialTheme.typography.titleMedium, color = if (done) Look.tones.inkSoft else Look.tones.accent)
        IconButton(onClick = onEdit) { Icon(Icons.Filled.MoreHoriz, contentDescription = stringResource(R.string.shell_edit), tint = Look.tones.inkSoft) }
    }
}

@Composable
private fun EntrySheet(scope: Scope, list: ListInfo, entry: EntryInfo, onDismiss: () -> Unit) {
    var name by rememberSaveable { mutableStateOf(entry.name) }
    var quantity by rememberSaveable { mutableStateOf(entry.quantity?.let { numberToEdit(it, 3) }.orEmpty()) }
    var unit by rememberSaveable { mutableStateOf(entry.unit) }
    var note by rememberSaveable { mutableStateOf(entry.note) }
    var section by rememberSaveable { mutableStateOf(entry.section) }
    val amount = typedNumber(quantity)
    val deleted = stringResource(R.string.shell_deleted, entry.name)
    Sheet(
        entry.name,
        onDismiss,
        save = stringResource(R.string.shell_save).takeIf { scope.canEdit },
        canSave = name.isNotBlank() && (quantity.isBlank() || (amount != null && amount > 0)),
        onSave = {
            onDismiss()
            val draft = EntryDraft(entry.id, list.id, name, amount, unit, note, entry.link, entry.price, entry.stars, section, entry.item, entry.by)
            scope.model.change { core, space -> core.saveEntry(space, draft) }
        },
        onDelete = {
            onDismiss()
            scope.model.change(deleted) { core, space -> core.deleteEntry(space, entry.id) }
        }.takeIf { scope.canEdit },
    ) {
        Field(name, { name = it }, stringResource(R.string.lists_entry_name))
        Row(horizontalArrangement = Arrangement.spacedBy(Space.m)) {
            Field(quantity, { quantity = it }, stringResource(R.string.lists_quantity), Modifier.weight(1f), keyboard = KeyboardType.Decimal)
            Field(unit, { unit = it.take(12) }, stringResource(R.string.lists_unit), Modifier.weight(1f))
        }
        Field(note, { note = it }, stringResource(R.string.lists_note))
        if (list.kind == ListKind.SHOPPING) {
            Choices(stringResource(R.string.lists_section)) {
                for (each in remember { shopSections() }) Choice(sectionName(each), section == each, { section = each })
            }
        }
    }
}

/** Every other list: packing, films to see, what the cellar still needs. */
@Composable
fun CustomLists(scope: Scope, at: String?) {
    if (at != null) {
        CustomList(scope, at)
        return
    }
    val lists = scope.loaded { core, space -> core.lists(space, scope.account.personId).filter { it.kind == ListKind.CUSTOM } }
    Page(stringResource(R.string.nav_lists_custom)) {
        lists ?: return@Page
        if (lists.isEmpty()) {
            item(key = "empty") {
                Empty(
                    Icons.Filled.Checklist,
                    stringResource(R.string.lists_custom_empty_title),
                    stringResource(R.string.lists_custom_empty),
                    action = stringResource(R.string.lists_new).takeIf { scope.canEdit },
                    onAction = { scope.nav.adding = "list" },
                )
            }
        }
        group(lists, key = { it.id }) { list, shape ->
            val all = (list.open + list.done).toInt()
            ListRow(
                list.name,
                supporting = if (all == 0) stringResource(R.string.lists_empty) else stringResource(R.string.tasks_progress, list.done.toString(), all.toString()),
                shape = shape,
                leading = { Badge(listIcon(list.icon)) },
                trailing = { if (all > 0) ProgressRing(list.done.toInt() / all.toFloat(), size = 34.dp) },
                onClick = { scope.nav.open("lists_custom", list.id) },
            )
        }
    }
}

@Composable
private fun CustomList(scope: Scope, id: String) {
    val view = scope.loaded(id) { core, space -> core.list(space, id) } ?: return
    var editing by remember { mutableStateOf<EntryInfo?>(null) }
    var editingList by remember { mutableStateOf(false) }
    val done = stringResource(R.string.tasks_done_title)
    val copyName = stringResource(R.string.lists_copy_name, view.info.name)
    Page(
        view.info.name,
        subtitle = stringResource(R.string.tasks_progress, view.info.done.toString(), (view.info.open + view.info.done).toString()),
        actions = {
            if (scope.canEdit) {
                RoundButton(Icons.Filled.ContentCopy, stringResource(R.string.lists_copy), {
                    var made: String? = null
                    scope.model.change(onDone = { scope.nav.open("lists_custom", made) }) { core, space -> made = core.copyList(space, id, copyName) }
                })
                RoundButton(Icons.Filled.Edit, stringResource(R.string.shell_edit), { editingList = true })
            }
        },
    ) {
        if (scope.canEdit) item(key = "add") { Box(Modifier.padding(bottom = Space.m)) { AddLine(scope, view) } }
        for (part in view.open) entries(scope, part.entries, onEdit = { editing = it })
        if (view.done.isNotEmpty()) {
            section(done, key = "done")
            entries(scope, view.done, onEdit = { editing = it })
        }
    }
    editing?.let { EntrySheet(scope, view.info, it, onDismiss = { editing = null }) }
    if (editingList) ListSheet(scope, view.info, ListKind.CUSTOM, onDismiss = { editingList = false })
}

/** Names a list and gives it an icon; [list] `null` makes one. */
@Composable
fun ListSheet(scope: Scope, list: ListInfo?, kind: ListKind, above: (@Composable () -> Unit)? = null, onDismiss: () -> Unit) {
    var name by rememberSaveable { mutableStateOf(list?.name.orEmpty()) }
    var icon by rememberSaveable { mutableStateOf(list?.icon ?: "check") }
    var type by rememberSaveable { mutableStateOf(list?.kind ?: kind) }
    val deleted = stringResource(R.string.shell_deleted, list?.name.orEmpty())
    Sheet(
        list?.name ?: stringResource(R.string.lists_new),
        onDismiss,
        save = stringResource(R.string.shell_save),
        canSave = name.isNotBlank(),
        onSave = {
            onDismiss()
            val owner = list?.owner ?: scope.account.personId.takeIf { type == ListKind.WISHES }
            var made: String? = null
            scope.model.change(onDone = {
                if (list == null) {
                    scope.nav.open(
                        when (type) {
                            ListKind.SHOPPING -> "lists_shopping"
                            ListKind.WISHES -> "lists_wishlists"
                            ListKind.CUSTOM -> "lists_custom"
                        },
                        made,
                    )
                }
            }) { core, space -> made = core.saveList(space, ListDraft(list?.id.orEmpty(), name, type, owner, icon)) }
        },
        onDelete = list?.let {
            {
                onDismiss()
                // The page of a list that is gone leads back.
                if (scope.nav.argument == it.id) scope.nav.back()
                scope.model.change(deleted) { core, space -> core.deleteList(space, it.id) }
            }
        },
        above = above,
    ) {
        if (list == null) {
            Choices(null) {
                Choice(stringResource(R.string.lists_kind_custom), type == ListKind.CUSTOM, { type = ListKind.CUSTOM })
                Choice(stringResource(R.string.lists_kind_wishes), type == ListKind.WISHES, { type = ListKind.WISHES })
                Choice(stringResource(R.string.lists_kind_shopping), type == ListKind.SHOPPING, { type = ListKind.SHOPPING })
            }
        }
        Field(name, { name = it }, stringResource(R.string.lists_name), first = list == null)
        if (type == ListKind.CUSTOM) {
            Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.SpaceBetween) {
                for (each in ListIcons) {
                    val chosen = each == icon
                    Box(
                        Modifier.size(44.dp).clip(androidx.compose.foundation.shape.CircleShape).background(if (chosen) Look.tones.accent else Look.tones.raised)
                            .clickable(role = Role.RadioButton) { icon = each },
                        contentAlignment = Alignment.Center,
                    ) { Icon(listIcon(each), contentDescription = null, tint = if (chosen) Look.tones.onAccent else Look.tones.ink, modifier = Modifier.size(22.dp)) }
                }
            }
        }
    }
}
