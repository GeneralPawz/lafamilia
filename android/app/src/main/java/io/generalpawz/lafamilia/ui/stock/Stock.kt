package io.generalpawz.lafamilia.ui.stock

import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.lazy.LazyListScope
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.filled.KeyboardArrowRight
import androidx.compose.material.icons.filled.Bathtub
import androidx.compose.material.icons.filled.Bed
import androidx.compose.material.icons.filled.Chair
import androidx.compose.material.icons.filled.Close
import androidx.compose.material.icons.filled.Dns
import androidx.compose.material.icons.filled.DoorSliding
import androidx.compose.material.icons.filled.Edit
import androidx.compose.material.icons.filled.Event
import androidx.compose.material.icons.filled.Inventory2
import androidx.compose.material.icons.filled.Kitchen
import androidx.compose.material.icons.filled.LocalFlorist
import androidx.compose.material.icons.filled.LocalLaundryService
import androidx.compose.material.icons.filled.MeetingRoom
import androidx.compose.material.icons.filled.Place
import androidx.compose.material.icons.filled.QrCode2
import androidx.compose.material.icons.filled.QrCodeScanner
import androidx.compose.material.icons.filled.Search
import androidx.compose.material.icons.filled.TableRestaurant
import androidx.compose.material.icons.filled.Tv
import androidx.compose.material.icons.filled.ViewInAr
import androidx.compose.material.icons.filled.Weekend
import androidx.compose.material.icons.outlined.HourglassBottom
import androidx.compose.material.icons.outlined.Inventory2
import androidx.compose.material.icons.outlined.QrCodeScanner
import androidx.compose.material.icons.outlined.Search
import androidx.compose.material.icons.outlined.ThumbUp
import androidx.compose.material3.DatePicker
import androidx.compose.material3.DatePickerDialog
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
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
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Shape
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.pluralStringResource
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.unit.dp
import io.generalpawz.lafamilia.R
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
import io.generalpawz.lafamilia.core.unitFor
import io.generalpawz.lafamilia.today
import io.generalpawz.lafamilia.ui.Scope
import io.generalpawz.lafamilia.ui.family.CodePicture
import io.generalpawz.lafamilia.ui.home.RoomShape
import io.generalpawz.lafamilia.ui.home.homeText
import io.generalpawz.lafamilia.ui.home.levelName
import io.generalpawz.lafamilia.ui.home.number
import io.generalpawz.lafamilia.ui.home.numberToEdit
import io.generalpawz.lafamilia.ui.home.typedNumber
import io.generalpawz.lafamilia.ui.kit.Badge
import io.generalpawz.lafamilia.ui.kit.Empty
import io.generalpawz.lafamilia.ui.kit.Field
import io.generalpawz.lafamilia.ui.kit.ListRow
import io.generalpawz.lafamilia.ui.kit.Look
import io.generalpawz.lafamilia.ui.kit.Mood
import io.generalpawz.lafamilia.ui.kit.Page
import io.generalpawz.lafamilia.ui.kit.PhotoField
import io.generalpawz.lafamilia.ui.kit.PickLine
import io.generalpawz.lafamilia.ui.kit.Pill
import io.generalpawz.lafamilia.ui.kit.QuietButton
import io.generalpawz.lafamilia.ui.kit.Radius
import io.generalpawz.lafamilia.ui.kit.Sheet
import io.generalpawz.lafamilia.ui.kit.SideButton
import io.generalpawz.lafamilia.ui.kit.Space
import io.generalpawz.lafamilia.ui.kit.Stepper
import io.generalpawz.lafamilia.ui.kit.Thumbnail
import io.generalpawz.lafamilia.ui.kit.group
import io.generalpawz.lafamilia.ui.kit.rememberScanner
import io.generalpawz.lafamilia.ui.kit.section
import io.generalpawz.lafamilia.ui.moduleOf
import java.time.Instant
import java.time.LocalDate
import java.time.ZoneOffset
import java.time.format.DateTimeFormatter
import java.time.format.FormatStyle
import kotlinx.coroutines.launch

/** A place's name; furniture without one is named by its shape. */
@Composable
fun placeName(step: PlaceStep): String =
    step.name.ifEmpty { homeText(LocalContext.current, "shape", step.shape) }

@Composable
internal fun pathText(path: List<PlaceStep>): String =
    if (path.isEmpty()) stringResource(R.string.stock_nowhere) else path.map { placeName(it) }.joinToString(" › ")

/** An icon for a piece of furniture by its shape. */
fun shapeIcon(shape: String): ImageVector = when (shape) {
    "bed", "single_bed", "cot" -> Icons.Filled.Bed
    "sofa" -> Icons.Filled.Weekend
    "table", "desk" -> Icons.Filled.TableRestaurant
    "shelf", "dresser", "cupboard" -> Icons.Filled.Dns
    "wardrobe" -> Icons.Filled.DoorSliding
    "fridge", "stove", "dishwasher" -> Icons.Filled.Kitchen
    "washer" -> Icons.Filled.LocalLaundryService
    "tub", "shower", "toilet", "sink" -> Icons.Filled.Bathtub
    "tv" -> Icons.Filled.Tv
    "plant" -> Icons.Filled.LocalFlorist
    "box" -> Icons.Filled.Inventory2
    else -> Icons.Filled.Chair
}

private fun placeIcon(step: PlaceStep): ImageVector = when (step.kind) {
    PlaceKind.ROOM -> Icons.Filled.MeetingRoom
    PlaceKind.FURNITURE -> shapeIcon(step.shape)
    PlaceKind.BOX -> Icons.Filled.Inventory2
}

/** A place's picture: a room shows its outline. */
@Composable
private fun PlaceBadge(scope: Scope, step: PlaceStep) {
    val room = scope.state.plan?.rooms?.firstOrNull { it.id == step.id }
    if (room != null) RoomShape(room) else Badge(placeIcon(step), size = 46.dp)
}

private fun shortDay(day: String): String =
    LocalDate.parse(day).format(DateTimeFormatter.ofLocalizedDate(FormatStyle.MEDIUM))

@Composable
private fun expiryText(item: ItemInfo): String? {
    val days = item.daysLeft ?: return null
    return when {
        days < 0 -> pluralStringResource(R.plurals.stock_expired, -days, (-days).toString())
        days == 0 -> stringResource(R.string.stock_expires_today)
        days <= 30 -> pluralStringResource(R.plurals.stock_expires_in, days, days.toString())
        else -> null
    }
}

/** What an item sheet is about: a thing there is, or a new one in [New.place]. */
sealed interface Editing {
    data class Existing(val item: ItemInfo) : Editing
    data class New(val place: String?, val barcode: String = "") : Editing
}

/** One thing in a list: how many there are, what wants attention, and taking or adding one. */
@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun ItemRow(scope: Scope, item: ItemInfo, shape: Shape, showPath: Boolean, onOpen: () -> Unit) {
    val expiry = expiryText(item)
    fun count(by: Double) = scope.model.change { core, space -> core.changeStock(space, item.id, by, today()) }
    ListRow(
        item.name,
        supporting = if (showPath) pathText(item.path) else item.note.lineSequence().firstOrNull(),
        shape = shape,
        leading = if (item.photo.isNotEmpty()) ({ Thumbnail(scope, item.photo) }) else null,
        below = if (expiry != null || item.low) {
            {
                FlowRow(
                    Modifier.padding(top = 6.dp),
                    horizontalArrangement = Arrangement.spacedBy(6.dp),
                    verticalArrangement = Arrangement.spacedBy(6.dp),
                ) {
                    if (expiry != null) {
                        Pill(
                            expiry,
                            when (item.expiry) {
                                ExpiryState.EXPIRED -> Mood.Alarm
                                ExpiryState.SOON -> Mood.Warn
                                else -> Mood.Quiet
                            },
                        )
                    }
                    if (item.low) Pill(stringResource(R.string.stock_low_of, number(item.minimum)), Mood.Warn)
                }
            }
        } else {
            null
        },
        trailing = {
            val amount = listOf(number(item.quantity), unitFor(item.unit, item.quantity)).filter { it.isNotEmpty() }.joinToString(" ")
            if (scope.canEdit) {
                Stepper(
                    amount,
                    less = stringResource(R.string.stock_take),
                    more = stringResource(R.string.stock_put),
                    onLess = { count(-minOf(1.0, item.quantity)) }.takeIf { item.quantity > 0 },
                    onMore = { count(1.0) },
                )
            } else {
                Text(amount, style = MaterialTheme.typography.labelLarge, modifier = Modifier.padding(end = Space.s))
            }
        },
        onClick = onOpen,
    )
}

private fun LazyListScope.items(scope: Scope, items: List<ItemInfo>, showPath: Boolean, onOpen: (ItemInfo) -> Unit) =
    group(items, key = { it.id }) { item, shape -> ItemRow(scope, item, shape, showPath) { onOpen(item) } }

private fun LazyListScope.places(scope: Scope, places: List<PlaceInfo>, showPath: Boolean) =
    group(places, key = { it.place.id }) { info, shape ->
        ListRow(
            placeName(info.place),
            supporting = if (showPath) {
                pathText(info.path)
            } else if (info.items > 0u) {
                pluralStringResource(R.plurals.stock_count, info.items.toInt(), info.items.toString())
            } else {
                null
            },
            shape = shape,
            leading = { PlaceBadge(scope, info.place) },
            trailing = { Icon(Icons.AutoMirrored.Filled.KeyboardArrowRight, contentDescription = null, tint = Look.tones.inkSoft) },
            quiet = info.items == 0u,
            onClick = { scope.nav.open("inventory_places", info.place.id) },
        )
    }

/** The home's places from the rooms down to boxes, and what lies in each. */
@Composable
fun Places(scope: Scope, at: String?) {
    val nav = scope.nav
    var view by remember { mutableStateOf<PlaceView?>(null) }
    var editing by remember { mutableStateOf<ItemInfo?>(null) }
    var box by remember { mutableStateOf<PlaceInfo?>(null) }
    var label by remember { mutableStateOf<PlaceStep?>(null) }
    LaunchedEffect(scope.state.revision, at) {
        view = scope.model.read { core, space ->
            // A place that went away, perhaps on another phone: the home instead.
            runCatching { core.inventoryPlace(space, at, today()) }.getOrElse { core.inventoryPlace(space, null, today()) }
        }
    }
    val shown = view ?: return
    val here = shown.here
    val storeys = shown.places.filter { it.place.kind == PlaceKind.ROOM }.groupBy { it.level ?: 0 }.toSortedMap(reverseOrder())
    val names = storeys.keys.associateWith { levelName(it) }
    val loose = stringResource(R.string.stock_nowhere)

    Page(
        title = here?.let { placeName(it.place) } ?: stringResource(R.string.nav_inventory),
        subtitle = here?.let { info ->
            val path = listOf(stringResource(R.string.stock_home)) + info.path.map { placeName(it) }
            path.joinToString(" › ")
        },
        actions = {
            if (here?.level != null) {
                Tool(Icons.Filled.ViewInAr, stringResource(R.string.stock_show_in_home)) { nav.open("home_view_3d", here.place.id) }
            }
            if (here != null && here.place.kind != PlaceKind.ROOM) {
                Tool(Icons.Filled.QrCode2, stringResource(R.string.stock_label)) { label = here.place }
            }
            if (here?.place?.kind == PlaceKind.BOX && scope.canEdit) {
                Tool(Icons.Filled.Edit, stringResource(R.string.shell_edit)) { box = here }
            }
        },
    ) {
        if (here == null) item(key = "search") { SearchDoor { nav.open("inventory_search") } }
        if (shown.places.isEmpty() && shown.items.isEmpty()) {
            item(key = "empty") {
                Empty(
                    Icons.Outlined.Inventory2,
                    stringResource(if (here == null) R.string.stock_empty_home_title else R.string.stock_empty_place_title),
                    stringResource(if (here == null) R.string.stock_empty_home else R.string.stock_empty_place),
                    action = stringResource(R.string.stock_new_item).takeIf { scope.canEdit },
                    onAction = { nav.adding = "item" },
                )
            }
        }
        if (here == null) {
            for ((level, rooms) in storeys) {
                section(names.getValue(level), key = "level$level")
                places(scope, rooms, showPath = false)
            }
            val boxes = shown.places.filter { it.place.kind != PlaceKind.ROOM }
            if (boxes.isNotEmpty() || shown.items.isNotEmpty()) section(loose, key = "nowhere")
            places(scope, boxes, showPath = false)
        } else {
            places(scope, shown.places, showPath = false)
            if (shown.places.isNotEmpty() && shown.items.isNotEmpty()) item(key = "gap") { Box(Modifier.size(Space.m)) }
        }
        items(scope, shown.items, showPath = false) { editing = it }
    }

    editing?.let { ItemSheet(scope, Editing.Existing(it), above = null, onDismiss = { editing = null }) }
    box?.let { BoxSheet(scope, it, parent = it.path.lastOrNull()?.id, above = null, onDismiss = { box = null }) }
    label?.let { LabelSheet(it, onDismiss = { label = null }) }
}

@Composable
private fun Tool(icon: ImageVector, description: String, onClick: () -> Unit) =
    io.generalpawz.lafamilia.ui.kit.RoundButton(icon, description, onClick)

/** Looks like a search field and leads to the search. */
@Composable
private fun SearchDoor(onClick: () -> Unit) {
    Row(
        Modifier
            .fillMaxWidth()
            .clip(CircleShape)
            .background(Look.tones.raised)
            .clickable(role = Role.Button, onClick = onClick)
            .heightIn(min = 52.dp)
            .padding(horizontal = Space.l),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(Space.m),
    ) {
        Icon(Icons.Filled.Search, contentDescription = null, tint = Look.tones.inkSoft)
        Text(stringResource(R.string.stock_search_hint), style = MaterialTheme.typography.bodyLarge, color = Look.tones.inkSoft)
    }
}

/** Finds things and boxes by any of their words. */
@Composable
fun Search(scope: Scope) {
    var query by rememberSaveable { mutableStateOf("") }
    var found by remember { mutableStateOf<FoundThings?>(null) }
    var editing by remember { mutableStateOf<ItemInfo?>(null) }
    LaunchedEffect(scope.state.revision, query) {
        found = scope.model.read { core, space -> core.findThings(space, query, today()) }
    }
    val result = found
    val boxes = stringResource(R.string.stock_boxes)
    val things = stringResource(R.string.stock_things)
    Page(stringResource(R.string.nav_inventory_search)) {
        item(key = "field") {
            Field(
                query,
                { query = it },
                stringResource(R.string.stock_search_hint),
                first = true,
                leading = Icons.Filled.Search,
                trailing = if (query.isEmpty()) {
                    null
                } else {
                    { IconButton(onClick = { query = "" }) { Icon(Icons.Filled.Close, contentDescription = stringResource(R.string.shell_clear)) } }
                },
            )
        }
        when {
            query.isBlank() -> item(key = "start") {
                Empty(Icons.Outlined.Search, stringResource(R.string.stock_search_title), stringResource(R.string.stock_search_start))
            }
            result == null -> Unit
            result.places.isEmpty() && result.items.isEmpty() -> item(key = "none") {
                Empty(Icons.Outlined.Search, stringResource(R.string.stock_search_empty), stringResource(R.string.stock_search_empty_text, query.trim()))
            }
            else -> {
                if (result.items.isNotEmpty()) section(things)
                items(scope, result.items, showPath = true) { editing = it }
                if (result.places.isNotEmpty()) section(boxes)
                places(scope, result.places, showPath = true)
            }
        }
    }
    editing?.let { ItemSheet(scope, Editing.Existing(it), above = null, onDismiss = { editing = null }) }
}

/** The camera reads a product's barcode or a place's label. */
@Composable
fun Scan(scope: Scope) {
    val coroutines = rememberCoroutineScope()
    var editing by remember { mutableStateOf<Editing?>(null) }
    var gone by remember { mutableStateOf(false) }
    val scan = rememberScanner(stringResource(R.string.stock_scan_prompt)) { code ->
        gone = false
        coroutines.launch {
            when (val scanned = scope.model.read { core, space -> core.scanned(space, code, today()) }) {
                is Scanned.Place -> scope.nav.open("inventory_places", scanned.place)
                is Scanned.Item -> scope.model.read { core, space -> core.item(space, scanned.item, today()) }
                    ?.let { editing = Editing.Existing(it) }
                is Scanned.Unknown -> if (scope.canEdit) editing = Editing.New(null, scanned.barcode)
                Scanned.Gone -> gone = true
                null -> Unit
            }
        }
    }
    // Whoever chose Scan in the menu wants the camera. Coming back here, they do not.
    LaunchedEffect(Unit) {
        if (scope.nav.chosen) {
            scope.nav.chosen = false
            scan()
        }
    }
    Page(stringResource(R.string.nav_inventory_scan)) {
        item {
            Empty(
                Icons.Outlined.QrCodeScanner,
                stringResource(if (gone) R.string.stock_scan_gone_title else R.string.stock_scan_title),
                stringResource(if (gone) R.string.stock_scan_gone else R.string.stock_scan_start),
                action = stringResource(R.string.stock_scan),
                onAction = scan,
            )
        }
    }
    editing?.let { ItemSheet(scope, it, above = null, onDismiss = { editing = null }) }
}

/** Supplies past or near their best-before day, the oldest first. */
@Composable
fun Expiring(scope: Scope) = ItemPage(
    scope,
    stringResource(R.string.nav_inventory_expiring),
    Icons.Outlined.HourglassBottom,
    stringResource(R.string.stock_expiring_empty_title),
    stringResource(R.string.stock_expiring_empty),
) { core, space -> core.expiringItems(space, today(), 30u) }

/** Supplies below their minimum. */
@Composable
fun LowStock(scope: Scope) = ItemPage(
    scope,
    stringResource(R.string.nav_inventory_low_stock),
    Icons.Outlined.ThumbUp,
    stringResource(R.string.stock_low_empty_title),
    stringResource(R.string.stock_low_empty),
) { core, space -> core.lowStock(space, today()) }

@Composable
private fun ItemPage(
    scope: Scope,
    title: String,
    icon: ImageVector,
    emptyTitle: String,
    emptyText: String,
    read: (io.generalpawz.lafamilia.core.Core, String) -> List<ItemInfo>,
) {
    var items by remember { mutableStateOf<List<ItemInfo>?>(null) }
    var editing by remember { mutableStateOf<ItemInfo?>(null) }
    LaunchedEffect(scope.state.revision) { items = scope.model.read(read) }
    Page(title) {
        val shown = items ?: return@Page
        if (shown.isEmpty()) item(key = "empty") { Empty(icon, emptyTitle, emptyText) }
        items(scope, shown, showPath = true) { editing = it }
    }
    editing?.let { ItemSheet(scope, Editing.Existing(it), above = null, onDismiss = { editing = null }) }
}

/** Looks at a thing, or makes one. Guests only look. */
@Composable
fun ItemSheet(scope: Scope, editing: Editing, above: (@Composable () -> Unit)?, onDismiss: () -> Unit) {
    val item = (editing as? Editing.Existing)?.item
    val new = editing as? Editing.New
    val canEdit = scope.canEdit
    var name by rememberSaveable { mutableStateOf(item?.name.orEmpty()) }
    var quantity by rememberSaveable { mutableStateOf(item?.let { numberToEdit(it.quantity, 3) } ?: "1") }
    var unit by rememberSaveable { mutableStateOf(item?.unit.orEmpty()) }
    var minimum by rememberSaveable { mutableStateOf(item?.minimum?.takeIf { it > 0 }?.let { numberToEdit(it, 3) }.orEmpty()) }
    var bestBefore by rememberSaveable { mutableStateOf(item?.bestBefore) }
    var barcode by rememberSaveable { mutableStateOf(item?.barcode ?: new?.barcode.orEmpty()) }
    var note by rememberSaveable { mutableStateOf(item?.note.orEmpty()) }
    var photo by rememberSaveable { mutableStateOf(item?.photo.orEmpty()) }
    var place by rememberSaveable { mutableStateOf(item?.place ?: new?.place) }
    var pickingDate by remember { mutableStateOf(false) }
    var pickingPlace by remember { mutableStateOf(false) }
    // What is rarely needed stays out of the way until asked for, or until it says something.
    var more by rememberSaveable { mutableStateOf(minimum.isNotEmpty() || barcode.isNotEmpty() || note.isNotEmpty()) }
    val path = rememberPath(scope, place)
    val scan = rememberScanner(stringResource(R.string.stock_scan_prompt)) { barcode = it.trim() }
    val least = if (minimum.isBlank()) 0.0 else typedNumber(minimum)
    val amount = typedNumber(quantity)
    val deleted = stringResource(R.string.shell_deleted, item?.name.orEmpty())

    Sheet(
        item?.name ?: stringResource(R.string.stock_new_item),
        onDismiss,
        save = stringResource(R.string.shell_save).takeIf { canEdit },
        canSave = name.isNotBlank() && amount != null && amount >= 0 && least != null && least >= 0,
        onSave = {
            onDismiss()
            val draft = ItemDraft(item?.id.orEmpty(), name, unit, amount ?: 0.0, least ?: 0.0, bestBefore, barcode, note, place, photo)
            scope.model.change(onDone = {
                // A thing made elsewhere: show where it went.
                if (item == null && scope.state.moduleOf(scope.nav.section) != "inventory") scope.nav.open("inventory_places", place)
            }) { core, space -> core.saveItem(space, draft, today()) }
        },
        onDelete = item?.takeIf { canEdit }?.let {
            {
                onDismiss()
                scope.model.change(deleted) { core, space -> core.deleteItem(space, it.id) }
            }
        },
        above = above,
    ) {
        Field(name, { name = it }, stringResource(R.string.stock_name), enabled = canEdit, first = item == null && canEdit)
        // A photo that is there comes first; the way to a new one is further down.
        if (photo.isNotEmpty()) PhotoField(scope, photo, { photo = it })
        Row(horizontalArrangement = Arrangement.spacedBy(Space.m)) {
            Field(quantity, { quantity = it }, stringResource(R.string.stock_quantity), Modifier.weight(1f), enabled = canEdit, keyboard = KeyboardType.Decimal)
            Field(unit, { unit = it.take(12) }, stringResource(R.string.stock_unit), Modifier.weight(1f), enabled = canEdit)
        }
        PickLine(Icons.Filled.Place, stringResource(R.string.stock_place), path, { pickingPlace = true }, enabled = canEdit)
        PickLine(
            Icons.Filled.Event,
            stringResource(R.string.stock_best_before),
            bestBefore?.let { shortDay(it) },
            { pickingDate = true },
            enabled = canEdit,
            onClear = { bestBefore = null },
        )
        if (more) {
            Field(minimum, { minimum = it }, stringResource(R.string.stock_minimum), enabled = canEdit, keyboard = KeyboardType.Decimal, suffix = unit.ifEmpty { null })
            Field(
                barcode, { barcode = it }, stringResource(R.string.stock_barcode),
                enabled = canEdit,
                keyboard = KeyboardType.Ascii,
                trailing = if (canEdit) {
                    { IconButton(onClick = scan) { Icon(Icons.Filled.QrCodeScanner, contentDescription = stringResource(R.string.stock_scan)) } }
                } else {
                    null
                },
            )
            Field(note, { note = it }, stringResource(R.string.stock_note), enabled = canEdit, lines = 2)
            if (photo.isEmpty()) PhotoField(scope, photo, { photo = it })
        } else {
            QuietButton(stringResource(R.string.stock_more), { more = true })
        }
        if (item?.level != null) {
            SideButton(
                stringResource(R.string.stock_show_in_home),
                {
                    onDismiss()
                    scope.nav.open("home_view_3d", item.id)
                },
                icon = Icons.Filled.ViewInAr,
                wide = true,
            )
        }
    }
    if (pickingDate) DayPicker(bestBefore, onDismiss = { pickingDate = false }) { bestBefore = it }
    if (pickingPlace) PlaceSheet(scope, exclude = null, chosen = place, onDismiss = { pickingPlace = false }) { place = it }
}

/** A place's name with the way to it, by its id. */
@Composable
internal fun rememberPath(scope: Scope, place: String?): String {
    // `null` while it is looked up: "nowhere" would be wrong, if only for a moment.
    var steps by remember { mutableStateOf<List<PlaceStep>?>(if (place == null) emptyList() else null) }
    LaunchedEffect(place) {
        steps = if (place == null) {
            emptyList()
        } else {
            scope.model.read { core, space -> core.inventoryPlace(space, place, today()) }?.here?.let { it.path + it.place }.orEmpty()
        }
    }
    return steps?.let { pathText(it) } ?: "…"
}

/** Chooses a day in a calendar; days are `YYYY-MM-DD`. */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun DayPicker(day: String?, onDismiss: () -> Unit, onPick: (String) -> Unit) {
    val picker = rememberDatePickerState(
        initialSelectedDateMillis = (day?.let(LocalDate::parse) ?: LocalDate.now()).atStartOfDay(ZoneOffset.UTC).toInstant().toEpochMilli(),
    )
    DatePickerDialog(
        onDismissRequest = onDismiss,
        confirmButton = {
            QuietButton(stringResource(R.string.shell_done), {
                picker.selectedDateMillis?.let { onPick(Instant.ofEpochMilli(it).atZone(ZoneOffset.UTC).toLocalDate().toString()) }
                onDismiss()
            })
        },
        dismissButton = { QuietButton(stringResource(R.string.shell_cancel), onDismiss, mood = Mood.Quiet) },
    ) { DatePicker(picker) }
}

/** Chooses a place from all of the home's; `null` is no place. [exclude] and what is inside it are left out. */
@Composable
internal fun PlaceSheet(scope: Scope, exclude: String?, chosen: String?, onDismiss: () -> Unit, onPick: (String?) -> Unit) {
    var places by remember { mutableStateOf<List<PlaceInfo>>(emptyList()) }
    LaunchedEffect(Unit) { places = scope.model.read { core, space -> core.inventoryPlaces(space) }.orEmpty() }
    // As a tree: each place under the one it is in.
    val shown = places.filter { info -> exclude == null || (info.place.id != exclude && info.path.none { it.id == exclude }) }
    val children = shown.groupBy { it.path.lastOrNull()?.id }
    fun walk(parent: String?): List<PlaceInfo> = children[parent].orEmpty().flatMap { listOf(it) + walk(it.place.id) }
    Sheet(stringResource(R.string.stock_choose_place), onDismiss) {
        PlaceChoice(null, stringResource(R.string.stock_nowhere), 0, chosen == null) { onPick(null); onDismiss() }
        for (info in walk(null)) {
            PlaceChoice(info.place, placeName(info.place), info.path.size, chosen == info.place.id) { onPick(info.place.id); onDismiss() }
        }
    }
}

@Composable
private fun PlaceChoice(step: PlaceStep?, name: String, depth: Int, chosen: Boolean, onClick: () -> Unit) {
    val tones = Look.tones
    Row(
        Modifier
            .padding(start = 22.dp * depth.coerceAtMost(5))
            .fillMaxWidth()
            .clip(RoundedCornerShape(Radius.field))
            .background(if (chosen) tones.soft else if (depth == 0) tones.raised else tones.wash)
            .clickable(role = Role.RadioButton, onClick = onClick)
            .heightIn(min = 48.dp)
            .padding(horizontal = Space.m),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(Space.m),
    ) {
        Icon(
            step?.let(::placeIcon) ?: Icons.Filled.Place,
            contentDescription = null,
            tint = if (chosen) tones.onSoft else tones.inkSoft,
            modifier = Modifier.size(20.dp),
        )
        Text(name, style = if (depth == 0) MaterialTheme.typography.titleMedium else MaterialTheme.typography.bodyLarge, color = if (chosen) tones.onSoft else tones.ink)
    }
}

/** Names a box and says where it is; [box] `null` makes a new one in [parent]. */
@Composable
fun BoxSheet(scope: Scope, box: PlaceInfo?, parent: String?, above: (@Composable () -> Unit)?, onDismiss: () -> Unit) {
    var name by rememberSaveable { mutableStateOf(box?.place?.name.orEmpty()) }
    var place by rememberSaveable { mutableStateOf(parent) }
    var picking by remember { mutableStateOf(false) }
    val path = rememberPath(scope, place)
    val deleted = stringResource(R.string.shell_deleted, box?.place?.name.orEmpty())
    Sheet(
        box?.place?.name ?: stringResource(R.string.stock_new_box),
        onDismiss,
        save = stringResource(R.string.shell_save),
        canSave = name.isNotBlank(),
        onSave = {
            onDismiss()
            var made: String? = null
            scope.model.change(onDone = { if (box == null) scope.nav.open("inventory_places", made) }) { core, space ->
                made = core.saveBox(space, box?.place?.id, name, place)
            }
        },
        onDelete = box?.let {
            {
                onDismiss()
                scope.model.change(deleted, onDone = { scope.nav.back() }) { core, space -> core.deleteBox(space, it.place.id) }
            }
        },
        above = above,
    ) {
        Field(name, { name = it }, stringResource(R.string.stock_box_name), first = box == null)
        PickLine(Icons.Filled.Place, stringResource(R.string.stock_place), path, { picking = true })
        if (box != null) {
            Text(stringResource(R.string.stock_delete_box_text), style = MaterialTheme.typography.bodyMedium, color = Look.tones.inkSoft)
        }
    }
    if (picking) PlaceSheet(scope, exclude = box?.place?.id, chosen = place, onDismiss = { picking = false }) { place = it }
}

/** The code to stick on a box or a cupboard: scanning it opens the place. */
@Composable
private fun LabelSheet(place: PlaceStep, onDismiss: () -> Unit) {
    val name = placeName(place)
    Sheet(name, onDismiss) {
        Box(Modifier.fillMaxWidth(), contentAlignment = Alignment.Center) { CodePicture(placeLabel(place.id)) }
        Text(stringResource(R.string.stock_label_text, name), style = MaterialTheme.typography.bodyLarge, color = Look.tones.inkSoft)
    }
}
