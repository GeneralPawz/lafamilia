package io.generalpawz.lafamilia.ui.lists

import android.content.Intent
import android.net.Uri
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.text.selection.SelectionContainer
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.filled.OpenInNew
import androidx.compose.material.icons.filled.CardGiftcard
import androidx.compose.material.icons.filled.Edit
import androidx.compose.material.icons.filled.Favorite
import androidx.compose.material.icons.filled.FavoriteBorder
import androidx.compose.material.icons.filled.Link
import androidx.compose.material.icons.filled.Redeem
import androidx.compose.material.icons.filled.Share
import androidx.compose.material.icons.outlined.CardGiftcard
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.pluralStringResource
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.unit.dp
import io.generalpawz.lafamilia.R
import io.generalpawz.lafamilia.core.EntryDraft
import io.generalpawz.lafamilia.core.EntryInfo
import io.generalpawz.lafamilia.core.ListInfo
import io.generalpawz.lafamilia.core.ListKind
import io.generalpawz.lafamilia.core.MemberRole
import io.generalpawz.lafamilia.core.ReservationInfo
import io.generalpawz.lafamilia.core.ShareInfo
import io.generalpawz.lafamilia.ui.Scope
import io.generalpawz.lafamilia.ui.family.CodePicture
import io.generalpawz.lafamilia.ui.firstName
import io.generalpawz.lafamilia.ui.home.money
import io.generalpawz.lafamilia.ui.home.numberToEdit
import io.generalpawz.lafamilia.ui.home.typedNumber
import io.generalpawz.lafamilia.ui.kit.Avatar
import io.generalpawz.lafamilia.ui.kit.Badge
import io.generalpawz.lafamilia.ui.kit.Empty
import io.generalpawz.lafamilia.ui.kit.Field
import io.generalpawz.lafamilia.ui.kit.ListRow
import io.generalpawz.lafamilia.ui.kit.Look
import io.generalpawz.lafamilia.ui.kit.MainButton
import io.generalpawz.lafamilia.ui.kit.Mood
import io.generalpawz.lafamilia.ui.kit.Page
import io.generalpawz.lafamilia.ui.kit.Pill
import io.generalpawz.lafamilia.ui.kit.QuietButton
import io.generalpawz.lafamilia.ui.kit.RoundButton
import io.generalpawz.lafamilia.ui.kit.Sheet
import io.generalpawz.lafamilia.ui.kit.SideButton
import io.generalpawz.lafamilia.ui.kit.Space
import io.generalpawz.lafamilia.ui.kit.group
import io.generalpawz.lafamilia.ui.kit.section
import io.generalpawz.lafamilia.ui.loaded
import io.generalpawz.lafamilia.ui.member
import kotlinx.coroutines.launch

/** Everybody's wishlists; one's own first. */
@Composable
fun Wishlists(scope: Scope, at: String?) {
    if (at != null) {
        Wishlist(scope, at)
        return
    }
    val me = scope.account.personId
    val lists = scope.loaded { core, space -> core.lists(space, me).filter { it.kind == ListKind.WISHES } }
    val headings = stringResource(R.string.lists_my_wishes) to stringResource(R.string.lists_others_wishes)
    Page(stringResource(R.string.nav_lists_wishlists)) {
        lists ?: return@Page
        val (mine, others) = lists.partition { it.owner == me }
        if (mine.isEmpty()) {
            item(key = "empty") {
                Empty(
                    Icons.Outlined.CardGiftcard,
                    stringResource(R.string.lists_wishes_empty_title),
                    stringResource(R.string.lists_wishes_empty),
                    action = stringResource(R.string.lists_wishlist_new).takeIf { scope.canEdit },
                    onAction = { scope.nav.adding = "wishlist" },
                )
            }
        } else {
            if (others.isNotEmpty()) section(headings.first)
            wishlists(scope, mine)
        }
        if (others.isNotEmpty()) section(headings.second)
        wishlists(scope, others)
    }
}

private fun androidx.compose.foundation.lazy.LazyListScope.wishlists(scope: Scope, lists: List<ListInfo>) =
    group(lists, key = { it.id }) { list, shape ->
        val owner = scope.member(list.owner)
        ListRow(
            list.name,
            supporting = listOf(scope.firstName(list.owner), pluralStringResource(R.plurals.lists_wishes, list.open.toInt(), list.open.toString())).filter { it.isNotEmpty() }.joinToString(" · "),
            shape = shape,
            leading = { if (owner != null) Avatar(owner.name, owner.personId) else Badge(Icons.Filled.CardGiftcard) },
            onClick = { scope.nav.open("lists_wishlists", list.id) },
        )
    }

/** A wishlist. Its owner writes it and shares it; the others see what is taken, the owner does not. */
@Composable
private fun Wishlist(scope: Scope, id: String) {
    val view = scope.loaded(id) { core, space -> core.list(space, id) } ?: return
    val list = view.info
    val mine = list.owner == scope.account.personId
    val coroutines = rememberCoroutineScope()
    var turn by remember { mutableIntStateOf(0) }
    var taken by remember { mutableStateOf<List<ReservationInfo>>(emptyList()) }
    // The server keeps promises to itself: they are never on the owner's phone.
    LaunchedEffect(turn, id, mine) { if (!mine) taken = scope.model.quietly { core, space -> core.reservations(space, id) }.orEmpty() }
    var editing by remember { mutableStateOf<EntryInfo?>(null) }
    var editingList by remember { mutableStateOf(false) }
    var sharing by remember { mutableStateOf(false) }
    val wishes = view.open.flatMap { it.entries }
    val fulfilled = stringResource(R.string.lists_fulfilled)
    Page(
        list.name,
        subtitle = if (mine) stringResource(R.string.lists_wishes_mine) else stringResource(R.string.lists_wishes_of, scope.member(list.owner)?.name.orEmpty()),
        actions = {
            if (scope.canEdit) RoundButton(Icons.Filled.Share, stringResource(R.string.lists_share), { sharing = true })
            if (scope.canEdit && mine) RoundButton(Icons.Filled.Edit, stringResource(R.string.shell_edit), { editingList = true })
        },
    ) {
        if (wishes.isEmpty()) {
            item(key = "empty") {
                Empty(
                    Icons.Outlined.CardGiftcard,
                    stringResource(R.string.lists_wishes_none_title),
                    stringResource(if (mine) R.string.lists_wishes_none_mine else R.string.lists_wishes_none),
                    action = stringResource(R.string.lists_wish_new).takeIf { mine && scope.canEdit },
                    onAction = { scope.nav.adding = "wish" },
                )
            }
        }
        group(wishes, key = { it.id }) { wish, shape ->
            val by = taken.firstOrNull { it.entry == wish.id }
            WishRow(scope, wish, shape, mine, by, onReserve = { on ->
                coroutines.launch {
                    scope.model.read { core, space -> core.reserve(space, id, wish.id, on) }
                    turn += 1
                }
            }, onEdit = { editing = wish })
        }
        if (view.done.isNotEmpty()) {
            section(fulfilled, key = "done")
            group(view.done, key = { it.id }) { wish, shape -> WishRow(scope, wish, shape, mine, null, onReserve = {}, onEdit = { editing = wish }) }
        }
    }
    editing?.let { WishSheet(scope, id, it, above = null, onDismiss = { editing = null }) }
    if (editingList) ListSheet(scope, list, ListKind.WISHES, onDismiss = { editingList = false })
    if (sharing) ShareSheet(scope, id, mine, onDismiss = { sharing = false })
}

@Composable
private fun WishRow(
    scope: Scope,
    wish: EntryInfo,
    shape: androidx.compose.ui.graphics.Shape,
    mine: Boolean,
    by: ReservationInfo?,
    onReserve: (Boolean) -> Unit,
    onEdit: () -> Unit,
) {
    val context = LocalContext.current
    val myPromise = by?.name == scope.account.name
    ListRow(
        wish.name,
        supporting = listOf(wish.note, wish.price?.let { stringResource(R.string.lists_price, money(it)) }.orEmpty()).filter { it.isNotEmpty() }.joinToString(" · "),
        shape = shape,
        leading = { Hearts(wish.stars.toInt()) },
        quiet = wish.doneAt != null,
        below = if (mine || wish.doneAt != null) {
            null
        } else {
            {
                Row(Modifier.padding(top = Space.s), verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(Space.s)) {
                    when {
                        by == null -> SideButton(stringResource(R.string.lists_reserve), { onReserve(true) }, icon = Icons.Filled.Redeem)
                        myPromise -> {
                            Pill(stringResource(R.string.lists_reserved_by_me), Mood.Good, icon = Icons.Filled.Redeem)
                            QuietButton(stringResource(R.string.lists_unreserve), { onReserve(false) }, mood = Mood.Quiet)
                        }
                        else -> Pill(stringResource(R.string.lists_reserved_by, by.name), Mood.Good, icon = Icons.Filled.Redeem)
                    }
                }
            }
        },
        trailing = {
            if (wish.link.isNotEmpty()) {
                IconButton(onClick = { runCatching { context.startActivity(Intent(Intent.ACTION_VIEW, Uri.parse(wish.link))) } }) {
                    Icon(Icons.AutoMirrored.Filled.OpenInNew, contentDescription = stringResource(R.string.lists_open_link), tint = Look.tones.accent)
                }
            }
        },
        onClick = onEdit.takeIf { mine && scope.canEdit },
    )
}

/** How much something is wanted, as one to three hearts. */
@Composable
private fun Hearts(stars: Int) {
    Column(Modifier.size(width = 30.dp, height = 42.dp), verticalArrangement = Arrangement.Center, horizontalAlignment = Alignment.CenterHorizontally) {
        Icon(
            if (stars > 0) Icons.Filled.Favorite else Icons.Filled.FavoriteBorder,
            contentDescription = pluralStringResource(R.plurals.lists_hearts, stars, stars.toString()),
            tint = if (stars > 0) Look.of("health").accent else Look.tones.inkSoft,
            modifier = Modifier.size((18 + 4 * stars).dp),
        )
    }
}

@Composable
fun WishSheet(scope: Scope, list: String, wish: EntryInfo?, above: (@Composable () -> Unit)?, onDismiss: () -> Unit) {
    var name by rememberSaveable { mutableStateOf(wish?.name.orEmpty()) }
    var link by rememberSaveable { mutableStateOf(wish?.link.orEmpty()) }
    var price by rememberSaveable { mutableStateOf(wish?.price?.let { numberToEdit(it) }.orEmpty()) }
    var note by rememberSaveable { mutableStateOf(wish?.note.orEmpty()) }
    var stars by rememberSaveable { mutableIntStateOf(wish?.stars?.toInt() ?: 1) }
    val amount = typedNumber(price)
    val linkFits = link.isBlank() || link.startsWith("https://") || link.startsWith("http://")
    val deleted = stringResource(R.string.shell_deleted, wish?.name.orEmpty())
    val granted = stringResource(R.string.lists_granted, wish?.name.orEmpty())
    Sheet(
        wish?.name ?: stringResource(R.string.lists_wish_new),
        onDismiss,
        save = stringResource(R.string.shell_save),
        canSave = name.isNotBlank() && linkFits && (price.isBlank() || amount != null),
        onSave = {
            onDismiss()
            val draft = EntryDraft(wish?.id.orEmpty(), list, name, null, "", note, link.trim(), amount, stars.toUByte(), "", null, wish?.by ?: scope.account.personId)
            scope.model.change { core, space -> core.saveEntry(space, draft) }
        },
        onDelete = wish?.let {
            {
                onDismiss()
                scope.model.change(deleted) { core, space -> core.deleteEntry(space, it.id) }
            }
        },
        above = above,
    ) {
        Field(name, { name = it }, stringResource(R.string.lists_wish_name), first = wish == null)
        Row(verticalAlignment = Alignment.CenterVertically) {
            Text(stringResource(R.string.lists_wanted), style = MaterialTheme.typography.bodyLarge, modifier = Modifier.weight(1f))
            for (each in 1..3) {
                IconButton(onClick = { stars = if (stars == each) each - 1 else each }) {
                    Icon(
                        if (each <= stars) Icons.Filled.Favorite else Icons.Filled.FavoriteBorder,
                        contentDescription = pluralStringResource(R.plurals.lists_hearts, each, each.toString()),
                        tint = Look.of("health").accent,
                        modifier = Modifier.size(28.dp),
                    )
                }
            }
        }
        Field(link, { link = it.trim() }, stringResource(R.string.lists_link), keyboard = KeyboardType.Uri, leading = Icons.Filled.Link, error = if (linkFits) null else stringResource(R.string.lists_link_wrong))
        Field(price, { price = it }, stringResource(R.string.lists_wish_price), keyboard = KeyboardType.Decimal, suffix = "€")
        Field(note, { note = it }, stringResource(R.string.lists_wish_note), lines = 2)
        if (wish != null) {
            SideButton(stringResource(if (wish.doneAt == null) R.string.lists_grant else R.string.lists_wish_again), {
                onDismiss()
                scope.model.change(granted.takeIf { wish.doneAt == null }) { core, space -> core.tickEntry(space, wish.id, scope.account.personId, wish.doneAt == null) }
            }, wide = true, icon = Icons.Filled.Redeem)
        }
    }
}

/** Links for relatives without the app. */
@Composable
private fun ShareSheet(scope: Scope, list: String, mine: Boolean, onDismiss: () -> Unit) {
    val context = LocalContext.current
    val coroutines = rememberCoroutineScope()
    var shares by remember { mutableStateOf<List<ShareInfo>>(emptyList()) }
    var made by remember { mutableStateOf<ShareInfo?>(null) }
    var turn by remember { mutableIntStateOf(0) }
    LaunchedEffect(turn) { shares = scope.model.quietly { core, space -> core.wishlistShares(space, list) }.orEmpty() }
    val url = made?.url
    val young = scope.household.role == MemberRole.CHILD || scope.household.role == MemberRole.GUEST
    Sheet(stringResource(R.string.lists_share), onDismiss) {
        Text(stringResource(if (young) R.string.lists_share_ask else R.string.lists_share_text), style = MaterialTheme.typography.bodyLarge)
        if (mine && !young) Text(stringResource(R.string.lists_share_own), style = MaterialTheme.typography.bodyMedium, color = Look.tones.inkSoft)
        if (url != null) {
            Box(Modifier.fillMaxWidth(), contentAlignment = Alignment.Center) { CodePicture(url) }
            SelectionContainer { Text(url, style = MaterialTheme.typography.bodySmall, color = Look.tones.inkSoft) }
            MainButton(stringResource(R.string.lists_share_send), {
                context.startActivity(Intent.createChooser(Intent(Intent.ACTION_SEND).setType("text/plain").putExtra(Intent.EXTRA_TEXT, url), null))
            }, icon = Icons.Filled.Share)
        } else if (!young) {
            MainButton(stringResource(R.string.lists_share_make), {
                coroutines.launch {
                    made = scope.model.read { core, space -> core.shareWishlist(space, list) }
                    turn += 1
                }
            }, icon = Icons.Filled.Link)
        }
        for (share in shares.filter { it.id != made?.id }) {
            Row(verticalAlignment = Alignment.CenterVertically) {
                Column(Modifier.weight(1f)) {
                    Text(stringResource(R.string.lists_share_from, android.text.format.DateUtils.formatDateTime(context, share.createdMs, 0)), style = MaterialTheme.typography.bodyLarge)
                    share.lastReadMs?.let {
                        Text(stringResource(R.string.lists_share_seen, android.text.format.DateUtils.formatDateTime(context, it, 0)), style = MaterialTheme.typography.bodySmall, color = Look.tones.inkSoft)
                    }
                }
                QuietButton(stringResource(R.string.lists_share_end), {
                    coroutines.launch {
                        scope.model.read { core, space -> core.unshareWishlist(space, list, share.id) }
                        turn += 1
                    }
                }, mood = Mood.Alarm)
            }
        }
    }
}

/** What the others wish for, person by person, and what one has promised oneself. */
@Composable
fun Gifts(scope: Scope) {
    val me = scope.account.personId
    val lists = scope.loaded { core, space ->
        core.lists(space, me).filter { it.kind == ListKind.WISHES && it.owner != me }.map { core.list(space, it.id) }
    }
    val coroutines = rememberCoroutineScope()
    var turn by remember { mutableIntStateOf(0) }
    var taken by remember { mutableStateOf<Map<String, List<ReservationInfo>>>(emptyMap()) }
    LaunchedEffect(lists, turn) {
        taken = lists.orEmpty().associate { view -> view.info.id to scope.model.quietly { core, space -> core.reservations(space, view.info.id) }.orEmpty() }
    }
    val promised = lists.orEmpty().sumOf { view -> taken[view.info.id].orEmpty().count { it.name == scope.account.name } }
    Page(
        stringResource(R.string.nav_lists_gifts),
        subtitle = if (promised > 0) pluralStringResource(R.plurals.lists_promised, promised, promised.toString()) else null,
    ) {
        lists ?: return@Page
        if (lists.all { view -> view.open.all { it.entries.isEmpty() } }) {
            item(key = "empty") { Empty(Icons.Filled.Redeem, stringResource(R.string.lists_gifts_empty_title), stringResource(R.string.lists_gifts_empty)) }
        }
        for (view in lists) {
            val wishes = view.open.flatMap { it.entries }
            if (wishes.isEmpty()) continue
            section(listOf(scope.member(view.info.owner)?.name.orEmpty(), view.info.name).filter { it.isNotEmpty() }.joinToString(" · "), key = view.info.id)
            group(wishes, key = { it.id }) { wish, shape ->
                WishRow(scope, wish, shape, mine = false, by = taken[view.info.id].orEmpty().firstOrNull { it.entry == wish.id }, onReserve = { on ->
                    coroutines.launch {
                        scope.model.read { core, space -> core.reserve(space, view.info.id, wish.id, on) }
                        turn += 1
                    }
                }, onEdit = {})
            }
        }
    }
}
