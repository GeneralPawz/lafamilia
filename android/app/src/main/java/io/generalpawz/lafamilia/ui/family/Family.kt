package io.generalpawz.lafamilia.ui.family

import android.text.format.DateUtils
import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.asPaddingValues
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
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
import androidx.compose.material.icons.filled.PersonAdd
import androidx.compose.material.icons.outlined.PushPin
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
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
import io.generalpawz.lafamilia.core.InvitationInfo
import io.generalpawz.lafamilia.core.MemberRole
import io.generalpawz.lafamilia.ui.Scope
import io.generalpawz.lafamilia.ui.kit.Avatar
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
import io.generalpawz.lafamilia.ui.kit.Pill
import io.generalpawz.lafamilia.ui.kit.Radius
import io.generalpawz.lafamilia.ui.kit.Sheet
import io.generalpawz.lafamilia.ui.kit.SideButton
import io.generalpawz.lafamilia.ui.kit.Space
import io.generalpawz.lafamilia.ui.kit.group
import io.generalpawz.lafamilia.ui.kit.personTones

/** The household's pin board, two columns of notes in their authors' colours. */
@Composable
fun Board(scope: Scope) {
    val notes = scope.state.notes
    var reading by remember { mutableStateOf<Note?>(null) }
    LazyVerticalStaggeredGrid(
        columns = StaggeredGridCells.Adaptive(156.dp),
        contentPadding = PaddingValues(
            start = Space.page, end = Space.page, bottom = BelowLists,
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
        items(notes, key = { it.id }) { note -> NoteCard(note, onClick = { reading = note }, modifier = Modifier.animateItem()) }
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
            SelectionContainer { Text(note.text, style = MaterialTheme.typography.titleLarge) }
        }
    }
}

private fun ago(millis: Long): String =
    DateUtils.getRelativeTimeSpanString(
        millis, System.currentTimeMillis(), DateUtils.MINUTE_IN_MILLIS, DateUtils.FORMAT_ABBREV_RELATIVE,
    ).toString()

@Composable
fun NoteCard(note: Note, modifier: Modifier = Modifier, lines: Int = 10, onClick: () -> Unit) {
    val tones = personTones(note.authorId.ifEmpty { note.author })
    Column(
        modifier
            .fillMaxWidth()
            .clip(RoundedCornerShape(Radius.card))
            .background(tones.soft)
            .clickable(onClick = onClick)
            .padding(Space.l),
        verticalArrangement = Arrangement.spacedBy(Space.m),
    ) {
        Text(note.text, style = MaterialTheme.typography.bodyLarge, color = tones.onSoft, maxLines = lines, overflow = TextOverflow.Ellipsis)
        Row(verticalAlignment = Alignment.CenterVertically) {
            Avatar(note.author, note.authorId.ifEmpty { note.author }, size = 24.dp)
            Text(
                "${note.author.substringBefore(' ')} · ${ago(note.created)}",
                style = MaterialTheme.typography.labelMedium,
                color = tones.onSoft,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
                modifier = Modifier.padding(start = Space.s),
            )
        }
    }
}

@Composable
fun NoteSheet(scope: Scope, above: @Composable () -> Unit, onDismiss: () -> Unit) {
    var text by rememberSaveable { mutableStateOf("") }
    Sheet(
        stringResource(R.string.shell_new_note),
        onDismiss,
        save = stringResource(R.string.shell_pin),
        canSave = text.isNotBlank(),
        onSave = {
            onDismiss()
            scope.model.pin(text) { if (scope.nav.section != "family_board") scope.nav.open("family_board") }
        },
        above = above,
    ) { Field(text, { text = it }, stringResource(R.string.shell_board_hint), lines = 4, first = true) }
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

@Composable
fun Members(scope: Scope) {
    val household = scope.household
    var choosing by rememberSaveable { mutableStateOf(false) }
    Page(
        household.name,
        subtitle = pluralStringResource(R.plurals.shell_members_count, household.members.size, household.members.size.toString()),
    ) {
        group(household.members, key = { it.personId }) { member, shape ->
            ListRow(
                member.name,
                supporting = roleName(member.role),
                shape = shape,
                leading = { Avatar(member.name, member.personId) },
                trailing = { if (member.personId == scope.account.personId) Pill(stringResource(R.string.shell_you), Mood.Accent) },
            )
        }
        if (household.role == MemberRole.ADMIN) {
            item(key = "invite") {
                SideButton(
                    stringResource(R.string.shell_members_invite),
                    { choosing = true },
                    icon = Icons.Filled.PersonAdd,
                    wide = true,
                    modifier = Modifier.padding(top = Space.l),
                )
            }
        }
    }
    if (choosing) {
        var role by rememberSaveable { mutableStateOf(MemberRole.ADULT) }
        Sheet(
            stringResource(R.string.shell_members_invite),
            onDismiss = { choosing = false },
            save = stringResource(R.string.shell_invite_make),
            onSave = {
                choosing = false
                scope.model.invite(role)
            },
        ) {
            Choices(stringResource(R.string.shell_invite_role)) {
                for (option in MemberRole.entries) Choice(roleName(option), role == option, { role = option })
            }
            Text(
                stringResource(
                    when (role) {
                        MemberRole.ADMIN -> R.string.shell_role_admin_text
                        MemberRole.ADULT -> R.string.shell_role_adult_text
                        MemberRole.TEEN -> R.string.shell_role_teen_text
                        MemberRole.CHILD -> R.string.shell_role_child_text
                        MemberRole.GUEST -> R.string.shell_role_guest_text
                    },
                ),
                style = MaterialTheme.typography.bodyMedium,
                color = Look.tones.inkSoft,
            )
        }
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
