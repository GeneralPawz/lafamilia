package io.generalpawz.lafamilia.ui

import android.content.Intent
import android.net.Uri
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.height
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.filled.MenuBook
import androidx.compose.material.icons.automirrored.filled.StickyNote2
import androidx.compose.material.icons.filled.Build
import androidx.compose.material.icons.filled.Cake
import androidx.compose.material.icons.filled.Call
import androidx.compose.material.icons.filled.Close
import androidx.compose.material.icons.filled.ContactPhone
import androidx.compose.material.icons.filled.Description
import androidx.compose.material.icons.filled.Event
import androidx.compose.material.icons.filled.Inventory2
import androidx.compose.material.icons.filled.MeetingRoom
import androidx.compose.material.icons.filled.Restaurant
import androidx.compose.material.icons.filled.Search
import androidx.compose.material.icons.filled.ShoppingCart
import androidx.compose.material.icons.filled.TaskAlt
import androidx.compose.material.icons.outlined.Search
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.stringResource
import io.generalpawz.lafamilia.R
import io.generalpawz.lafamilia.core.ContactInfo
import io.generalpawz.lafamilia.core.DocumentInfo
import io.generalpawz.lafamilia.core.Hit
import io.generalpawz.lafamilia.core.HitKind
import io.generalpawz.lafamilia.core.ItemInfo
import io.generalpawz.lafamilia.core.ListKind
import io.generalpawz.lafamilia.today
import io.generalpawz.lafamilia.ui.calendar.EventSheet
import io.generalpawz.lafamilia.ui.family.ContactSheet
import io.generalpawz.lafamilia.ui.family.DocumentSheet
import io.generalpawz.lafamilia.ui.kit.Badge
import io.generalpawz.lafamilia.ui.kit.Empty
import io.generalpawz.lafamilia.ui.kit.Field
import io.generalpawz.lafamilia.ui.kit.ListRow
import io.generalpawz.lafamilia.ui.kit.Page
import io.generalpawz.lafamilia.ui.kit.RoundButton
import io.generalpawz.lafamilia.ui.kit.Space
import io.generalpawz.lafamilia.ui.kit.group
import io.generalpawz.lafamilia.ui.stock.Editing
import io.generalpawz.lafamilia.ui.stock.ItemSheet
import io.generalpawz.lafamilia.ui.tasks.TaskSheet
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch

/** What a hit looks like, and the module whose colour it wears. */
private fun hitIcon(kind: HitKind): Pair<ImageVector, String> = when (kind) {
    HitKind.TASK -> Icons.Filled.TaskAlt to "tasks"
    HitKind.EVENT -> Icons.Filled.Event to "calendar"
    HitKind.BIRTHDAY -> Icons.Filled.Cake to "calendar"
    HitKind.ENTRY -> Icons.Filled.ShoppingCart to "lists"
    HitKind.RECIPE -> Icons.Filled.Restaurant to "kitchen"
    HitKind.ITEM -> Icons.Filled.Inventory2 to "inventory"
    HitKind.PLACE -> Icons.Filled.MeetingRoom to "home"
    HitKind.CONTACT -> Icons.Filled.ContactPhone to "family"
    HitKind.DOCUMENT -> Icons.Filled.Description to "family"
    HitKind.NOTE -> Icons.AutoMirrored.Filled.StickyNote2 to "family"
    HitKind.MANUAL -> Icons.AutoMirrored.Filled.MenuBook to "home"
    HitKind.MAINTENANCE -> Icons.Filled.Build to "home"
}

/** One search over everything the household keeps. What opens in a sheet leaves the results where they are. */
@Composable
fun Finder(scope: Scope) {
    val nav = scope.nav
    val context = LocalContext.current
    val coroutines = rememberCoroutineScope()
    var hits by remember { mutableStateOf<List<Hit>?>(null) }
    var task by remember { mutableStateOf<String?>(null) }
    var event by remember { mutableStateOf<Hit?>(null) }
    var item by remember { mutableStateOf<ItemInfo?>(null) }
    var contact by remember { mutableStateOf<ContactInfo?>(null) }
    var document by remember { mutableStateOf<DocumentInfo?>(null) }
    LaunchedEffect(scope.state.revision, nav.query) {
        // Not for every letter of somebody who types fast.
        if (hits != null) delay(90)
        hits = scope.model.read { core, space -> core.search(space, nav.query, today()) }
    }
    fun open(hit: Hit) {
        when (hit.kind) {
            HitKind.TASK -> task = hit.id
            HitKind.EVENT -> event = hit
            HitKind.BIRTHDAY -> nav.open("calendar_birthdays")
            HitKind.ENTRY -> coroutines.launch {
                val kind = scope.model.read { core, space -> core.list(space, hit.within.orEmpty()).info.kind }
                nav.open(
                    when (kind) {
                        ListKind.WISHES -> "lists_wishlists"
                        ListKind.SHOPPING -> "lists_shopping"
                        else -> "lists_custom"
                    },
                    hit.within,
                )
            }
            HitKind.RECIPE -> nav.open("kitchen_recipes", hit.id)
            HitKind.ITEM -> coroutines.launch { item = scope.model.read { core, space -> core.item(space, hit.id, today()) } }
            HitKind.PLACE -> nav.open("inventory_places", hit.id)
            HitKind.CONTACT -> coroutines.launch { contact = scope.model.read { core, space -> core.contacts(space, "").firstOrNull { it.id == hit.id } } }
            HitKind.DOCUMENT -> coroutines.launch { document = scope.model.read { core, space -> core.documents(space, today()).firstOrNull { it.id == hit.id } } }
            HitKind.NOTE -> nav.open("family_board")
            HitKind.MANUAL -> nav.open("home_manual")
            HitKind.MAINTENANCE -> nav.open("home_maintenance")
        }
    }
    val found = hits
    Page(stringResource(R.string.shell_search)) {
        item(key = "field") {
            Field(
                nav.query, { nav.query = it }, stringResource(R.string.shell_search_hint),
                first = nav.query.isEmpty(),
                leading = Icons.Filled.Search,
                trailing = if (nav.query.isEmpty()) {
                    null
                } else {
                    { IconButton(onClick = { nav.query = "" }) { Icon(Icons.Filled.Close, contentDescription = stringResource(R.string.shell_clear)) } }
                },
            )
        }
        when {
            nav.query.isBlank() -> item(key = "start") { Empty(Icons.Outlined.Search, stringResource(R.string.shell_search_title), stringResource(R.string.shell_search_text)) }
            found == null -> Unit
            found.isEmpty() -> item(key = "none") {
                Empty(Icons.Outlined.Search, stringResource(R.string.stock_search_empty), stringResource(R.string.stock_search_empty_text, nav.query.trim()))
            }
            else -> {
                item(key = "gap") { Spacer(Modifier.height(Space.m)) }
                group(found, key = { "${it.kind}${it.id}" }) { hit, shape ->
                    val (icon, module) = hitIcon(hit.kind)
                    ListRow(
                        hit.title,
                        supporting = listOfNotNull(hit.day?.let { dayText(it) }, hit.detail.ifEmpty { null }).joinToString(" · ").ifEmpty { null },
                        shape = shape,
                        leading = { Badge(icon, module = module) },
                        trailing = if (hit.kind == HitKind.CONTACT && hit.detail.isNotEmpty()) {
                            { RoundButton(Icons.Filled.Call, stringResource(R.string.folks_call, hit.title), { runCatching { context.startActivity(Intent(Intent.ACTION_DIAL, Uri.fromParts("tel", hit.detail, null))) } }) }
                        } else {
                            null
                        },
                        onClick = { open(hit) },
                    )
                }
            }
        }
    }
    task?.let { TaskSheet(scope, it, onDismiss = { task = null }) }
    event?.let { EventSheet(scope, it.id, it.day.orEmpty(), onDismiss = { event = null }) }
    item?.let { ItemSheet(scope, Editing.Existing(it), above = null, onDismiss = { item = null }) }
    contact?.let { ContactSheet(scope, it, above = null, onDismiss = { contact = null }) }
    document?.let { DocumentSheet(scope, it, above = null, onDismiss = { document = null }) }
}
