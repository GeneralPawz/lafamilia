package io.generalpawz.lafamilia.ui.stock

import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.compose.foundation.Image
import androidx.compose.foundation.clickable
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.Add
import androidx.compose.material.icons.filled.Chair
import androidx.compose.material.icons.filled.ChevronRight
import androidx.compose.material.icons.filled.Edit
import androidx.compose.material.icons.filled.Inventory2
import androidx.compose.material.icons.filled.MeetingRoom
import androidx.compose.material.icons.filled.QrCode
import androidx.compose.material.icons.filled.QrCodeScanner
import androidx.compose.material.icons.filled.Remove
import androidx.compose.material.icons.filled.ViewInAr
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.AssistChip
import androidx.compose.material3.Button
import androidx.compose.material3.Card
import androidx.compose.material3.DatePicker
import androidx.compose.material3.DatePickerDialog
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.ExtendedFloatingActionButton
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.rememberDatePickerState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import com.google.zxing.BarcodeFormat
import com.journeyapps.barcodescanner.BarcodeEncoder
import com.journeyapps.barcodescanner.ScanContract
import com.journeyapps.barcodescanner.ScanOptions
import io.generalpawz.lafamilia.AppModel
import io.generalpawz.lafamilia.R
import io.generalpawz.lafamilia.UiState
import io.generalpawz.lafamilia.core.ExpiryState
import io.generalpawz.lafamilia.core.FoundThings
import io.generalpawz.lafamilia.core.ItemDraft
import io.generalpawz.lafamilia.core.ItemInfo
import io.generalpawz.lafamilia.core.PlaceInfo
import io.generalpawz.lafamilia.core.PlaceKind
import io.generalpawz.lafamilia.core.PlaceStep
import io.generalpawz.lafamilia.core.PlaceView
import io.generalpawz.lafamilia.core.Scanned
import io.generalpawz.lafamilia.core.placeLabel
import io.generalpawz.lafamilia.today
import io.generalpawz.lafamilia.ui.home.homeText
import io.generalpawz.lafamilia.ui.home.levelName
import io.generalpawz.lafamilia.ui.home.number
import java.time.Instant
import java.time.LocalDate
import java.time.ZoneOffset
import kotlinx.coroutines.launch

/** Where the inventory's screens lead: into a place, or to the 3D view with something marked. */
class StockNav(val openPlace: (String?) -> Unit, val showInHome: (id: String, level: Int?) -> Unit)

@Composable
private fun Title(text: String) = Text(text, style = MaterialTheme.typography.headlineMedium)

@Composable
private fun Quiet(text: String) = Text(text, color = MaterialTheme.colorScheme.onSurfaceVariant)

/** Room for the orb and the buttons below a list's last entry. */
@Composable
private fun ForTheOrb() = Spacer(Modifier.height(96.dp))

/** A place's name; furniture without one is named by its shape. */
@Composable
fun placeName(step: PlaceStep): String =
    step.name.ifEmpty { homeText(LocalContext.current, "shape", step.shape) }

@Composable
private fun pathText(path: List<PlaceStep>): String =
    if (path.isEmpty()) stringResource(R.string.stock_nowhere) else path.map { placeName(it) }.joinToString(" › ")

private fun placeIcon(kind: PlaceKind): ImageVector = when (kind) {
    PlaceKind.ROOM -> Icons.Filled.MeetingRoom
    PlaceKind.FURNITURE -> Icons.Filled.Chair
    PlaceKind.BOX -> Icons.Filled.Inventory2
}

/** A number the person typed, with a point or a comma; `null` when it is none. */
private fun typed(text: String): Double? = text.trim().replace(',', '.').toDoubleOrNull()

@Composable
private fun quantityText(item: ItemInfo): String =
    "${number(item.quantity)} ${item.unit.ifEmpty { stringResource(R.string.stock_pieces) }}"

@Composable
private fun expiryText(item: ItemInfo): String? {
    val days = item.daysLeft ?: return null
    return when {
        days < 0 -> stringResource(R.string.stock_expired, (-days).toString())
        days == 0 -> stringResource(R.string.stock_expires_today)
        else -> stringResource(R.string.stock_expires_in, days.toString())
    }
}

/**
 * The thing that is being looked at or made in a dialog: an existing
 * thing, or a new one in [place], possibly with a scanned [barcode].
 */
private sealed interface Editing {
    data class Existing(val item: ItemInfo) : Editing
    data class New(val place: String?, val barcode: String = "") : Editing
}

/** One thing in a list: how many there are, when it expires, and buttons to take one or add one. */
@Composable
private fun ItemCard(model: AppModel, item: ItemInfo, canEdit: Boolean, showPath: Boolean, onOpen: () -> Unit) {
    Card(Modifier.fillMaxWidth().clickable(onClick = onOpen)) {
        Row(Modifier.padding(start = 16.dp, top = 10.dp, bottom = 10.dp, end = 4.dp), verticalAlignment = Alignment.CenterVertically) {
            Column(Modifier.weight(1f)) {
                Text(item.name, style = MaterialTheme.typography.titleMedium)
                val parts = listOfNotNull(
                    quantityText(item),
                    if (item.low) stringResource(R.string.stock_low_of, number(item.quantity), number(item.minimum)) else null,
                )
                Text(
                    parts.joinToString(" · "),
                    color = if (item.low) MaterialTheme.colorScheme.tertiary else MaterialTheme.colorScheme.onSurfaceVariant,
                )
                expiryText(item)?.let {
                    Text(
                        it,
                        style = MaterialTheme.typography.bodySmall,
                        color = when (item.expiry) {
                            ExpiryState.EXPIRED -> MaterialTheme.colorScheme.error
                            ExpiryState.SOON -> MaterialTheme.colorScheme.tertiary
                            else -> MaterialTheme.colorScheme.onSurfaceVariant
                        },
                    )
                }
                if (showPath) {
                    Text(
                        pathText(item.path),
                        style = MaterialTheme.typography.bodySmall,
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                        maxLines = 2,
                        overflow = TextOverflow.Ellipsis,
                    )
                }
            }
            if (canEdit) {
                IconButton(onClick = { model.home { core, space -> core.changeStock(space, item.id, -1.0, today()) } }, enabled = item.quantity >= 1.0) {
                    Icon(Icons.Filled.Remove, contentDescription = stringResource(R.string.stock_take))
                }
                IconButton(onClick = { model.home { core, space -> core.changeStock(space, item.id, 1.0, today()) } }) {
                    Icon(Icons.Filled.Add, contentDescription = stringResource(R.string.stock_put))
                }
            }
        }
    }
}

/** A place in a list: its icon, its name, and how many things are in it. */
@Composable
private fun PlaceCard(info: PlaceInfo, showPath: Boolean, onOpen: () -> Unit) {
    Card(Modifier.fillMaxWidth().clickable(onClick = onOpen)) {
        Row(Modifier.padding(16.dp), verticalAlignment = Alignment.CenterVertically) {
            Icon(placeIcon(info.place.kind), contentDescription = null, tint = MaterialTheme.colorScheme.primary)
            Column(Modifier.weight(1f).padding(start = 16.dp)) {
                Text(placeName(info.place), style = MaterialTheme.typography.titleMedium)
                if (showPath) {
                    Text(pathText(info.path), style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant)
                }
            }
            if (info.items > 0u) {
                Text(info.items.toString(), style = MaterialTheme.typography.labelLarge, color = MaterialTheme.colorScheme.onSurfaceVariant)
            }
            Icon(Icons.Filled.ChevronRight, contentDescription = null, tint = MaterialTheme.colorScheme.onSurfaceVariant)
        }
    }
}

/** The home's places from the rooms down to boxes, and what lies in each. */
@Composable
fun Places(model: AppModel, state: UiState, at: String?, canEdit: Boolean, nav: StockNav) {
    var view by remember { mutableStateOf<PlaceView?>(null) }
    var editing by remember { mutableStateOf<Editing?>(null) }
    var boxDialog by remember { mutableStateOf<PlaceInfo?>(null) }
    var newBox by rememberSaveable { mutableStateOf(false) }
    var label by remember { mutableStateOf<PlaceStep?>(null) }
    LaunchedEffect(state.revision, at) {
        val read = model.read { core, space -> core.inventoryPlace(space, at, today()) }
        // A place that went away (another phone deleted it): back to the home.
        if (read == null && at != null) nav.openPlace(null) else view = read
    }
    val shown = view ?: return
    val here = shown.here

    Box(Modifier.fillMaxSize()) {
        Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
            Row(Modifier.horizontalScroll(rememberScrollState()), verticalAlignment = Alignment.CenterVertically) {
                val steps = listOf<PlaceStep?>(null) + here?.path.orEmpty()
                for (step in steps) {
                    TextButton(onClick = { nav.openPlace(step?.id) }) {
                        Text(step?.let { placeName(it) } ?: stringResource(R.string.stock_home))
                    }
                    Icon(Icons.Filled.ChevronRight, contentDescription = null, tint = MaterialTheme.colorScheme.onSurfaceVariant)
                }
            }
            Title(here?.let { placeName(it.place) } ?: stringResource(R.string.nav_inventory_places))
            if (here != null) {
                Row(Modifier.horizontalScroll(rememberScrollState()), horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                    if (here.level != null) {
                        AssistChip(
                            onClick = { nav.showInHome(here.place.id, here.level) },
                            label = { Text(stringResource(R.string.stock_show_in_home)) },
                            leadingIcon = { Icon(Icons.Filled.ViewInAr, contentDescription = null) },
                        )
                    }
                    if (here.place.kind != PlaceKind.ROOM) {
                        AssistChip(
                            onClick = { label = here.place },
                            label = { Text(stringResource(R.string.stock_label)) },
                            leadingIcon = { Icon(Icons.Filled.QrCode, contentDescription = null) },
                        )
                    }
                    if (here.place.kind == PlaceKind.BOX && canEdit) {
                        AssistChip(
                            onClick = { boxDialog = here },
                            label = { Text(stringResource(R.string.stock_box)) },
                            leadingIcon = { Icon(Icons.Filled.Edit, contentDescription = null) },
                        )
                    }
                }
            }
            LazyColumn(verticalArrangement = Arrangement.spacedBy(8.dp)) {
                if (shown.places.isEmpty() && shown.items.isEmpty()) {
                    item { Quiet(stringResource(if (here == null) R.string.stock_empty_home else R.string.stock_empty_place)) }
                }
                var level: Int? = Int.MIN_VALUE
                for (place in shown.places) {
                    // On the home's page the rooms come by storey.
                    if (here == null && place.place.kind == PlaceKind.ROOM && place.level != level) {
                        level = place.level
                        item(key = "level$level") {
                            Text(levelName(place.level ?: 0), style = MaterialTheme.typography.titleSmall, modifier = Modifier.padding(top = 8.dp))
                        }
                    }
                    item(key = place.place.id) { PlaceCard(place, showPath = false) { nav.openPlace(place.place.id) } }
                }
                if (here == null && shown.items.isNotEmpty()) {
                    item(key = "nowhere") {
                        Text(stringResource(R.string.stock_nowhere), style = MaterialTheme.typography.titleSmall, modifier = Modifier.padding(top = 8.dp))
                    }
                }
                items(shown.items, key = { it.id }) { item ->
                    ItemCard(model, item, canEdit, showPath = false) { editing = Editing.Existing(item) }
                }
                item { ForTheOrb() }
            }
        }
        if (canEdit) {
            Row(
                Modifier.align(Alignment.BottomStart).padding(bottom = 16.dp),
                horizontalArrangement = Arrangement.spacedBy(8.dp),
            ) {
                ExtendedFloatingActionButton(
                    onClick = { editing = Editing.New(at) },
                    icon = { Icon(Icons.Filled.Add, contentDescription = null) },
                    text = { Text(stringResource(R.string.stock_add_item)) },
                )
                ExtendedFloatingActionButton(
                    onClick = { newBox = true },
                    icon = { Icon(Icons.Filled.Inventory2, contentDescription = null) },
                    text = { Text(stringResource(R.string.stock_add_box)) },
                    containerColor = MaterialTheme.colorScheme.secondaryContainer,
                )
            }
        }
    }

    editing?.let { ItemDialog(model, it, canEdit, nav, onDismiss = { editing = null }) }
    if (newBox) BoxDialog(model, box = null, parent = at, onDismiss = { newBox = false }, onMade = nav.openPlace)
    boxDialog?.let { box ->
        BoxDialog(model, box = box, parent = box.path.lastOrNull()?.id, onDismiss = { boxDialog = null }, onMade = {}) {
            // The box is gone: show where it was.
            boxDialog = null
            nav.openPlace(box.path.lastOrNull()?.id)
        }
    }
    label?.let { LabelDialog(it, onDismiss = { label = null }) }
}

/** Finds things and boxes by any of their words. */
@Composable
fun Search(model: AppModel, state: UiState, canEdit: Boolean, nav: StockNav) {
    var query by rememberSaveable { mutableStateOf("") }
    var found by remember { mutableStateOf<FoundThings?>(null) }
    var editing by remember { mutableStateOf<Editing?>(null) }
    LaunchedEffect(state.revision, query) {
        found = model.read { core, space -> core.findThings(space, query, today()) }
    }
    Title(stringResource(R.string.nav_inventory_search))
    OutlinedTextField(
        value = query,
        onValueChange = { query = it },
        label = { Text(stringResource(R.string.stock_search_hint)) },
        singleLine = true,
        modifier = Modifier.fillMaxWidth(),
    )
    val result = found
    LazyColumn(verticalArrangement = Arrangement.spacedBy(8.dp)) {
        when {
            query.isBlank() -> item { Quiet(stringResource(R.string.stock_search_start)) }
            result == null -> Unit
            result.places.isEmpty() && result.items.isEmpty() -> item { Quiet(stringResource(R.string.stock_search_empty)) }
            else -> {
                if (result.places.isNotEmpty()) {
                    item { Text(stringResource(R.string.stock_boxes), style = MaterialTheme.typography.titleSmall) }
                    items(result.places, key = { it.place.id }) { place ->
                        PlaceCard(place, showPath = true) { nav.openPlace(place.place.id) }
                    }
                }
                if (result.items.isNotEmpty()) {
                    item { Text(stringResource(R.string.stock_things), style = MaterialTheme.typography.titleSmall) }
                    items(result.items, key = { it.id }) { item ->
                        ItemCard(model, item, canEdit, showPath = true) { editing = Editing.Existing(item) }
                    }
                }
            }
        }
        item { ForTheOrb() }
    }
    editing?.let { ItemDialog(model, it, canEdit, nav, onDismiss = { editing = null }) }
}

/** The camera reads a product's barcode or a place's label. */
@Composable
fun Scan(model: AppModel, canEdit: Boolean, nav: StockNav) {
    val scope = rememberCoroutineScope()
    var editing by remember { mutableStateOf<Editing?>(null) }
    var gone by remember { mutableStateOf(false) }
    val scanner = rememberLauncherForActivityResult(ScanContract()) { result ->
        val code = result.contents ?: return@rememberLauncherForActivityResult
        scope.launch {
            when (val scanned = model.read { core, space -> core.scanned(space, code, today()) }) {
                is Scanned.Place -> nav.openPlace(scanned.place)
                is Scanned.Item -> model.read { core, space -> core.item(space, scanned.item, today()) }
                    ?.let { editing = Editing.Existing(it) }
                is Scanned.Unknown -> if (canEdit) editing = Editing.New(null, scanned.barcode)
                Scanned.Gone -> gone = true
                null -> Unit
            }
        }
    }
    val prompt = stringResource(R.string.stock_scan_prompt)
    val scan = {
        gone = false
        scanner.launch(ScanOptions().setPrompt(prompt).setBeepEnabled(false).setOrientationLocked(false))
    }
    Title(stringResource(R.string.nav_inventory_scan))
    Quiet(stringResource(R.string.stock_scan_start))
    Button(onClick = scan, modifier = Modifier.fillMaxWidth()) {
        Icon(Icons.Filled.QrCodeScanner, contentDescription = null)
        Text(stringResource(R.string.stock_scan), modifier = Modifier.padding(start = 8.dp))
    }
    if (gone) Text(stringResource(R.string.stock_scan_gone), color = MaterialTheme.colorScheme.error)
    editing?.let { ItemDialog(model, it, canEdit, nav, onDismiss = { editing = null }) }
}

/** Supplies past or near their best-before day, the oldest first. */
@Composable
fun Expiring(model: AppModel, state: UiState, canEdit: Boolean, nav: StockNav) {
    var items by remember { mutableStateOf<List<ItemInfo>?>(null) }
    var editing by remember { mutableStateOf<Editing?>(null) }
    LaunchedEffect(state.revision) { items = model.read { core, space -> core.expiringItems(space, today(), 30u) } }
    Title(stringResource(R.string.nav_inventory_expiring))
    ItemList(model, items, stringResource(R.string.stock_expiring_empty), canEdit) { editing = Editing.Existing(it) }
    editing?.let { ItemDialog(model, it, canEdit, nav, onDismiss = { editing = null }) }
}

/** Supplies below their minimum. */
@Composable
fun LowStock(model: AppModel, state: UiState, canEdit: Boolean, nav: StockNav) {
    var items by remember { mutableStateOf<List<ItemInfo>?>(null) }
    var editing by remember { mutableStateOf<Editing?>(null) }
    LaunchedEffect(state.revision) { items = model.read { core, space -> core.lowStock(space, today()) } }
    Title(stringResource(R.string.nav_inventory_low_stock))
    ItemList(model, items, stringResource(R.string.stock_low_empty), canEdit) { editing = Editing.Existing(it) }
    editing?.let { ItemDialog(model, it, canEdit, nav, onDismiss = { editing = null }) }
}

@Composable
private fun ItemList(model: AppModel, items: List<ItemInfo>?, empty: String, canEdit: Boolean, onOpen: (ItemInfo) -> Unit) {
    val shown = items ?: return
    LazyColumn(verticalArrangement = Arrangement.spacedBy(8.dp)) {
        if (shown.isEmpty()) item { Quiet(empty) }
        items(shown, key = { it.id }) { item -> ItemCard(model, item, canEdit, showPath = true) { onOpen(item) } }
        item { ForTheOrb() }
    }
}

/** Looks at a thing, or makes one. Guests only look. */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
private fun ItemDialog(model: AppModel, editing: Editing, canEdit: Boolean, nav: StockNav, onDismiss: () -> Unit) {
    val item = (editing as? Editing.Existing)?.item
    val new = editing as? Editing.New
    var name by rememberSaveable { mutableStateOf(item?.name.orEmpty()) }
    var quantity by rememberSaveable { mutableStateOf(item?.let { number(it.quantity, 3) } ?: "1") }
    var unit by rememberSaveable { mutableStateOf(item?.unit.orEmpty()) }
    var minimum by rememberSaveable { mutableStateOf(item?.let { number(it.minimum, 3) } ?: "0") }
    var bestBefore by rememberSaveable { mutableStateOf(item?.bestBefore) }
    var barcode by rememberSaveable { mutableStateOf(item?.barcode ?: new?.barcode.orEmpty()) }
    var note by rememberSaveable { mutableStateOf(item?.note.orEmpty()) }
    var place by rememberSaveable { mutableStateOf(item?.place ?: new?.place) }
    var placePath by remember { mutableStateOf(item?.path.orEmpty()) }
    var pickingDate by remember { mutableStateOf(false) }
    var pickingPlace by remember { mutableStateOf(false) }
    // The place a new thing starts in is only known by its id: its path comes from the core.
    LaunchedEffect(Unit) {
        if (item == null && place != null) {
            placePath = model.read { core, space -> core.inventoryPlace(space, place, today()) }
                ?.here?.let { it.path + it.place }.orEmpty()
        }
    }
    val scanner = rememberLauncherForActivityResult(ScanContract()) { result -> result.contents?.let { barcode = it.trim() } }
    val prompt = stringResource(R.string.stock_scan_prompt)
    val canSave = canEdit && name.isNotBlank() && typed(quantity)?.let { it >= 0 } == true && typed(minimum)?.let { it >= 0 } == true

    AlertDialog(
        onDismissRequest = onDismiss,
        title = { Text(item?.name ?: stringResource(R.string.stock_new_item)) },
        text = {
            Column(Modifier.verticalScroll(rememberScrollState()), verticalArrangement = Arrangement.spacedBy(8.dp)) {
                OutlinedTextField(name, { name = it }, label = { Text(stringResource(R.string.stock_name)) }, singleLine = true, enabled = canEdit)
                Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                    OutlinedTextField(
                        quantity, { quantity = it },
                        label = { Text(stringResource(R.string.stock_quantity)) },
                        singleLine = true, enabled = canEdit,
                        keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Decimal),
                        modifier = Modifier.weight(1f),
                    )
                    OutlinedTextField(
                        unit, { unit = it },
                        label = { Text(stringResource(R.string.stock_unit)) },
                        singleLine = true, enabled = canEdit,
                        modifier = Modifier.weight(1f),
                    )
                }
                OutlinedTextField(
                    minimum, { minimum = it },
                    label = { Text(stringResource(R.string.stock_minimum)) },
                    singleLine = true, enabled = canEdit,
                    keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Decimal),
                )
                Text(stringResource(R.string.stock_best_before), style = MaterialTheme.typography.labelLarge)
                Row(verticalAlignment = Alignment.CenterVertically) {
                    OutlinedButton(onClick = { pickingDate = true }, enabled = canEdit) {
                        Text(bestBefore?.let { LocalDate.parse(it).format(java.time.format.DateTimeFormatter.ofLocalizedDate(java.time.format.FormatStyle.MEDIUM)) }
                            ?: stringResource(R.string.stock_no_date))
                    }
                    if (bestBefore != null && canEdit) {
                        TextButton(onClick = { bestBefore = null }) { Text(stringResource(R.string.stock_clear_date)) }
                    }
                }
                Text(stringResource(R.string.stock_place), style = MaterialTheme.typography.labelLarge)
                OutlinedButton(onClick = { pickingPlace = true }, enabled = canEdit, modifier = Modifier.fillMaxWidth()) {
                    Text(pathText(placePath), maxLines = 2, overflow = TextOverflow.Ellipsis)
                }
                OutlinedTextField(
                    barcode, { barcode = it },
                    label = { Text(stringResource(R.string.stock_barcode)) },
                    singleLine = true, enabled = canEdit,
                    trailingIcon = {
                        if (canEdit) {
                            IconButton(onClick = {
                                scanner.launch(ScanOptions().setPrompt(prompt).setBeepEnabled(false).setOrientationLocked(false))
                            }) { Icon(Icons.Filled.QrCodeScanner, contentDescription = stringResource(R.string.stock_scan)) }
                        }
                    },
                )
                OutlinedTextField(note, { note = it }, label = { Text(stringResource(R.string.stock_note)) }, minLines = 2, enabled = canEdit)
                if (item?.level != null) {
                    TextButton(onClick = {
                        onDismiss()
                        nav.showInHome(item.id, item.level)
                    }) { Text(stringResource(R.string.stock_show_in_home)) }
                }
                if (item != null && canEdit) {
                    TextButton(onClick = {
                        model.home { core, space -> core.deleteItem(space, item.id) }
                        onDismiss()
                    }) { Text(stringResource(R.string.shell_delete), color = MaterialTheme.colorScheme.error) }
                }
            }
        },
        confirmButton = {
            if (canEdit) {
                TextButton(enabled = canSave, onClick = {
                    val draft = ItemDraft(
                        id = item?.id.orEmpty(),
                        name = name,
                        unit = unit,
                        quantity = typed(quantity) ?: 0.0,
                        minimum = typed(minimum) ?: 0.0,
                        bestBefore = bestBefore,
                        barcode = barcode,
                        note = note,
                        place = place,
                    )
                    model.home(onDone = onDismiss) { core, space -> core.saveItem(space, draft, today()) }
                }) { Text(stringResource(R.string.shell_save)) }
            }
        },
        dismissButton = { TextButton(onClick = onDismiss) { Text(stringResource(R.string.shell_cancel)) } },
    )

    if (pickingDate) {
        val picker = rememberDatePickerState(
            initialSelectedDateMillis = (bestBefore?.let(LocalDate::parse) ?: LocalDate.now())
                .atStartOfDay(ZoneOffset.UTC).toInstant().toEpochMilli(),
        )
        DatePickerDialog(
            onDismissRequest = { pickingDate = false },
            confirmButton = {
                TextButton(onClick = {
                    picker.selectedDateMillis?.let {
                        bestBefore = Instant.ofEpochMilli(it).atZone(ZoneOffset.UTC).toLocalDate().toString()
                    }
                    pickingDate = false
                }) { Text(stringResource(R.string.shell_done)) }
            },
            dismissButton = { TextButton(onClick = { pickingDate = false }) { Text(stringResource(R.string.shell_cancel)) } },
        ) { DatePicker(picker) }
    }
    if (pickingPlace) {
        PlacePicker(model, exclude = null, onDismiss = { pickingPlace = false }) { chosen ->
            place = chosen?.place?.id
            placePath = chosen?.let { it.path + it.place }.orEmpty()
            pickingPlace = false
        }
    }
}

/** Chooses a place from all of the home's; `null` is no place. [exclude] and what is inside it are left out. */
@Composable
private fun PlacePicker(model: AppModel, exclude: String?, onDismiss: () -> Unit, onPick: (PlaceInfo?) -> Unit) {
    var places by remember { mutableStateOf<List<PlaceInfo>?>(null) }
    LaunchedEffect(Unit) { places = model.read { core, space -> core.inventoryPlaces(space) } }
    AlertDialog(
        onDismissRequest = onDismiss,
        title = { Text(stringResource(R.string.stock_choose_place)) },
        text = {
            LazyColumn {
                item {
                    Text(
                        stringResource(R.string.stock_nowhere),
                        modifier = Modifier.fillMaxWidth().clickable { onPick(null) }.padding(vertical = 12.dp),
                    )
                }
                val shown = places.orEmpty().filter { info ->
                    exclude == null || (info.place.id != exclude && info.path.none { it.id == exclude })
                }
                items(shown, key = { it.place.id }) { info ->
                    Row(
                        Modifier.fillMaxWidth().clickable { onPick(info) }.padding(vertical = 8.dp),
                        verticalAlignment = Alignment.CenterVertically,
                    ) {
                        Icon(placeIcon(info.place.kind), contentDescription = null, tint = MaterialTheme.colorScheme.primary)
                        Column(Modifier.padding(start = 12.dp)) {
                            Text(placeName(info.place))
                            if (info.path.isNotEmpty()) {
                                Text(pathText(info.path), style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant)
                            }
                        }
                    }
                }
            }
        },
        confirmButton = { TextButton(onClick = onDismiss) { Text(stringResource(R.string.shell_cancel)) } },
    )
}

/** Names a box and says where it is; [box] `null` makes a new one in [parent]. */
@Composable
private fun BoxDialog(
    model: AppModel,
    box: PlaceInfo?,
    parent: String?,
    onDismiss: () -> Unit,
    onMade: (String) -> Unit,
    onDeleted: () -> Unit = {},
) {
    var name by rememberSaveable { mutableStateOf(box?.place?.name.orEmpty()) }
    var place by rememberSaveable { mutableStateOf(parent) }
    var placePath by remember { mutableStateOf(box?.path.orEmpty()) }
    var picking by remember { mutableStateOf(false) }
    LaunchedEffect(Unit) {
        if (box == null && parent != null) {
            placePath = model.read { core, space -> core.inventoryPlace(space, parent, today()) }
                ?.here?.let { it.path + it.place }.orEmpty()
        }
    }
    AlertDialog(
        onDismissRequest = onDismiss,
        title = { Text(stringResource(R.string.stock_box)) },
        text = {
            Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
                OutlinedTextField(name, { name = it }, label = { Text(stringResource(R.string.stock_box_name)) }, singleLine = true)
                Text(stringResource(R.string.stock_place), style = MaterialTheme.typography.labelLarge)
                OutlinedButton(onClick = { picking = true }, modifier = Modifier.fillMaxWidth()) {
                    Text(pathText(placePath), maxLines = 2, overflow = TextOverflow.Ellipsis)
                }
                if (box != null) {
                    Quiet(stringResource(R.string.stock_delete_box_text))
                    TextButton(onClick = {
                        model.home(onDone = onDeleted) { core, space -> core.deleteBox(space, box.place.id) }
                    }) { Text(stringResource(R.string.shell_delete), color = MaterialTheme.colorScheme.error) }
                }
            }
        },
        confirmButton = {
            TextButton(enabled = name.isNotBlank(), onClick = {
                var made: String? = null
                model.home(onDone = {
                    onDismiss()
                    if (box == null) made?.let(onMade)
                }) { core, space -> made = core.saveBox(space, box?.place?.id, name, place) }
            }) { Text(stringResource(R.string.shell_save)) }
        },
        dismissButton = { TextButton(onClick = onDismiss) { Text(stringResource(R.string.shell_cancel)) } },
    )
    if (picking) {
        PlacePicker(model, exclude = box?.place?.id, onDismiss = { picking = false }) { chosen ->
            place = chosen?.place?.id
            placePath = chosen?.let { it.path + it.place }.orEmpty()
            picking = false
        }
    }
}

/** The QR code to stick on a box or a cupboard: scanning it opens the place. */
@Composable
private fun LabelDialog(place: PlaceStep, onDismiss: () -> Unit) {
    val code = remember(place.id) { BarcodeEncoder().encodeBitmap(placeLabel(place.id), BarcodeFormat.QR_CODE, 640, 640) }
    val name = placeName(place)
    AlertDialog(
        onDismissRequest = onDismiss,
        title = { Text(name) },
        text = {
            Column(horizontalAlignment = Alignment.CenterHorizontally, verticalArrangement = Arrangement.spacedBy(12.dp)) {
                Image(code.asImageBitmap(), contentDescription = null, modifier = Modifier.size(220.dp))
                Text(stringResource(R.string.stock_label_text, name))
            }
        },
        confirmButton = { TextButton(onClick = onDismiss) { Text(stringResource(R.string.shell_done)) } },
    )
}
