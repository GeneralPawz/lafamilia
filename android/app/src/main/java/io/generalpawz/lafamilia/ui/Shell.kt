package io.generalpawz.lafamilia.ui

import android.graphics.Bitmap
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.text.selection.SelectionContainer
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.Add
import androidx.compose.material.icons.filled.Delete
import androidx.compose.material.icons.filled.Inbox
import androidx.compose.material.icons.filled.Today
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Button
import androidx.compose.material3.Card
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.FilterChip
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.ModalBottomSheet
import androidx.compose.material3.NavigationBar
import androidx.compose.material3.NavigationBarItem
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Scaffold
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.unit.dp
import com.google.zxing.BarcodeFormat
import com.journeyapps.barcodescanner.BarcodeEncoder
import com.journeyapps.barcodescanner.ScanContract
import com.journeyapps.barcodescanner.ScanOptions
import io.generalpawz.lafamilia.AppModel
import io.generalpawz.lafamilia.Note
import io.generalpawz.lafamilia.R
import io.generalpawz.lafamilia.UiState
import io.generalpawz.lafamilia.core.Account
import io.generalpawz.lafamilia.core.CoreException
import io.generalpawz.lafamilia.core.HouseholdInfo
import io.generalpawz.lafamilia.core.InvitationInfo
import io.generalpawz.lafamilia.core.MemberRole
import io.generalpawz.lafamilia.core.ServerInfo
import io.generalpawz.lafamilia.ui.home.Maintenance
import io.generalpawz.lafamilia.ui.home.Manual
import io.generalpawz.lafamilia.ui.home.Meters
import io.generalpawz.lafamilia.ui.home.PlanEditor
import io.generalpawz.lafamilia.ui.home.Rooms
import io.generalpawz.lafamilia.ui.home.View3D
import io.generalpawz.lafamilia.ui.stock.Expiring
import io.generalpawz.lafamilia.ui.stock.LowStock
import io.generalpawz.lafamilia.ui.stock.Places
import io.generalpawz.lafamilia.ui.stock.Scan
import io.generalpawz.lafamilia.ui.stock.Search
import io.generalpawz.lafamilia.ui.stock.StockNav

private const val TODAY = "today"
private const val INBOX = "inbox"

/**
 * The app once somebody is signed in: the main pane, the bar of three
 * below it, and the radial menu in the pane's corner.
 */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun Shell(model: AppModel, state: UiState, server: ServerInfo, account: Account) {
    // What the main pane shows: Today, Inbox, or a section of the menu by its id.
    var place by rememberSaveable { mutableStateOf(TODAY) }
    var adding by rememberSaveable { mutableStateOf(false) }
    // The place the inventory has open (`null`: the whole home), and what the 3D view marks.
    var stockAt by rememberSaveable { mutableStateOf<String?>(null) }
    var highlight by rememberSaveable { mutableStateOf<String?>(null) }
    var highlightLevel by rememberSaveable { mutableStateOf<Int?>(null) }
    val nav = StockNav(
        openPlace = {
            stockAt = it
            place = "inventory_places"
        },
        showInHome = { id, level ->
            highlight = id
            highlightLevel = level
            place = "home_view_3d"
        },
    )

    Scaffold(
        bottomBar = {
            NavigationBar {
                NavigationBarItem(
                    selected = place == TODAY,
                    onClick = { place = TODAY },
                    icon = { Icon(Icons.Filled.Today, contentDescription = null) },
                    label = { Text(stringResource(R.string.shell_today)) },
                )
                NavigationBarItem(
                    selected = false,
                    onClick = { adding = true },
                    icon = { Icon(Icons.Filled.Add, contentDescription = null) },
                    label = { Text(stringResource(R.string.shell_add)) },
                )
                NavigationBarItem(
                    selected = place == INBOX,
                    onClick = { place = INBOX },
                    icon = { Icon(Icons.Filled.Inbox, contentDescription = null) },
                    label = { Text(stringResource(R.string.shell_inbox)) },
                )
            }
        },
    ) { insets ->
        Box(Modifier.fillMaxSize().padding(insets)) {
            val household = state.household
            val plan = state.plan
            val canEdit = household != null && household.role != MemberRole.GUEST
            when {
                // The plan and the model take the whole pane.
                plan != null && place == "home_plan" -> PlanEditor(model, plan, canEdit, onContents = nav.openPlace)
                plan != null && place == "home_view_3d" -> View3D(
                    model, plan, highlight, highlightLevel,
                    onClearHighlight = {
                        highlight = null
                        highlightLevel = null
                    },
                )
                else -> Column(
                    modifier = Modifier.fillMaxSize().padding(horizontal = 20.dp).padding(top = 20.dp),
                    verticalArrangement = Arrangement.spacedBy(12.dp),
                ) {
                    when {
                        place == INBOX -> Inbox(state, server, account, onSync = model::sync, onSignOut = model::signOut)
                        household == null -> NoHousehold(state, account, onFound = model::foundHousehold, onJoin = model::join)
                        place == TODAY -> Today(state, household, account, onOpen = { place = it })
                        place == "family_board" -> Board(state.notes, onUnpin = model::unpin)
                        place == "family_members" -> Members(household, account, onInvite = model::invite)
                        place == "home_rooms" && plan != null -> Rooms(model, plan, canEdit)
                        place == "home_maintenance" -> Maintenance(model, state.jobs, plan, canEdit)
                        place == "home_meters" -> Meters(model, state.meters, canEdit)
                        place == "home_manual" -> Manual(model, state.manual, canEdit)
                        place == "inventory_places" -> Places(model, state, stockAt, canEdit, nav)
                        place == "inventory_search" -> Search(model, state, canEdit, nav)
                        place == "inventory_scan" -> Scan(model, canEdit, nav)
                        place == "inventory_expiring" -> Expiring(model, state, canEdit, nav)
                        place == "inventory_low_stock" -> LowStock(model, state, canEdit, nav)
                        else -> Coming(place)
                    }
                }
            }
            // Something a change ran into, said once.
            if (household != null) {
                shellProblem(state)?.let { problem ->
                    Surface(
                        color = MaterialTheme.colorScheme.errorContainer,
                        shape = MaterialTheme.shapes.medium,
                        modifier = Modifier.align(Alignment.TopCenter).padding(12.dp),
                    ) {
                        Row(Modifier.padding(start = 16.dp), verticalAlignment = Alignment.CenterVertically) {
                            Text(problem, color = MaterialTheme.colorScheme.onErrorContainer, modifier = Modifier.weight(1f))
                            TextButton(onClick = model::clearError) { Text(stringResource(R.string.shell_dismiss)) }
                        }
                    }
                }
            }
            if (household != null) {
                Radial(state.menu, current = place.takeIf { it != TODAY && it != INBOX }, onOpen = {
                    // The radial opens the inventory at the whole home, and the 3D view unmarked.
                    if (it == "inventory_places") stockAt = null
                    if (it == "home_view_3d") highlight = null
                    place = it
                })
            }
        }
    }

    if (adding) {
        ModalBottomSheet(onDismissRequest = { adding = false }) {
            var text by rememberSaveable { mutableStateOf("") }
            Column(
                Modifier.fillMaxWidth().padding(horizontal = 24.dp).padding(bottom = 24.dp).imePadding(),
                verticalArrangement = Arrangement.spacedBy(12.dp),
            ) {
                Text(stringResource(R.string.shell_new_note), style = MaterialTheme.typography.titleLarge)
                OutlinedTextField(
                    value = text,
                    onValueChange = { text = it },
                    label = { Text(stringResource(R.string.shell_board_hint)) },
                    minLines = 2,
                    modifier = Modifier.fillMaxWidth(),
                )
                Button(
                    onClick = {
                        model.pin(text)
                        adding = false
                        place = "family_board"
                    },
                    enabled = text.isNotBlank() && state.household != null,
                    modifier = Modifier.fillMaxWidth(),
                ) { Text(stringResource(R.string.shell_pin)) }
            }
        }
    }

    state.invitation?.let { InvitationDialog(it, onClose = model::closeInvitation) }
}

@Composable
private fun Heading(text: String) {
    Text(text, style = MaterialTheme.typography.headlineMedium)
}

@Composable
private fun SyncLine(state: UiState) {
    val text = when {
        state.online == false -> stringResource(R.string.shell_offline)
        state.waiting > 0 -> stringResource(R.string.shell_waiting, state.waiting.toString())
        else -> stringResource(R.string.shell_synced)
    }
    Text(text, style = MaterialTheme.typography.bodyMedium, color = MaterialTheme.colorScheme.onSurfaceVariant)
}

@Composable
private fun Today(state: UiState, household: HouseholdInfo, account: Account, onOpen: (String) -> Unit) {
    Heading(stringResource(R.string.shell_greeting, account.name))
    Text(household.name, style = MaterialTheme.typography.titleMedium)
    SyncLine(state)
    if (state.expiringSoon > 0) {
        TextButton(onClick = { onOpen("inventory_expiring") }) {
            Text(stringResource(R.string.stock_today_expiring, state.expiringSoon.toString()))
        }
    }
    if (state.runningLow > 0) {
        TextButton(onClick = { onOpen("inventory_low_stock") }) {
            Text(stringResource(R.string.stock_today_low, state.runningLow.toString()))
        }
    }
    state.notes.take(3).forEach { NoteCard(it, onUnpin = null) }
}

@Composable
private fun Inbox(state: UiState, server: ServerInfo, account: Account, onSync: () -> Unit, onSignOut: () -> Unit) {
    Heading(stringResource(R.string.shell_inbox))
    SyncLine(state)
    OutlinedButton(onClick = onSync) { Text(stringResource(R.string.shell_sync_now)) }
    Spacer(Modifier.height(12.dp))
    Text(stringResource(R.string.shell_account), style = MaterialTheme.typography.titleMedium)
    Text(stringResource(R.string.app_signed_in_as, account.name))
    account.email?.let { Text(it, color = MaterialTheme.colorScheme.onSurfaceVariant) }
    if (account.instanceAdmin) {
        Text(stringResource(R.string.app_administrator), color = MaterialTheme.colorScheme.tertiary)
    }
    Text("${server.name} · ${server.url}", style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant)
    OutlinedButton(onClick = onSignOut, enabled = state.busy == null) { Text(stringResource(R.string.app_sign_out)) }
}

@Composable
private fun NoHousehold(state: UiState, account: Account, onFound: (String) -> Unit, onJoin: (String) -> Unit) {
    val busy = state.busy != null
    if (account.instanceAdmin) {
        var name by rememberSaveable { mutableStateOf("") }
        Heading(stringResource(R.string.shell_found_title))
        Text(stringResource(R.string.shell_found_text))
        OutlinedTextField(
            value = name,
            onValueChange = { name = it },
            label = { Text(stringResource(R.string.shell_household_name)) },
            singleLine = true,
            modifier = Modifier.fillMaxWidth(),
        )
        Button(onClick = { onFound(name) }, enabled = !busy && name.isNotBlank(), modifier = Modifier.fillMaxWidth()) {
            Text(stringResource(R.string.shell_found))
        }
        Spacer(Modifier.height(12.dp))
    }
    var code by rememberSaveable { mutableStateOf("") }
    val scanner = rememberLauncherForActivityResult(ScanContract()) { result -> result.contents?.let(onJoin) }
    val prompt = stringResource(R.string.app_scan_prompt)
    if (!account.instanceAdmin) Heading(stringResource(R.string.shell_no_household_title))
    Text(stringResource(R.string.shell_no_household_text))
    OutlinedTextField(
        value = code,
        onValueChange = { code = it },
        label = { Text(stringResource(R.string.shell_invitation_hint)) },
        singleLine = true,
        modifier = Modifier.fillMaxWidth(),
    )
    Row(horizontalArrangement = Arrangement.spacedBy(12.dp)) {
        Button(onClick = { onJoin(code) }, enabled = !busy && code.isNotBlank()) { Text(stringResource(R.string.shell_join)) }
        OutlinedButton(
            onClick = {
                scanner.launch(
                    ScanOptions().setDesiredBarcodeFormats(ScanOptions.QR_CODE).setPrompt(prompt)
                        .setBeepEnabled(false).setOrientationLocked(false),
                )
            },
            enabled = !busy,
        ) { Text(stringResource(R.string.shell_scan_invitation)) }
    }
    shellProblem(state)?.let { Text(it, color = MaterialTheme.colorScheme.error) }
}

@Composable
private fun Board(notes: List<Note>, onUnpin: (String) -> Unit) {
    Heading(stringResource(R.string.nav_family_board))
    if (notes.isEmpty()) {
        Text(stringResource(R.string.shell_board_empty), color = MaterialTheme.colorScheme.onSurfaceVariant)
    }
    LazyColumn(verticalArrangement = Arrangement.spacedBy(8.dp)) {
        items(notes, key = { it.id }) { note -> NoteCard(note, onUnpin) }
        // Room for the orb, so that the last note is not under it.
        item { Spacer(Modifier.height(88.dp)) }
    }
}

@Composable
private fun NoteCard(note: Note, onUnpin: ((String) -> Unit)?) {
    Card(Modifier.fillMaxWidth()) {
        Row(Modifier.padding(start = 16.dp, top = 8.dp, bottom = 8.dp, end = 4.dp), verticalAlignment = Alignment.CenterVertically) {
            Column(Modifier.weight(1f).padding(vertical = 6.dp)) {
                Text(note.text, style = MaterialTheme.typography.bodyLarge)
                if (note.author.isNotEmpty()) {
                    Text(note.author, style = MaterialTheme.typography.labelMedium, color = MaterialTheme.colorScheme.onSurfaceVariant)
                }
            }
            if (onUnpin != null) {
                IconButton(onClick = { onUnpin(note.id) }) {
                    Icon(Icons.Filled.Delete, contentDescription = stringResource(R.string.shell_delete))
                }
            }
        }
    }
}

@Composable
private fun roleName(role: MemberRole): String = stringResource(
    when (role) {
        MemberRole.ADMIN -> R.string.shell_role_admin
        MemberRole.ADULT -> R.string.shell_role_adult
        MemberRole.TEEN -> R.string.shell_role_teen
        MemberRole.CHILD -> R.string.shell_role_child
        MemberRole.GUEST -> R.string.shell_role_guest
    },
)

@Composable
private fun Members(household: HouseholdInfo, account: Account, onInvite: (MemberRole) -> Unit) {
    var choosing by rememberSaveable { mutableStateOf(false) }
    Heading(stringResource(R.string.nav_family_members))
    Text(household.name, style = MaterialTheme.typography.titleMedium)
    for (member in household.members) {
        Row(verticalAlignment = Alignment.CenterVertically, modifier = Modifier.padding(vertical = 4.dp)) {
            Box(Modifier.size(36.dp).background(MaterialTheme.colorScheme.primaryContainer, CircleShape), Alignment.Center) {
                Text(member.name.take(1).uppercase(), color = MaterialTheme.colorScheme.onPrimaryContainer)
            }
            Column(Modifier.padding(start = 12.dp)) {
                val you = if (member.personId == account.personId) " (${stringResource(R.string.shell_you)})" else ""
                Text(member.name + you, style = MaterialTheme.typography.bodyLarge)
                Text(roleName(member.role), style = MaterialTheme.typography.labelMedium, color = MaterialTheme.colorScheme.onSurfaceVariant)
            }
        }
    }
    if (household.role == MemberRole.ADMIN) {
        Button(onClick = { choosing = true }) { Text(stringResource(R.string.shell_members_invite)) }
    }
    if (choosing) {
        var role by remember { mutableStateOf(MemberRole.ADULT) }
        AlertDialog(
            onDismissRequest = { choosing = false },
            title = { Text(stringResource(R.string.shell_invite_role)) },
            text = {
                Column {
                    for (option in MemberRole.entries) {
                        FilterChip(selected = role == option, onClick = { role = option }, label = { Text(roleName(option)) })
                    }
                }
            },
            confirmButton = {
                TextButton(onClick = {
                    choosing = false
                    onInvite(role)
                }) { Text(stringResource(R.string.shell_members_invite)) }
            },
        )
    }
}

@Composable
private fun InvitationDialog(invitation: InvitationInfo, onClose: () -> Unit) {
    val code: Bitmap = remember(invitation.link) {
        BarcodeEncoder().encodeBitmap(invitation.link, BarcodeFormat.QR_CODE, 640, 640)
    }
    AlertDialog(
        onDismissRequest = onClose,
        title = { Text(stringResource(R.string.shell_members_invite)) },
        text = {
            Column(horizontalAlignment = Alignment.CenterHorizontally, verticalArrangement = Arrangement.spacedBy(12.dp)) {
                Text(stringResource(R.string.shell_invite_text))
                Image(code.asImageBitmap(), contentDescription = null, modifier = Modifier.size(220.dp))
                SelectionContainer { Text(invitation.code, fontFamily = FontFamily.Monospace, style = MaterialTheme.typography.bodySmall) }
            }
        },
        confirmButton = { TextButton(onClick = onClose) { Text(stringResource(R.string.shell_done)) } },
    )
}

@Composable
private fun Coming(section: String) {
    val context = LocalContext.current
    Heading(navLabel(context, section))
    Text(stringResource(R.string.shell_coming), color = MaterialTheme.colorScheme.onSurfaceVariant)
}

/** What went wrong in the shell, in the person's words. */
@Composable
private fun shellProblem(state: UiState): String? = when (val error = state.error) {
    null -> null
    is CoreException.Offline -> stringResource(R.string.shell_offline)
    is CoreException.Invalid -> stringResource(R.string.app_error_generic, error.reason)
    is CoreException.Server -> when (error.code) {
        "invalid_invitation" -> stringResource(R.string.shell_invitation_failed)
        "forbidden" -> stringResource(R.string.shell_not_allowed)
        else -> stringResource(R.string.app_error_generic, "${error.status} ${error.code}")
    }
    else -> stringResource(R.string.app_error_generic, error.message ?: "")
}
