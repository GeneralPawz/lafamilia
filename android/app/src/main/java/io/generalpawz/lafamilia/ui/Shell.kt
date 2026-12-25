package io.generalpawz.lafamilia.ui

import androidx.activity.compose.BackHandler
import androidx.compose.animation.AnimatedContent
import androidx.compose.animation.AnimatedVisibility
import androidx.compose.animation.core.tween
import androidx.compose.animation.fadeIn
import androidx.compose.animation.fadeOut
import androidx.compose.animation.scaleIn
import androidx.compose.animation.slideInVertically
import androidx.compose.animation.slideOutVertically
import androidx.compose.animation.togetherWith
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.offset
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.Add
import androidx.compose.material.icons.filled.Close
import androidx.compose.material.icons.filled.Inbox
import androidx.compose.material.icons.filled.Today
import androidx.compose.material.icons.outlined.Inbox
import androidx.compose.material.icons.outlined.Today
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.ripple
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.selected
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.dp
import io.generalpawz.lafamilia.AppModel
import io.generalpawz.lafamilia.R
import io.generalpawz.lafamilia.UiState
import io.generalpawz.lafamilia.Undo
import io.generalpawz.lafamilia.core.Account
import io.generalpawz.lafamilia.core.CoreException
import io.generalpawz.lafamilia.core.HealthProblem
import io.generalpawz.lafamilia.core.HouseholdInfo
import io.generalpawz.lafamilia.core.MemberRole
import io.generalpawz.lafamilia.core.ServerInfo
import io.generalpawz.lafamilia.ui.calendar.Agenda
import io.generalpawz.lafamilia.ui.calendar.Birthdays
import io.generalpawz.lafamilia.ui.calendar.Feeds
import io.generalpawz.lafamilia.ui.calendar.Month
import io.generalpawz.lafamilia.ui.calendar.Week
import io.generalpawz.lafamilia.ui.family.Activity
import io.generalpawz.lafamilia.ui.family.Board
import io.generalpawz.lafamilia.ui.family.Contacts
import io.generalpawz.lafamilia.ui.family.Documents
import io.generalpawz.lafamilia.ui.family.InvitationSheet
import io.generalpawz.lafamilia.ui.family.Members
import io.generalpawz.lafamilia.ui.health.Cycle
import io.generalpawz.lafamilia.ui.health.EmergencyCards
import io.generalpawz.lafamilia.ui.health.Fitness
import io.generalpawz.lafamilia.ui.health.HealthDoor
import io.generalpawz.lafamilia.ui.health.HealthOverview
import io.generalpawz.lafamilia.ui.health.Illness
import io.generalpawz.lafamilia.ui.health.Migraine
import io.generalpawz.lafamilia.ui.health.Privacy
import io.generalpawz.lafamilia.ui.home.Maintenance
import io.generalpawz.lafamilia.ui.home.Manual
import io.generalpawz.lafamilia.ui.home.Meters
import io.generalpawz.lafamilia.ui.home.PlanEditor
import io.generalpawz.lafamilia.ui.home.Rooms
import io.generalpawz.lafamilia.ui.home.View3D
import io.generalpawz.lafamilia.ui.kit.Empty
import io.generalpawz.lafamilia.ui.kit.LaFamiliaTheme
import io.generalpawz.lafamilia.ui.kit.LocalPeople
import io.generalpawz.lafamilia.ui.kit.Look
import io.generalpawz.lafamilia.ui.kit.Page
import io.generalpawz.lafamilia.ui.kit.Radius
import io.generalpawz.lafamilia.ui.kit.Space
import io.generalpawz.lafamilia.ui.kit.UndoBar
import io.generalpawz.lafamilia.ui.kitchen.CookMode
import io.generalpawz.lafamilia.ui.kitchen.Cookable
import io.generalpawz.lafamilia.ui.kitchen.Import
import io.generalpawz.lafamilia.ui.kitchen.MealPlan
import io.generalpawz.lafamilia.ui.kitchen.Recipes
import io.generalpawz.lafamilia.ui.lists.CustomLists
import io.generalpawz.lafamilia.ui.lists.Gifts
import io.generalpawz.lafamilia.ui.lists.Shopping
import io.generalpawz.lafamilia.ui.lists.Wishlists
import io.generalpawz.lafamilia.ui.stock.Expiring
import io.generalpawz.lafamilia.ui.stock.LowStock
import io.generalpawz.lafamilia.ui.stock.Places
import io.generalpawz.lafamilia.ui.stock.Scan
import io.generalpawz.lafamilia.ui.stock.Search
import io.generalpawz.lafamilia.ui.tasks.AllTasks
import io.generalpawz.lafamilia.ui.tasks.MyDayPage
import io.generalpawz.lafamilia.ui.tasks.Rewards
import io.generalpawz.lafamilia.ui.tasks.Rotation
import io.generalpawz.lafamilia.ui.tasks.Routines
import io.generalpawz.lafamilia.ui.tasks.isParent
import kotlinx.coroutines.delay

/** What every screen of the household works with. */
class Scope(
    val model: AppModel,
    val state: UiState,
    val nav: Nav,
    val household: HouseholdInfo,
    val account: Account,
) {
    val canEdit: Boolean get() = household.role != MemberRole.GUEST
}

/** The module a section belongs to; `null` for Today and Inbox. */
fun UiState.moduleOf(section: String): String? = menu.firstOrNull { section in it.sections }?.id

/**
 * The app once somebody is signed in: the main pane, the bar of three
 * below it, and the radial menu in the pane's corner. The whole shell takes
 * the colours of the module that is open.
 */
@Composable
fun Shell(model: AppModel, state: UiState, server: ServerInfo, account: Account) {
    val household = state.household
    if (household == null) {
        var leaving by rememberSaveable { mutableStateOf(false) }
        LaFamiliaTheme {
            NoHousehold(state, account, onFound = model::foundHousehold, onJoin = model::join, onSignOut = { leaving = true })
            LeaveQuestion(model, state, leaving, onDone = { leaving = false })
        }
        return
    }
    val nav = rememberNav()
    val scope = Scope(model, state, nav, household, account)
    BackHandler(enabled = nav.canGoBack) { nav.back() }
    LaunchedEffect(model) {
        model.routes.collect { route ->
            val section = route.substringBefore('/')
            if (section == TODAY) {
                nav.start(TODAY)
            } else if (section == INBOX || section == SETTINGS || section == SEARCH || state.moduleOf(section) != null) {
                nav.start(TODAY)
                nav.open(section, route.substringAfter('/', "").ifEmpty { null })
            }
        }
    }

    val people = remember(household.members) { household.members.map { it.personId }.sorted() }
    CompositionLocalProvider(LocalPeople provides people) { LaFamiliaTheme(state.moduleOf(nav.section)) {
        Column(Modifier.fillMaxSize().background(Look.tones.wash)) {
            Box(Modifier.weight(1f)) {
                var veiled by remember { mutableStateOf(false) }
                AnimatedContent(
                    targetState = nav.route,
                    // What the open menu hides is not read out either.
                    modifier = if (veiled) Modifier.clearAndSetSemantics {} else Modifier,
                    transitionSpec = {
                        (fadeIn(tween(220, delayMillis = 60)) + scaleIn(tween(220, delayMillis = 60), initialScale = 0.98f))
                            .togetherWith(fadeOut(tween(90)))
                    },
                    label = "pane",
                ) { route ->
                    // The pane that leaves keeps its own colours while it fades.
                    LaFamiliaTheme(state.moduleOf(route.substringBefore('/'))) {
                        Box(Modifier.fillMaxSize().background(Look.tones.wash)) { Pane(scope, route, server) }
                    }
                }
                Trouble(state, model::clearError, Modifier.align(Alignment.TopCenter))
                Radial(state.menu, current = nav.section, onOpen = { nav.start(it); nav.chosen = true }, onVeil = { veiled = it })
                UndoHost(state.undo, model, Modifier.align(Alignment.BottomStart))
            }
            Bar(nav, scope)
        }
        nav.adding?.let { kind -> AddSheet(scope, kind) }
        state.invitation?.let { InvitationSheet(it, onClose = model::closeInvitation) }
    } }
}

@Composable
private fun Pane(scope: Scope, route: String, server: ServerInfo) {
    val section = route.substringBefore('/')
    val argument = route.substringAfter('/', "").ifEmpty { null }
    val plan = scope.state.plan
    when {
        section == TODAY -> Today(scope)
        section == INBOX -> InboxPage(scope)
        section == SETTINGS -> SettingsPage(scope, server)
        section == SEARCH -> Finder(scope)
        section == "tasks_my_day" -> MyDayPage(scope)
        section == "tasks_all" -> AllTasks(scope)
        section == "tasks_rotation" -> Rotation(scope)
        section == "tasks_routines" -> Routines(scope)
        section == "tasks_rewards" -> Rewards(scope)
        section == "calendar_agenda" -> Agenda(scope)
        section == "calendar_week" -> Week(scope)
        section == "calendar_month" -> Month(scope)
        section == "calendar_birthdays" -> Birthdays(scope)
        section == "calendar_feeds" -> Feeds(scope)
        section == "lists_shopping" -> Shopping(scope, at = argument)
        section == "lists_wishlists" -> Wishlists(scope, at = argument)
        section == "lists_custom" -> CustomLists(scope, at = argument)
        section == "lists_gifts" -> Gifts(scope)
        section == "kitchen_recipes" -> Recipes(scope, at = argument)
        section == "kitchen_meal_plan" -> MealPlan(scope)
        section == "kitchen_cook" -> if (argument == null) Cookable(scope) else CookMode(scope, argument)
        section == "kitchen_import" -> Import(scope, at = argument)
        section == "family_board" -> Board(scope)
        section == "family_members" -> Members(scope)
        section == "family_contacts" -> Contacts(scope)
        section == "family_documents" -> Documents(scope)
        section == "family_activity" -> Activity(scope)
        section == "home_plan" && plan != null -> PlanEditor(scope, plan)
        section == "home_view_3d" && plan != null -> View3D(scope, plan, highlight = argument)
        section == "home_rooms" && plan != null -> Rooms(scope, plan)
        section == "home_maintenance" -> Maintenance(scope)
        section == "home_meters" -> Meters(scope)
        section == "home_manual" -> Manual(scope)
        section == "inventory_places" -> Places(scope, at = argument)
        section == "inventory_search" -> Search(scope)
        section == "inventory_scan" -> Scan(scope)
        section == "inventory_expiring" -> Expiring(scope)
        section == "inventory_low_stock" -> LowStock(scope)
        section == "health_emergency" -> EmergencyCards(scope)
        section.startsWith("health_") -> HealthDoor(scope, stringResource(R.string.nav_health)) { open ->
            when {
                section == "health_fitness" -> Fitness(scope)
                section == "health_illness" -> Illness(scope, at = argument)
                section == "health_cycle" -> Cycle(scope)
                section == "health_migraine" -> Migraine(scope, at = argument)
                argument == "privacy" -> Privacy(scope, open.readersChecked)
                else -> HealthOverview(scope, open)
            }
        }
        else -> Coming(section)
    }
}

/** Today, New and Inbox. New makes what fits the screen that is open. */
@Composable
private fun Bar(nav: Nav, scope: Scope) {
    val toCheck = scope.loaded { core, space -> core.toCheck(space) }
    Box(Modifier.fillMaxWidth().background(Look.tones.surface)) {
        Row(
            Modifier.fillMaxWidth().navigationBarsPadding().heightIn(min = 72.dp).padding(horizontal = Space.s),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            BarItem(
                if (nav.section == TODAY) Icons.Filled.Today else Icons.Outlined.Today,
                stringResource(R.string.shell_today),
                chosen = nav.section == TODAY,
                onClick = { nav.start(TODAY) },
                modifier = Modifier.weight(1f),
            )
            val add = stringResource(R.string.shell_add)
            Box(Modifier.weight(1f), contentAlignment = Alignment.Center) {
                Box(
                    Modifier
                        .size(width = 76.dp, height = 52.dp)
                        .clip(RoundedCornerShape(20.dp))
                        .background(if (scope.canEdit) Look.tones.accent else Look.tones.raised)
                        .clickable(enabled = scope.canEdit, role = Role.Button) { nav.adding = kindFor(scope, nav.section) }
                        .semantics { contentDescription = add },
                    contentAlignment = Alignment.Center,
                ) {
                    Icon(
                        Icons.Filled.Add,
                        contentDescription = null,
                        tint = if (scope.canEdit) Look.tones.onAccent else Look.tones.inkSoft,
                        modifier = Modifier.size(28.dp),
                    )
                }
            }
            BarItem(
                if (nav.section == INBOX) Icons.Filled.Inbox else Icons.Outlined.Inbox,
                stringResource(R.string.shell_inbox),
                chosen = nav.section == INBOX,
                dot = !toCheck.isNullOrEmpty() && scope.isParent,
                onClick = { nav.start(INBOX) },
                modifier = Modifier.weight(1f),
            )
        }
    }
}

@Composable
private fun BarItem(icon: ImageVector, text: String, chosen: Boolean, onClick: () -> Unit, modifier: Modifier = Modifier, dot: Boolean = false) {
    val ink = if (chosen) Look.tones.accent else Look.tones.inkSoft
    Column(
        modifier
            .clickable(
                interactionSource = remember { MutableInteractionSource() },
                indication = ripple(bounded = false, radius = 48.dp),
                role = Role.Tab,
                onClick = onClick,
            )
            .semantics { selected = chosen }
            .padding(vertical = Space.s),
        horizontalAlignment = Alignment.CenterHorizontally,
        verticalArrangement = Arrangement.spacedBy(3.dp),
    ) {
        Box {
            Icon(icon, contentDescription = null, tint = ink, modifier = Modifier.size(26.dp))
            if (dot) {
                Box(
                    Modifier.align(Alignment.TopEnd).offset(x = 3.dp, y = (-2).dp)
                        .size(10.dp).clip(CircleShape).background(Look.tones.surface).padding(1.5.dp)
                        .clip(CircleShape).background(Look.states.warn.text),
                )
            }
        }
        Text(text, style = MaterialTheme.typography.labelMedium, color = ink)
    }
}

/** What a change ran into, said once. */
@Composable
private fun Trouble(state: UiState, onDismiss: () -> Unit, modifier: Modifier = Modifier) {
    val problem = shellProblem(state) ?: return
    Surface(
        color = Look.states.alarm.soft,
        shape = RoundedCornerShape(Radius.field),
        shadowElevation = 6.dp,
        modifier = modifier.statusBarsPadding().padding(Space.m),
    ) {
        Row(Modifier.padding(start = Space.l), verticalAlignment = Alignment.CenterVertically) {
            Text(
                problem,
                style = MaterialTheme.typography.bodyMedium,
                color = Look.states.alarm.text,
                modifier = Modifier.weight(1f).padding(vertical = Space.m),
            )
            IconButton(onClick = onDismiss) {
                Icon(Icons.Filled.Close, contentDescription = stringResource(R.string.shell_dismiss), tint = Look.states.alarm.text)
            }
        }
    }
}

@Composable
private fun UndoHost(undo: Undo?, model: AppModel, modifier: Modifier = Modifier) {
    // What the bar says stays while it slides away.
    var last by remember { mutableStateOf(undo) }
    if (undo != null) last = undo
    LaunchedEffect(undo) {
        if (undo != null) {
            delay(6_000)
            model.forgetUndo(undo)
        }
    }
    AnimatedVisibility(
        visible = undo != null,
        enter = slideInVertically { it } + fadeIn(),
        exit = slideOutVertically { it } + fadeOut(),
        // The orb keeps its corner.
        modifier = modifier.padding(start = Space.m, bottom = 18.dp, end = 84.dp),
    ) { last?.let { shown -> UndoBar(shown.message, onUndo = { model.undo(shown) }) } }
}

@Composable
private fun Coming(section: String) {
    val context = LocalContext.current
    Page(navLabel(context, section)) {
        item { Empty(navIcon(section), stringResource(R.string.shell_coming_title), stringResource(R.string.shell_coming)) }
    }
}

/** What went wrong in the shell, in the person's words. */
@Composable
fun shellProblem(state: UiState): String? = when (val error = state.error) {
    null -> null
    // Asked as a question of its own, see [LeaveQuestion].
    is CoreException.HealthOfOther -> null
    is CoreException.Offline -> stringResource(R.string.shell_offline)
    is CoreException.Invalid -> stringResource(R.string.app_error_generic, error.reason)
    is CoreException.Health -> stringResource(
        when (error.problem) {
            HealthProblem.WRONG_RECOVERY_KEY -> R.string.health_problem_wrong_key
            HealthProblem.KEY_CHANGED -> R.string.health_problem_changed
            HealthProblem.KEY_MISMATCH -> R.string.health_problem_mismatch
            HealthProblem.LINK_EXPIRED -> R.string.health_problem_link
            HealthProblem.NOT_ALLOWED -> R.string.health_problem_not_allowed
            HealthProblem.WENT_BACK -> R.string.health_problem_back
            HealthProblem.MISSING -> R.string.health_problem_missing
            HealthProblem.UNTRUSTED -> R.string.health_problem_untrusted
            HealthProblem.MORE_READERS -> R.string.health_problem_more_readers
            HealthProblem.LOCKED, HealthProblem.UNREADABLE -> R.string.health_problem_unreadable
            HealthProblem.ALREADY_SET_UP -> R.string.health_set_up_elsewhere
            HealthProblem.NOT_SET_UP, HealthProblem.NO_KEYS -> R.string.health_problem_keys
        },
    )
    is CoreException.Server -> when (error.code) {
        "invalid_invitation" -> stringResource(R.string.shell_invitation_failed)
        "forbidden" -> stringResource(R.string.shell_not_allowed)
        "last_admin" -> stringResource(R.string.shell_last_admin)
        "vaults_left_behind" -> stringResource(R.string.health_left_behind)
        "vaults_exist" -> stringResource(R.string.health_set_up_elsewhere)
        "erased" -> stringResource(R.string.health_erased)
        else -> stringResource(R.string.app_error_generic, "${error.status} ${error.code}")
    }
    is CoreException.Storage -> stringResource(R.string.app_error_generic, error.reason)
    is CoreException.NotLaFamilia -> stringResource(R.string.app_error_not_lafamilia)
    is CoreException.NewerServer -> stringResource(R.string.app_error_newer_server)
    else -> stringResource(R.string.app_error_sign_in)
}

/** The same within a sheet that stays open: the message above the page would be behind it. */
@Composable
fun SheetProblem(scope: Scope) {
    val text = shellProblem(scope.state) ?: return
    Text(
        text,
        style = MaterialTheme.typography.bodyMedium,
        color = Look.states.alarm.text,
        modifier = Modifier.fillMaxWidth().clip(RoundedCornerShape(16.dp)).background(Look.states.alarm.soft).padding(Space.m).semantics { liveRegion = LiveRegionMode.Polite },
    )
}
