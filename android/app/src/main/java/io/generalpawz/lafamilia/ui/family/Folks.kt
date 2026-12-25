package io.generalpawz.lafamilia.ui.family

import android.content.Context
import android.content.Intent
import android.net.Uri
import android.text.format.DateUtils
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.text.selection.SelectionContainer
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.filled.StickyNote2
import androidx.compose.material.icons.filled.Badge
import androidx.compose.material.icons.filled.Build
import androidx.compose.material.icons.filled.Call
import androidx.compose.material.icons.filled.Close
import androidx.compose.material.icons.filled.Description
import androidx.compose.material.icons.filled.DirectionsCar
import androidx.compose.material.icons.filled.Edit
import androidx.compose.material.icons.filled.Email
import androidx.compose.material.icons.filled.Emergency
import androidx.compose.material.icons.filled.Event
import androidx.compose.material.icons.filled.FamilyRestroom
import androidx.compose.material.icons.filled.Handshake
import androidx.compose.material.icons.filled.Handyman
import androidx.compose.material.icons.filled.Home
import androidx.compose.material.icons.filled.MedicalServices
import androidx.compose.material.icons.filled.Payments
import androidx.compose.material.icons.filled.Person
import androidx.compose.material.icons.filled.Place
import androidx.compose.material.icons.filled.ReceiptLong
import androidx.compose.material.icons.filled.Restaurant
import androidx.compose.material.icons.filled.School
import androidx.compose.material.icons.filled.Search
import androidx.compose.material.icons.filled.Security
import androidx.compose.material.icons.filled.ShoppingCart
import androidx.compose.material.icons.filled.Speed
import androidx.compose.material.icons.filled.TaskAlt
import androidx.compose.material.icons.filled.Verified
import androidx.compose.material.icons.filled.WorkspacePremium
import androidx.compose.material.icons.outlined.Contacts
import androidx.compose.material.icons.outlined.Description
import androidx.compose.material.icons.outlined.History
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateListOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.pluralStringResource
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.unit.dp
import io.generalpawz.lafamilia.R
import io.generalpawz.lafamilia.core.ActivityInfo
import io.generalpawz.lafamilia.core.ActivityKind
import io.generalpawz.lafamilia.core.ContactDraft
import io.generalpawz.lafamilia.core.ContactInfo
import io.generalpawz.lafamilia.core.DocumentDraft
import io.generalpawz.lafamilia.core.DocumentInfo
import io.generalpawz.lafamilia.core.DocumentState
import io.generalpawz.lafamilia.core.PhoneNumber
import io.generalpawz.lafamilia.core.contactGroups
import io.generalpawz.lafamilia.core.documentTypes
import io.generalpawz.lafamilia.today
import io.generalpawz.lafamilia.ui.People
import io.generalpawz.lafamilia.ui.Scope
import io.generalpawz.lafamilia.ui.WhoPicker
import io.generalpawz.lafamilia.ui.dayText
import io.generalpawz.lafamilia.ui.firstName
import io.generalpawz.lafamilia.ui.kit.Avatar
import io.generalpawz.lafamilia.ui.kit.Badge
import io.generalpawz.lafamilia.ui.kit.Choice
import io.generalpawz.lafamilia.ui.kit.Choices
import io.generalpawz.lafamilia.ui.kit.Empty
import io.generalpawz.lafamilia.ui.kit.Field
import io.generalpawz.lafamilia.ui.kit.ListRow
import io.generalpawz.lafamilia.ui.kit.Look
import io.generalpawz.lafamilia.ui.kit.Mood
import io.generalpawz.lafamilia.ui.kit.Page
import io.generalpawz.lafamilia.ui.kit.PhotoField
import io.generalpawz.lafamilia.ui.kit.PickLine
import io.generalpawz.lafamilia.ui.kit.Pill
import io.generalpawz.lafamilia.ui.kit.RoundButton
import io.generalpawz.lafamilia.ui.kit.Sheet
import io.generalpawz.lafamilia.ui.kit.SideButton
import io.generalpawz.lafamilia.ui.kit.Space
import io.generalpawz.lafamilia.ui.kit.Thumbnail
import io.generalpawz.lafamilia.ui.kit.group
import io.generalpawz.lafamilia.ui.kit.section
import io.generalpawz.lafamilia.ui.loaded
import io.generalpawz.lafamilia.ui.member
import io.generalpawz.lafamilia.ui.stock.DayPicker
import io.generalpawz.lafamilia.ui.stock.PlaceSheet
import io.generalpawz.lafamilia.ui.stock.pathText
import io.generalpawz.lafamilia.ui.stock.rememberPath
import java.time.Instant
import java.time.ZoneId

/** A text of the family module by the id the core uses. */
private fun folksText(context: Context, group: String, id: String): String {
    val resource = context.resources.getIdentifier("folks_${group}_$id", "string", context.packageName)
    return if (resource != 0) context.getString(resource) else id
}

private fun groupIcon(group: String): ImageVector = when (group) {
    "emergency" -> Icons.Filled.Emergency
    "doctor" -> Icons.Filled.MedicalServices
    "school" -> Icons.Filled.School
    "family" -> Icons.Filled.FamilyRestroom
    "craft" -> Icons.Filled.Handyman
    "neighbour" -> Icons.Filled.Home
    else -> Icons.Filled.Person
}

/** Everybody the household may need to reach. A tap on the receiver calls. */
@Composable
fun Contacts(scope: Scope) {
    val context = LocalContext.current
    var query by rememberSaveable { mutableStateOf("") }
    val contacts = scope.loaded(query) { core, space -> core.contacts(space, query) }
    var open by remember { mutableStateOf<ContactInfo?>(null) }
    var editing by remember { mutableStateOf<ContactInfo?>(null) }
    val headings = remember { contactGroups() }.associateWith { folksText(context, "group", it) }
    Page(stringResource(R.string.nav_family_contacts)) {
        contacts ?: return@Page
        if (contacts.isEmpty() && query.isBlank()) {
            item(key = "empty") {
                Empty(
                    Icons.Outlined.Contacts,
                    stringResource(R.string.folks_contacts_empty_title),
                    stringResource(R.string.folks_contacts_empty),
                    action = stringResource(R.string.folks_contact_new).takeIf { scope.canEdit },
                    onAction = { scope.nav.adding = "contact" },
                )
            }
            return@Page
        }
        item(key = "search") { Field(query, { query = it }, stringResource(R.string.folks_search), leading = Icons.Filled.Search) }
        for ((group, some) in contacts.groupBy { it.group }) {
            section(headings[group] ?: group, key = group)
            group(some, key = { it.id }) { contact, shape ->
                ListRow(
                    contact.name,
                    supporting = listOfNotNull(contact.phones.firstOrNull()?.number, contact.about.joinToString(", ") { scope.firstName(it) }.ifEmpty { null }).joinToString(" · "),
                    shape = shape,
                    leading = { Badge(groupIcon(group)) },
                    trailing = {
                        contact.phones.firstOrNull()?.let { phone ->
                            RoundButton(Icons.Filled.Call, stringResource(R.string.folks_call, contact.name), { dial(context, phone.dial) })
                        }
                    },
                    onClick = { open = contact },
                )
            }
        }
        if (contacts.isEmpty()) item(key = "none") { Empty(Icons.Filled.Search, stringResource(R.string.stock_search_empty), stringResource(R.string.stock_search_empty_text, query.trim())) }
    }
    open?.let { contact ->
        Sheet(
            contact.name,
            onDismiss = { open = null },
            tool = if (scope.canEdit) {
                { RoundButton(Icons.Filled.Edit, stringResource(R.string.shell_edit), { editing = contact; open = null }) }
            } else {
                null
            },
        ) {
            Pill(headings[contact.group] ?: contact.group, Mood.Accent, icon = groupIcon(contact.group))
            for (phone in contact.phones) {
                PickLine(Icons.Filled.Call, phone.label.ifEmpty { stringResource(R.string.folks_phone) }, phone.number, { dial(context, phone.dial) })
            }
            if (contact.email.isNotEmpty()) {
                PickLine(Icons.Filled.Email, stringResource(R.string.folks_email), contact.email, { open(context, "mailto:${contact.email}") })
            }
            if (contact.address.isNotEmpty()) {
                PickLine(Icons.Filled.Place, stringResource(R.string.folks_address), contact.address, { open(context, "geo:0,0?q=" + Uri.encode(contact.address)) })
            }
            if (contact.about.isNotEmpty()) People(scope, contact.about, size = 36.dp)
            if (contact.note.isNotEmpty()) SelectionContainer { Text(contact.note, style = MaterialTheme.typography.bodyLarge) }
        }
    }
    editing?.let { ContactSheet(scope, it, above = null, onDismiss = { editing = null }) }
}

/** Opens the phone with the number in it; the person presses the green button. */
internal fun dial(context: Context, number: String) = open(context, "tel:$number", Intent.ACTION_DIAL)

private fun open(context: Context, address: String, action: String = Intent.ACTION_VIEW) {
    runCatching { context.startActivity(Intent(action, Uri.parse(address))) }
}

@Composable
fun ContactSheet(scope: Scope, contact: ContactInfo?, above: (@Composable () -> Unit)?, onDismiss: () -> Unit) {
    val context = LocalContext.current
    var name by rememberSaveable { mutableStateOf(contact?.name.orEmpty()) }
    var group by rememberSaveable { mutableStateOf(contact?.group ?: "other") }
    val phones = remember {
        mutableStateListOf<PhoneNumber>().apply {
            contact?.phones?.forEach { add(PhoneNumber(it.label, it.number)) }
            if (isEmpty()) add(PhoneNumber("", ""))
        }
    }
    var email by rememberSaveable { mutableStateOf(contact?.email.orEmpty()) }
    var address by rememberSaveable { mutableStateOf(contact?.address.orEmpty()) }
    var note by rememberSaveable { mutableStateOf(contact?.note.orEmpty()) }
    var about by remember { mutableStateOf(contact?.about.orEmpty()) }
    val deleted = stringResource(R.string.shell_deleted, contact?.name.orEmpty())
    Sheet(
        contact?.name ?: stringResource(R.string.folks_contact_new),
        onDismiss,
        save = stringResource(R.string.shell_save),
        canSave = name.isNotBlank(),
        onSave = {
            onDismiss()
            val draft = ContactDraft(contact?.id.orEmpty(), name, group, phones.filter { it.number.isNotBlank() }, email.trim(), address, note, about)
            scope.model.change(onDone = { if (contact == null && scope.nav.section != "family_contacts") scope.nav.open("family_contacts") }) { core, space -> core.saveContact(space, draft) }
        },
        onDelete = contact?.let {
            {
                onDismiss()
                scope.model.change(deleted) { core, space -> core.deleteContact(space, it.id) }
            }
        },
        above = above,
    ) {
        Field(name, { name = it }, stringResource(R.string.folks_name), first = contact == null)
        Choices(null) { for (each in remember { contactGroups() }) Choice(folksText(context, "group", each), group == each, { group = each }, icon = groupIcon(each)) }
        for (index in phones.indices) {
            Field(
                phones[index].number,
                { phones[index] = phones[index].copy(number = it) },
                stringResource(R.string.folks_phone),
                keyboard = KeyboardType.Phone,
                leading = Icons.Filled.Call,
                trailing = if (phones.size > 1) {
                    { IconButton(onClick = { phones.removeAt(index) }) { Icon(Icons.Filled.Close, contentDescription = stringResource(R.string.shell_clear)) } }
                } else {
                    null
                },
            )
        }
        if (phones.size < 6 && phones.all { it.number.isNotBlank() }) SideButton(stringResource(R.string.folks_phone_add), { phones += PhoneNumber("", "") }, wide = true)
        Field(email, { email = it.trim() }, stringResource(R.string.folks_email), keyboard = KeyboardType.Email, leading = Icons.Filled.Email)
        Field(address, { address = it }, stringResource(R.string.folks_address), leading = Icons.Filled.Place)
        WhoPicker(scope, stringResource(R.string.folks_about), about, stringResource(R.string.calendar_everybody), { about = it })
        Field(note, { note = it }, stringResource(R.string.folks_note), lines = 2)
    }
}

private fun documentIcon(kind: String): ImageVector = when (kind) {
    "passport", "id_card" -> Icons.Filled.Badge
    "insurance" -> Icons.Filled.Security
    "contract" -> Icons.Filled.Handshake
    "warranty" -> Icons.Filled.Verified
    "vehicle" -> Icons.Filled.DirectionsCar
    "certificate" -> Icons.Filled.WorkspacePremium
    else -> Icons.Filled.Description
}

@Composable
private fun DocumentPill(document: DocumentInfo) {
    val days = document.daysLeft ?: return
    when (document.state) {
        DocumentState.EXPIRED -> Pill(stringResource(R.string.folks_expired, dayText(document.validUntil)), Mood.Alarm)
        DocumentState.SOON -> Pill(pluralStringResource(R.plurals.folks_valid_days, days, days.toString()), Mood.Warn)
        else -> Pill(stringResource(R.string.folks_valid_until, dayText(document.validUntil)))
    }
}

/** What papers there are, where they lie, and which run out. */
@Composable
fun Documents(scope: Scope) {
    val documents = scope.loaded { core, space -> core.documents(space, today()) }
    var editing by remember { mutableStateOf<DocumentInfo?>(null) }
    val context = LocalContext.current
    Page(stringResource(R.string.nav_family_documents)) {
        documents ?: return@Page
        if (documents.isEmpty()) {
            item(key = "empty") {
                Empty(
                    Icons.Outlined.Description,
                    stringResource(R.string.folks_documents_empty_title),
                    stringResource(R.string.folks_documents_empty),
                    action = stringResource(R.string.folks_document_new).takeIf { scope.canEdit },
                    onAction = { scope.nav.adding = "document" },
                )
            }
        }
        group(documents, key = { it.id }) { document, shape ->
            ListRow(
                document.name,
                supporting = listOf(folksText(context, "document", document.kind), if (document.placePath.isEmpty()) "" else pathText(document.placePath)).filter { it.isNotEmpty() }.joinToString(" · "),
                shape = shape,
                leading = { if (document.photo.isNotEmpty()) Thumbnail(scope, document.photo, 42.dp) else Badge(documentIcon(document.kind)) },
                below = if (document.daysLeft != null) {
                    { Row(Modifier.padding(top = Space.s)) { DocumentPill(document) } }
                } else {
                    null
                },
                trailing = { People(scope, document.who) },
                onClick = { editing = document },
            )
        }
    }
    editing?.let { DocumentSheet(scope, it, above = null, onDismiss = { editing = null }) }
}

/** How long before a document runs out to say so, in days. */
private val Ahead = listOf(14 to R.string.folks_ahead_weeks, 60 to R.string.folks_ahead_months, 180 to R.string.folks_ahead_half_year)

@Composable
fun DocumentSheet(scope: Scope, document: DocumentInfo?, above: (@Composable () -> Unit)?, onDismiss: () -> Unit) {
    val context = LocalContext.current
    var name by rememberSaveable { mutableStateOf(document?.name.orEmpty()) }
    var kind by rememberSaveable { mutableStateOf(document?.kind ?: "id_card") }
    var who by remember { mutableStateOf(document?.who.orEmpty()) }
    var number by rememberSaveable { mutableStateOf(document?.number.orEmpty()) }
    var until by rememberSaveable { mutableStateOf(document?.validUntil?.ifEmpty { null }) }
    var ahead by rememberSaveable { mutableIntStateOf(document?.remindDays?.toInt() ?: 60) }
    var place by rememberSaveable { mutableStateOf(document?.place?.ifEmpty { null }) }
    var note by rememberSaveable { mutableStateOf(document?.note.orEmpty()) }
    var photo by rememberSaveable { mutableStateOf(document?.photo.orEmpty()) }
    var picking by remember { mutableStateOf<String?>(null) }
    val path = rememberPath(scope, place)
    val deleted = stringResource(R.string.shell_deleted, document?.name.orEmpty())
    Sheet(
        document?.name ?: stringResource(R.string.folks_document_new),
        onDismiss,
        save = stringResource(R.string.shell_save).takeIf { scope.canEdit },
        canSave = name.isNotBlank(),
        onSave = {
            onDismiss()
            val draft = DocumentDraft(document?.id.orEmpty(), name, kind, who, number, until.orEmpty(), ahead.toUInt(), place.orEmpty(), note, photo)
            scope.model.change(onDone = { if (document == null && scope.nav.section != "family_documents") scope.nav.open("family_documents") }) { core, space -> core.saveDocument(space, draft) }
        },
        onDelete = document?.takeIf { scope.canEdit }?.let {
            {
                onDismiss()
                scope.model.change(deleted) { core, space -> core.deleteDocument(space, it.id) }
            }
        },
        above = above,
    ) {
        Field(name, { name = it }, stringResource(R.string.folks_document_name), first = document == null)
        PhotoField(scope, photo, { photo = it })
        Choices(null) { for (each in remember { documentTypes() }) Choice(folksText(context, "document", each), kind == each, { kind = each }, icon = documentIcon(each)) }
        WhoPicker(scope, stringResource(R.string.folks_whose), who, stringResource(R.string.calendar_everybody), { who = it })
        PickLine(Icons.Filled.Event, stringResource(R.string.folks_runs_out), until?.let { dayText(it) }, { picking = "day" }, onClear = { until = null })
        if (until != null) {
            Choices(stringResource(R.string.calendar_remind)) { for ((days, text) in Ahead) Choice(stringResource(text), ahead == days, { ahead = days }) }
        }
        PickLine(Icons.Filled.Place, stringResource(R.string.folks_where), path.takeIf { place != null }, { picking = "place" }, onClear = { place = null })
        Field(number, { number = it }, stringResource(R.string.folks_number))
        Text(stringResource(R.string.folks_number_hint), style = MaterialTheme.typography.bodySmall, color = Look.tones.inkSoft)
        Field(note, { note = it }, stringResource(R.string.folks_note), lines = 2)
    }
    when (picking) {
        "day" -> DayPicker(until, { picking = null }) { until = it }
        "place" -> PlaceSheet(scope, exclude = null, chosen = place, onDismiss = { picking = null }) { place = it }
    }
}

/** What happened in the household lately, day by day. */
@Composable
fun Activity(scope: Scope) {
    val since = remember { System.currentTimeMillis() - 14 * DateUtils.DAY_IN_MILLIS }
    val all = scope.loaded { core, space -> core.activity(space, since, 200u) }
    val days = all.orEmpty().groupBy { Instant.ofEpochMilli(it.at).atZone(ZoneId.systemDefault()).toLocalDate().toString() }
    val names = days.keys.associateWith { dayText(it) }
    Page(stringResource(R.string.nav_family_activity)) {
        all ?: return@Page
        if (all.isEmpty()) item(key = "empty") { Empty(Icons.Outlined.History, stringResource(R.string.folks_activity_empty_title), stringResource(R.string.folks_activity_empty)) }
        for ((day, some) in days) {
            section(names.getValue(day), key = day)
            group(some, key = { "${it.kind}${it.id}${it.at}" }) { each, shape ->
                val member = scope.member(each.person)
                val (icon, module) = activityIcon(each.kind)
                ListRow(
                    activityText(each, member?.name?.substringBefore(' ') ?: stringResource(R.string.folks_somebody)),
                    supporting = DateUtils.formatDateTime(LocalContext.current, each.at, DateUtils.FORMAT_SHOW_TIME),
                    shape = shape,
                    leading = { if (member != null) Avatar(member.name, member.personId) else Badge(icon, module = module) },
                    trailing = { if (member != null) Icon(icon, contentDescription = null, tint = Look.of(module).accent) },
                )
            }
        }
    }
}

private fun activityIcon(kind: ActivityKind): Pair<ImageVector, String> = when (kind) {
    ActivityKind.TASK_DONE -> Icons.Filled.TaskAlt to "tasks"
    ActivityKind.CHORE_CONFIRMED -> Icons.Filled.Verified to "tasks"
    ActivityKind.NOTE_PINNED -> Icons.AutoMirrored.Filled.StickyNote2 to "family"
    ActivityKind.BOUGHT -> Icons.Filled.ShoppingCart to "lists"
    ActivityKind.COOKED -> Icons.Filled.Restaurant to "kitchen"
    ActivityKind.RECIPE_ADDED -> Icons.Filled.ReceiptLong to "kitchen"
    ActivityKind.PAYOUT -> Icons.Filled.Payments to "tasks"
    ActivityKind.READING -> Icons.Filled.Speed to "home"
    ActivityKind.MAINTENANCE -> Icons.Filled.Build to "home"
}

@Composable
private fun activityText(each: ActivityInfo, who: String): String = when (each.kind) {
    ActivityKind.TASK_DONE -> stringResource(R.string.folks_did, who, each.title)
    ActivityKind.CHORE_CONFIRMED -> stringResource(R.string.folks_confirmed, who, each.title)
    ActivityKind.NOTE_PINNED -> if (each.title.isEmpty()) stringResource(R.string.folks_pinned_photo, who) else stringResource(R.string.folks_pinned, who, each.title)
    ActivityKind.BOUGHT -> pluralStringResource(R.plurals.folks_bought, each.count.toInt(), who, each.count.toString(), each.title)
    ActivityKind.COOKED -> stringResource(R.string.folks_cooked, who, each.title)
    ActivityKind.RECIPE_ADDED -> stringResource(R.string.folks_recipe, who, each.title)
    ActivityKind.PAYOUT -> stringResource(R.string.folks_payout, who, each.title)
    ActivityKind.READING -> stringResource(R.string.folks_reading, each.title)
    ActivityKind.MAINTENANCE -> stringResource(R.string.folks_maintained, each.title)
}
