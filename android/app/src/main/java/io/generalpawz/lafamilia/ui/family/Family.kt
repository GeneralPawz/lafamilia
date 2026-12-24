package io.generalpawz.lafamilia.ui.family

import android.text.format.DateUtils
import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.asPaddingValues
import androidx.compose.foundation.layout.aspectRatio
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.statusBars
import androidx.compose.foundation.lazy.staggeredgrid.LazyVerticalStaggeredGrid
import androidx.compose.foundation.lazy.staggeredgrid.StaggeredGridCells
import androidx.compose.foundation.lazy.staggeredgrid.StaggeredGridItemSpan
import androidx.compose.foundation.lazy.staggeredgrid.items
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.selection.SelectionContainer
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.ChildCare
import androidx.compose.material.icons.filled.Edit
import androidx.compose.material.icons.filled.MailOutline
import androidx.compose.material.icons.filled.PersonAdd
import androidx.compose.material.icons.filled.PersonRemove
import androidx.compose.material.icons.outlined.PushPin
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
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.res.pluralStringResource
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import com.google.zxing.BarcodeFormat
import com.journeyapps.barcodescanner.BarcodeEncoder
import io.generalpawz.lafamilia.Note
import io.generalpawz.lafamilia.R
import io.generalpawz.lafamilia.core.CoreException
import io.generalpawz.lafamilia.core.InvitationInfo
import io.generalpawz.lafamilia.core.MemberInfo
import io.generalpawz.lafamilia.core.MemberRole
import io.generalpawz.lafamilia.core.OpenInvitation
import io.generalpawz.lafamilia.ui.Scope
import io.generalpawz.lafamilia.ui.kit.Avatar
import io.generalpawz.lafamilia.ui.kit.Badge
import io.generalpawz.lafamilia.ui.kit.BelowLists
import io.generalpawz.lafamilia.ui.kit.Choice
import io.generalpawz.lafamilia.ui.kit.Choices
import io.generalpawz.lafamilia.ui.kit.Empty
import io.generalpawz.lafamilia.ui.kit.Field
import io.generalpawz.lafamilia.ui.kit.ListRow
import io.generalpawz.lafamilia.ui.kit.Look
import io.generalpawz.lafamilia.ui.kit.Mood
import io.generalpawz.lafamilia.ui.kit.Page
import io.generalpawz.lafamilia.ui.kit.PageTitle
import io.generalpawz.lafamilia.ui.kit.Photo
import io.generalpawz.lafamilia.ui.kit.PhotoField
import io.generalpawz.lafamilia.ui.kit.PhotoViewer
import io.generalpawz.lafamilia.ui.kit.Pill
import io.generalpawz.lafamilia.ui.kit.QuietButton
import io.generalpawz.lafamilia.ui.kit.Radius
import io.generalpawz.lafamilia.ui.kit.RoundButton
import io.generalpawz.lafamilia.ui.kit.Sheet
import io.generalpawz.lafamilia.ui.kit.SideButton
import io.generalpawz.lafamilia.ui.kit.Space
import io.generalpawz.lafamilia.ui.kit.group
import io.generalpawz.lafamilia.ui.kit.personTones
import io.generalpawz.lafamilia.ui.kit.section

/** The household's pin board, two columns of notes in their authors' colours. */
@Composable
fun Board(scope: Scope) {
    val notes = scope.state.notes
    var reading by remember { mutableStateOf<Note?>(null) }
    BoxWithConstraints(Modifier.fillMaxSize()) {
    val side = maxOf(Space.page, (maxWidth - 1000.dp) / 2)
    LazyVerticalStaggeredGrid(
        columns = StaggeredGridCells.Adaptive(156.dp),
        contentPadding = PaddingValues(
            start = side, end = side, bottom = BelowLists,
            top = WindowInsets.statusBars.asPaddingValues().calculateTopPadding() + Space.xl,
        ),
        horizontalArrangement = Arrangement.spacedBy(10.dp),
        verticalItemSpacing = 10.dp,
        modifier = Modifier.fillMaxSize(),
    ) {
        item(key = "title", span = StaggeredGridItemSpan.FullLine) { PageTitle(stringResource(R.string.nav_family_board)) }
        if (notes.isEmpty()) {
            item(span = StaggeredGridItemSpan.FullLine) {
                Empty(
                    Icons.Outlined.PushPin,
                    stringResource(R.string.shell_board_empty_title),
                    stringResource(R.string.shell_board_empty),
                    action = stringResource(R.string.shell_new_note).takeIf { scope.canEdit },
                    onAction = { scope.nav.adding = "note" },
                )
            }
        }
        items(notes, key = { it.id }) { note -> NoteCard(scope, note, onClick = { reading = note }, modifier = Modifier.animateItem()) }
    }
    }
    reading?.let { note ->
        val deleted = stringResource(R.string.shell_note_taken_down)
        Sheet(
            note.author.ifEmpty { stringResource(R.string.shell_note) },
            onDismiss = { reading = null },
            onDelete = {
                reading = null
                scope.model.change(deleted) { core, space -> core.deleteRecord(space, note.id) }
            }.takeIf { scope.canEdit },
        ) {
            Text(ago(note.created), style = MaterialTheme.typography.bodyMedium, color = Look.tones.inkSoft)
            if (note.photo.isNotEmpty()) {
                var viewing by remember { mutableStateOf(false) }
                val look = stringResource(R.string.shell_photo_open)
                Photo(
                    scope, note.photo,
                    Modifier.fillMaxWidth().height(300.dp).clip(RoundedCornerShape(Radius.card)).clickable(onClickLabel = look) { viewing = true },
                )
                if (viewing) PhotoViewer(scope, note.photo, onDismiss = { viewing = false })
            }
            if (note.text.isNotEmpty()) SelectionContainer { Text(note.text, style = MaterialTheme.typography.titleLarge) }
        }
    }
}

private fun ago(millis: Long): String =
    DateUtils.getRelativeTimeSpanString(
        millis, System.currentTimeMillis(), DateUtils.MINUTE_IN_MILLIS, DateUtils.FORMAT_ABBREV_RELATIVE,
    ).toString()

@Composable
fun NoteCard(scope: Scope, note: Note, modifier: Modifier = Modifier, lines: Int = 10, onClick: () -> Unit) {
    val tones = personTones(note.authorId.ifEmpty { note.author })
    Column(
        modifier
            .fillMaxWidth()
            .clip(RoundedCornerShape(Radius.card))
            .background(tones.soft)
            .clickable(onClick = onClick),
    ) {
        if (note.photo.isNotEmpty()) Photo(scope, note.photo, Modifier.fillMaxWidth().aspectRatio(if (lines < 10) 1.8f else 1.15f), longest = 700)
        if (note.text.isNotEmpty()) {
            Text(
                note.text, style = MaterialTheme.typography.bodyLarge, color = tones.onSoft, maxLines = if (note.photo.isEmpty()) lines else 3, overflow = TextOverflow.Ellipsis,
                modifier = Modifier.padding(start = Space.l, end = Space.l, top = Space.l),
            )
        }
        Row(Modifier.padding(horizontal = Space.l, vertical = Space.m), verticalAlignment = Alignment.CenterVertically) {
            Avatar(note.author, note.authorId.ifEmpty { note.author }, size = 24.dp)
            // The name gives way, not the time: the avatar says who it is as well.
            Text(
                note.author.substringBefore(' '),
                style = MaterialTheme.typography.labelMedium,
                color = tones.onSoft,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
                modifier = Modifier.weight(1f, fill = false).padding(start = Space.s),
            )
            Text(" · ${ago(note.created)}", style = MaterialTheme.typography.labelMedium, color = tones.onSoft, maxLines = 1)
        }
    }
}

@Composable
fun NoteSheet(scope: Scope, above: @Composable () -> Unit, onDismiss: () -> Unit) {
    var text by rememberSaveable { mutableStateOf("") }
    var photo by rememberSaveable { mutableStateOf("") }
    Sheet(
        stringResource(R.string.shell_new_note),
        onDismiss,
        save = stringResource(R.string.shell_pin),
        canSave = text.isNotBlank() || photo.isNotEmpty(),
        onSave = {
            onDismiss()
            scope.model.pin(text, photo) { if (scope.nav.section != "family_board") scope.nav.open("family_board") }
        },
        above = above,
    ) {
        Field(text, { text = it }, stringResource(R.string.shell_board_hint), lines = 4, first = true)
        PhotoField(scope, photo, { photo = it })
    }
}

@Composable
fun roleName(role: MemberRole): String = stringResource(
    when (role) {
        MemberRole.ADMIN -> R.string.shell_role_admin
        MemberRole.ADULT -> R.string.shell_role_adult
        MemberRole.TEEN -> R.string.shell_role_teen
        MemberRole.CHILD -> R.string.shell_role_child
        MemberRole.GUEST -> R.string.shell_role_guest
    },
)

/** What a role may do, in a sentence. */
@Composable
private fun roleText(role: MemberRole): String = stringResource(
    when (role) {
        MemberRole.ADMIN -> R.string.shell_role_admin_text
        MemberRole.ADULT -> R.string.shell_role_adult_text
        MemberRole.TEEN -> R.string.shell_role_teen_text
        MemberRole.CHILD -> R.string.shell_role_child_text
        MemberRole.GUEST -> R.string.shell_role_guest_text
    },
)

@Composable
private fun RolePicker(role: MemberRole, onChange: (MemberRole) -> Unit) {
    Choices(stringResource(R.string.shell_invite_role)) {
        for (option in MemberRole.entries) Choice(roleName(option), role == option, { onChange(option) })
    }
    Text(roleText(role), style = MaterialTheme.typography.bodyMedium, color = Look.tones.inkSoft)
}

/** Who belongs to the household. Its admins change roles, invite and remove. */
@Composable
fun Members(scope: Scope) {
    val household = scope.household
    val admin = household.role == MemberRole.ADMIN
    var inviting by rememberSaveable { mutableStateOf(false) }
    var renaming by rememberSaveable { mutableStateOf(false) }
    var leaving by rememberSaveable { mutableStateOf(false) }
    var addingChild by rememberSaveable { mutableStateOf(false) }
    var open by remember { mutableStateOf<MemberInfo?>(null) }
    // Who was to go, in case the server says what would be left behind.
    var removed by remember { mutableStateOf<MemberInfo?>(null) }
    var invitations by remember { mutableStateOf<List<OpenInvitation>>(emptyList()) }
    LaunchedEffect(scope.state.revision, scope.state.invitation) {
        if (admin) invitations = scope.model.quietly { core, _ -> core.invitations(household.id) }.orEmpty()
    }
    val pending = stringResource(R.string.shell_open_invitations)
    Page(
        household.name,
        subtitle = pluralStringResource(R.plurals.shell_members_count, household.members.size, household.members.size.toString()),
        actions = { if (admin) RoundButton(Icons.Filled.Edit, stringResource(R.string.shell_rename), { renaming = true }) },
    ) {
        group(household.members, key = { it.personId }) { member, shape ->
            val you = member.personId == scope.account.personId
            ListRow(
                member.name,
                supporting = if (member.managed) stringResource(R.string.shell_child_managed) else roleName(member.role),
                shape = shape,
                leading = { Avatar(member.name, member.personId) },
                trailing = { if (you) Pill(stringResource(R.string.shell_you), Mood.Accent) },
                onClick = { open = member }.takeIf { admin && !you },
            )
        }
        if (invitations.isNotEmpty()) {
            section(pending)
            group(invitations, key = { it.id }) { invitation, shape ->
                ListRow(
                    roleName(invitation.role),
                    supporting = stringResource(R.string.shell_invitation_until, android.text.format.DateUtils.formatDateTime(androidx.compose.ui.platform.LocalContext.current, invitation.expiresMs, 0)),
                    shape = shape,
                    leading = { Badge(Icons.Filled.MailOutline) },
                    whole = true,
                    trailing = {
                        QuietButton(stringResource(R.string.shell_withdraw), {
                            scope.model.administer { core, here -> core.withdrawInvitation(here.id, invitation.id) }
                        }, mood = Mood.Alarm)
                    },
                )
            }
        }
        if (admin) {
            item(key = "invite") {
                SideButton(
                    stringResource(R.string.shell_members_invite), { inviting = true },
                    icon = Icons.Filled.PersonAdd, wide = true, modifier = Modifier.padding(top = Space.l),
                )
            }
            item(key = "child") {
                SideButton(
                    stringResource(R.string.shell_child_add), { addingChild = true },
                    icon = Icons.Filled.ChildCare, wide = true, modifier = Modifier.padding(top = Space.s),
                )
            }
        }
        item(key = "leave") {
            Box(Modifier.fillMaxWidth().padding(top = Space.xl), contentAlignment = Alignment.Center) {
                QuietButton(stringResource(R.string.shell_leave), { leaving = true }, mood = Mood.Quiet)
            }
        }
    }
    if (inviting) {
        var role by rememberSaveable { mutableStateOf(MemberRole.ADULT) }
        Sheet(
            stringResource(R.string.shell_members_invite),
            onDismiss = { inviting = false },
            save = stringResource(R.string.shell_invite_make),
            onSave = {
                inviting = false
                scope.model.invite(role)
            },
        ) { RolePicker(role) { role = it } }
    }
    if (addingChild) {
        var name by rememberSaveable { mutableStateOf("") }
        Sheet(
            stringResource(R.string.shell_child_add),
            onDismiss = { addingChild = false },
            save = stringResource(R.string.shell_child_add_do),
            canSave = name.isNotBlank(),
            onSave = {
                addingChild = false
                scope.model.administer { core, here -> core.addManagedMember(here.id, name.trim()) }
            },
        ) {
            Field(name, { name = it }, stringResource(R.string.shell_child_name), first = true)
            Text(stringResource(R.string.shell_child_text), style = MaterialTheme.typography.bodyMedium, color = Look.tones.inkSoft)
        }
    }
    if (renaming) {
        var name by rememberSaveable { mutableStateOf(household.name) }
        Sheet(
            stringResource(R.string.shell_rename),
            onDismiss = { renaming = false },
            save = stringResource(R.string.shell_save),
            canSave = name.isNotBlank(),
            onSave = {
                renaming = false
                scope.model.administer { core, here -> core.renameHousehold(here.id, name.trim()) }
            },
        ) { Field(name, { name = it }, stringResource(R.string.shell_household_name), first = true) }
    }
    open?.let { MemberSheet(scope, it, onRemove = { removed = it }, onDismiss = { open = null }) }
    removed?.takeIf { (scope.state.error as? CoreException.Server)?.code == "vaults_left_behind" }?.let { member ->
        val name = member.name.substringBefore(' ')
        Sheet(
            stringResource(R.string.shell_remove_question, name), onDismiss = { removed = null; scope.model.clearError() }, save = stringResource(R.string.health_remove_anyway),
            onSave = {
                removed = null
                scope.model.clearError()
                scope.model.administer { core, here -> core.removeMember(here.id, member.personId, true) }
            },
        ) { Text(stringResource(R.string.health_left_behind), style = MaterialTheme.typography.bodyLarge) }
    }
    if (leaving) {
        val last = household.members.size == 1
        Sheet(
            stringResource(R.string.shell_leave_question, household.name),
            onDismiss = { leaving = false },
            save = stringResource(R.string.shell_leave),
            onSave = {
                leaving = false
                scope.model.administer { core, here -> core.leaveHousehold(here.id) }
            },
        ) {
            Text(stringResource(if (last) R.string.shell_leave_last else R.string.shell_leave_text), style = MaterialTheme.typography.bodyLarge)
        }
    }
}

/** What an admin can do about somebody. Removing is asked twice, for it cannot be taken back. */
@Composable
private fun MemberSheet(scope: Scope, member: MemberInfo, onRemove: () -> Unit, onDismiss: () -> Unit) {
    var role by rememberSaveable { mutableStateOf(member.role) }
    var removing by rememberSaveable { mutableStateOf(false) }
    val name = member.name.substringBefore(' ')
    if (removing) {
        Sheet(
            stringResource(R.string.shell_remove_question, name),
            onDismiss,
            save = stringResource(R.string.shell_remove),
            onSave = {
                onDismiss()
                onRemove()
                scope.model.administer { core, here -> core.removeMember(here.id, member.personId, false) }
            },
        ) { Text(stringResource(R.string.shell_remove_text, name), style = MaterialTheme.typography.bodyLarge) }
        return
    }
    Sheet(
        member.name,
        onDismiss,
        save = stringResource(R.string.shell_save).takeIf { !member.managed },
        canSave = role != member.role,
        onSave = {
            onDismiss()
            scope.model.administer { core, here -> core.setRole(here.id, member.personId, role) }
        },
    ) {
        if (member.managed) {
            Text(stringResource(R.string.shell_child_text), style = MaterialTheme.typography.bodyMedium, color = Look.tones.inkSoft)
        } else {
            RolePicker(role) { role = it }
        }
        SideButton(stringResource(R.string.shell_remove), { removing = true }, wide = true, icon = Icons.Filled.PersonRemove)
    }
}

/** A picture of a code for another phone's camera, dark on white whatever the theme. */
@Composable
fun CodePicture(text: String, modifier: Modifier = Modifier) {
    val picture = remember(text) { BarcodeEncoder().encodeBitmap(text, BarcodeFormat.QR_CODE, 640, 640) }
    Box(
        modifier.clip(RoundedCornerShape(Radius.card)).background(Color.White).padding(Space.s),
        contentAlignment = Alignment.Center,
    ) { Image(picture.asImageBitmap(), contentDescription = null, modifier = Modifier.size(220.dp)) }
}

@Composable
fun InvitationSheet(invitation: InvitationInfo, onClose: () -> Unit) {
    Sheet(stringResource(R.string.shell_members_invite), onDismiss = onClose, save = stringResource(R.string.shell_done), onSave = onClose) {
        Text(stringResource(R.string.shell_invite_text), style = MaterialTheme.typography.bodyLarge)
        Box(Modifier.fillMaxWidth(), contentAlignment = Alignment.Center) { CodePicture(invitation.link) }
        SelectionContainer {
            Text(
                invitation.code,
                fontFamily = FontFamily.Monospace,
                style = MaterialTheme.typography.bodySmall,
                color = Look.tones.inkSoft,
            )
        }
    }
}
