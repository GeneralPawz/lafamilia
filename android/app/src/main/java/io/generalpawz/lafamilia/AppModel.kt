package io.generalpawz.lafamilia

import android.app.Activity
import android.app.Application
import android.os.SystemClock
import androidx.lifecycle.AndroidViewModel
import androidx.lifecycle.viewModelScope
import io.generalpawz.lafamilia.core.Core
import io.generalpawz.lafamilia.core.CoreException
import io.generalpawz.lafamilia.core.HealthState
import io.generalpawz.lafamilia.core.HomePlan
import io.generalpawz.lafamilia.core.HouseholdInfo
import io.generalpawz.lafamilia.core.ImportedEntry
import io.generalpawz.lafamilia.core.InvitationInfo
import io.generalpawz.lafamilia.core.MaintenanceInfo
import io.generalpawz.lafamilia.core.ManualInfo
import io.generalpawz.lafamilia.core.MemberRole
import io.generalpawz.lafamilia.core.MeterInfo
import io.generalpawz.lafamilia.core.NavModule
import io.generalpawz.lafamilia.core.Status
import io.generalpawz.lafamilia.core.navigation
import io.generalpawz.lafamilia.platform.Attacks
import io.generalpawz.lafamilia.platform.EmergencyLock
import io.generalpawz.lafamilia.platform.Push
import io.generalpawz.lafamilia.platform.Reminders
import io.generalpawz.lafamilia.platform.SyncWorker
import io.generalpawz.lafamilia.platform.Widgets
import java.time.LocalDate
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.NonCancellable
import kotlinx.coroutines.channels.Channel
import kotlinx.coroutines.coroutineScope
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.receiveAsFlow
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.launch
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.withContext
import org.json.JSONObject

/** What keeps the person waiting. */
enum class Busy { Connecting, SigningIn, Working }

/** Something the screen has to tell that the core has no word for. */
enum class Notice { NoBrowser }

/** A note on the household's board. */
data class Note(val id: String, val text: String, val author: String, val authorId: String, val created: Long, val photo: String = "")

/** Something that just happened and can be taken back. */
data class Undo(val message: String, val mark: ULong)

data class UiState(
    /** Where the app stands; `null` until the phone's own database is read. */
    val status: Status? = null,
    val busy: Busy? = null,
    val error: CoreException? = null,
    val notice: Notice? = null,
    val menu: List<NavModule> = emptyList(),
    /** The household on screen: the person's first. `null` while they have none. */
    val household: HouseholdInfo? = null,
    val notes: List<Note> = emptyList(),
    /** Edits that the server has not taken yet. */
    val waiting: Int = 0,
    /** Whether the last exchange with the server worked; `null` before the first. */
    val online: Boolean? = null,
    val invitation: InvitationInfo? = null,
    /** The home's plan; `null` while there is no household. */
    val plan: HomePlan? = null,
    val jobs: List<MaintenanceInfo> = emptyList(),
    val meters: List<MeterInfo> = emptyList(),
    val manual: List<ManualInfo> = emptyList(),
    /** Supplies that expire within three days, and that run low. */
    val expiringSoon: Int = 0,
    val runningLow: Int = 0,
    /** Counts up whenever the phone's records were read again: screens that ask the core themselves ask again. */
    val revision: Long = 0,
    val undo: Undo? = null,
)

/** The phone's date as the core counts days: `YYYY-MM-DD`. */
fun today(): String = LocalDate.now().toString()

/**
 * The screens' view of the core. Every decision is the core's; this class
 * only runs its calls off the main thread and holds what the screen shows.
 */
/** How long the app may be away, in milliseconds, before health asks again. */
private const val AWAY = 120_000L

class AppModel(app: Application) : AndroidViewModel(app) {
    private val _state = MutableStateFlow(UiState())
    val state: StateFlow<UiState> = _state.asStateFlow()

    private val _browser = Channel<String>(Channel.BUFFERED)

    /** Addresses to open in the browser, each exactly once. */
    val browser: Flow<String> = _browser.receiveAsFlow()

    private val _routes = Channel<String>(Channel.CONFLATED)

    /** Screens that something outside the app asked for, such as a notification. */
    val routes: Flow<String> = _routes.receiveAsFlow()

    private val syncing = Mutex()

    init {
        viewModelScope.launch {
            val menu = withContext(Dispatchers.Default) { navigation() }
            _state.update { it.copy(menu = menu) }
            show()
            if (_state.value.status is Status.SignedIn) {
                // The phone's memory decides the first screen; the server
                // has the last word, when it can be reached.
                try {
                    onCore { it.refreshAccount() }
                } catch (_: CoreException) {
                }
                show()
            }
        }
    }

    fun connect(address: String) = run(Busy.Connecting) { it.connect(address) }

    fun signIn(providerId: String?) {
        again = { signIn(providerId) }
        run(Busy.Working) { _browser.send(it.beginSignInAs(providerId, getApplication<LaFamiliaApp>().resources.configuration.locales[0].language)) }
    }

    /** What was tried when the core asked about health entries that would go with it. */
    private var again: () -> Unit = {}

    /** Does it all the same. A sign-in begins afresh, since its one-time code is spent. */
    fun wipeAndGoOn() {
        clearError()
        viewModelScope.launch {
            onCore { it.allowHealthWipe() }
            again()
        }
    }

    /** The browser has handed the sign-in back. This is never dropped. */
    fun finishSignIn(callback: String) = run(Busy.SigningIn, always = true) {
        it.finishSignIn(callback)
        exchange(it)
    }

    /** How the person's health keys stand on this phone, unlocked if nothing more is asked for; `null` when that is not known. */
    suspend fun health(): HealthState? = try {
        onCore { core -> core.healthState().let { if (it is HealthState.Locked && !core.healthPrefs().askToUnlock) core.healthUnlock() else it } }
    } catch (_: CoreException) {
        null
    }

    /** [healthToo] once the person has agreed that the health key on this phone goes with it. */
    fun signOut(healthToo: Boolean) = run(Busy.Working) {
        if (healthToo) it.allowHealthWipe()
        it.signOut()
        Push.stop(getApplication())
        // The health data are gone from the phone, so is what the notification of an attack says of them.
        Attacks.clear(getApplication())
        EmergencyLock.clear(getApplication())
        SyncWorker.cancel(getApplication())
    }

    fun forgetServer() {
        again = ::forgetServer
        run(Busy.Working) {
            it.forgetServer()
            Push.stop(getApplication())
            Attacks.clear(getApplication())
            EmergencyLock.clear(getApplication())
        }
    }

    /** Opens a page of the web, as the sign-in does. */
    fun openPage(url: String) {
        viewModelScope.launch { _browser.send(url) }
    }

    /** Turns "know at once" on: settles the distributor, then asks it for an endpoint. */
    fun pushOn(activity: Activity) = Push.choose(activity) { chosen ->
        if (chosen) {
            viewModelScope.launch {
                try {
                    onCore { Push.register(getApplication(), it) }
                } catch (e: CoreException) {
                    _state.update { it.copy(error = e) }
                }
            }
        }
    }

    fun pushOff() {
        viewModelScope.launch { onCore { Push.unregister(getApplication(), it) } }
    }

    fun browserMissing() = _state.update { it.copy(notice = Notice.NoBrowser) }

    fun foundHousehold(name: String) = run(Busy.Working) { it.createHousehold(name) }

    fun join(codeOrLink: String) = run(Busy.Working) { it.acceptInvitation(codeOrLink) }

    fun invite(role: MemberRole) = run(Busy.Working) { core ->
        val household = _state.value.household ?: return@run
        val invitation = core.invite(household.id, role)
        _state.update { it.copy(invitation = invitation) }
    }

    /**
     * Changes the household itself: its name, who belongs to it and as
     * what. That is the server's to do, so it needs a connection and cannot
     * be taken back by [undo].
     */
    fun administer(onDone: () -> Unit = {}, block: suspend (Core, HouseholdInfo) -> Unit) {
        val household = _state.value.household ?: return
        run(Busy.Working) { core ->
            block(core, household)
            withContext(Dispatchers.Main) { onDone() }
        }
    }

    fun closeInvitation() = _state.update { it.copy(invitation = null) }

    fun clearError() = _state.update { it.copy(error = null) }

    /** Opens a screen by its route as soon as the household is on screen. */
    fun show(route: String) {
        _routes.trySend(route)
    }

    /** Pins a note. It shows at once and reaches the others with the next exchange. */
    fun pin(text: String, photo: String = "", onDone: () -> Unit = {}) {
        val me = (_state.value.status as? Status.SignedIn)?.account ?: return
        change(onDone = onDone) { core, space ->
            val id = core.newRecordId()
            val note = JSONObject()
                .put("kind", "note")
                .put("text", text.trim())
                .apply { if (photo.isNotEmpty()) put("photo", photo) }
                .put("author", me.name)
                .put("author_id", me.personId)
                .put("created", System.currentTimeMillis())
            core.setFields(space, id, note.toString())
        }
    }

    /**
     * Changes the household's records. It shows at once and reaches the
     * others with the next exchange. With a [message] the person can take
     * it back for a while. [onDone] runs when the screen's state has the
     * change; it does not run when the change was refused.
     */
    fun change(message: String? = null, onDone: () -> Unit = {}, block: suspend (Core, String) -> Unit) {
        val space = _state.value.household?.sharedSpace ?: return
        viewModelScope.launch {
            val mark = onCore { it.undoMark() }
            val worked = try {
                onCore { block(it, space) }
                true
            } catch (e: CoreException) {
                _state.update { it.copy(error = e) }
                false
            }
            show()
            if (worked) {
                if (message != null) _state.update { it.copy(undo = Undo(message, mark)) }
                onDone()
            }
            sync()
        }
    }

    /** Takes back what [undo] offers. */
    fun undo(undo: Undo) {
        _state.update { it.copy(undo = null) }
        change { core, _ -> core.undoTo(undo.mark) }
    }

    fun forgetUndo(undo: Undo) = _state.update { if (it.undo == undo) it.copy(undo = null) else it }

    /** The home as a 3D model (a glTF file): all of it, or one storey; [highlight] is a place or thing to mark. */
    suspend fun homeModel(level: Int?, highlight: String?): ByteArray? {
        val space = _state.value.household?.sharedSpace ?: return null
        return try {
            onCore { it.homeModel(space, level, highlight) }
        } catch (_: CoreException) {
            null
        }
    }

    /** Like [read], for what the screen can do without: offline it is simply not there. */
    suspend fun <T> quietly(block: suspend (Core, String) -> T): T? {
        val space = _state.value.household?.sharedSpace ?: return null
        return try {
            onCore { block(it, space) }
        } catch (_: CoreException) {
            null
        }
    }

    /** Changes what the household follows out there: saved first, then fetched, which may take a moment. */
    fun follow(block: suspend (Core, String) -> Unit) {
        viewModelScope.launch {
            read(block)
            show()
            sync()
        }
    }

    /** Asks the core something about the household's records; `null` when it failed, and the screen says why. */
    suspend fun <T> read(block: suspend (Core, String) -> T): T? {
        val space = _state.value.household?.sharedSpace ?: return null
        return try {
            onCore { block(it, space) }
        } catch (e: CoreException) {
            _state.update { it.copy(error = e) }
            null
        }
    }

    /**
     * Keeps the household current while the app is on screen: at once, when
     * the server says that somebody changed something, and now and then in
     * case the line to it is cut. What still waits when the app leaves the
     * screen is sent from the background.
     */
    suspend fun stayCurrent() {
        val app = getApplication<LaFamiliaApp>()
        SyncWorker.schedule(app)
        lockHealth()
        withContext(Dispatchers.IO) { app.core.healthBack() }
        try {
            coroutineScope {
                launch { app.live.changes(withContext(Dispatchers.IO) { app.core }).collect { sync() } }
                launch {
                    try {
                        onCore { Push.renew(app, it) }
                    } catch (_: CoreException) {
                        // Offline: it is tried again at the next start.
                    }
                }
                while (true) {
                    sync()
                    delay(if (_state.value.online == false) 15_000 else 120_000)
                }
            }
        } finally {
            left = SystemClock.elapsedRealtime()
            // The core cannot lock on a timer: it learns when the app left, and the attack screen hides names two minutes later.
            // All of it in one block that cannot be cancelled: leaving the screen has already cancelled this coroutine, and
            // coming back from another dispatcher would end it before the rest is done.
            withContext(NonCancellable) {
                withContext(Dispatchers.IO) { app.core.healthLeft(System.currentTimeMillis()) }
                // What is there now the person has had before them.
                quietly { core, space -> core.newsSeen(space, today()) }
                if (_state.value.waiting > 0) SyncWorker.soon(app)
            }
        }
    }

    /** The recovery key while it waits to be written down. In memory only, and not a screen's to lose. */
    val recovery = MutableStateFlow<String?>(null)

    /** Keys are being made: until then nobody asks how things stand. */
    val makingKeys = MutableStateFlow(false)

    /** Makes a recovery key, by setting health up, starting over or replacing the old one. */
    fun makeRecoveryKey(make: suspend (Core) -> String) {
        if (makingKeys.value) return
        makingKeys.value = true
        viewModelScope.launch {
            read { core, _ -> make(core) }?.let { recovery.value = it }
            makingKeys.value = false
            show()
        }
    }

    fun recoveryWritten() {
        recovery.value = null
        change { core, _ -> core.healthRecoveryConfirmed() }
    }

    /** Takes over health entries that other apps have noted; nothing moves on screen unless some are new. */
    suspend fun take(person: String, entries: List<ImportedEntry>) {
        val new = try {
            onCore { it.fitnessImport(person, entries) }
        } catch (_: CoreException) {
            0u
        }
        if (new > 0u) sync()
    }

    /** When the app left the screen last; 0: not yet. */
    private var left = 0L

    /** Closes the health records after a while away, for who wants to be asked. */
    private suspend fun lockHealth() {
        if (left == 0L || SystemClock.elapsedRealtime() - left < AWAY) return
        try {
            onCore { if (it.healthPrefs().askToUnlock) it.healthLock() }
            // At once, not after the next exchange: what was open must not stay on screen.
            show()
        } catch (_: CoreException) {
        }
    }

    /** Sends what waits and fetches what others did. Quiet: the screen keeps working meanwhile. */
    fun sync() {
        if (_state.value.status !is Status.SignedIn) return
        viewModelScope.launch {
            try {
                onCore { exchange(it) }
            } catch (_: CoreException) {
            }
            show()
        }
    }

    /** One exchange with the server at a time; who comes second waits for the first. */
    private suspend fun exchange(core: Core) {
        syncing.lock()
        try {
            core.sync()
            _state.update { it.copy(online = true) }
            // Others' calendars, when it is time: about twice a day.
            _state.value.household?.sharedSpace?.let { core.refreshOutsideCalendars(it, false) }
        } catch (e: CoreException.Offline) {
            _state.update { it.copy(online = false) }
        } finally {
            syncing.unlock()
        }
    }

    /** Reads from the core what the screen shows. */
    private suspend fun show() {
        try {
            val shown = onCore { core ->
                val status = core.status()
                val household = if (status is Status.SignedIn) core.households().firstOrNull() else null
                val space = household?.sharedSpace
                Shown(
                    status = status,
                    household = household,
                    notes = space?.let { notesIn(core, it) }.orEmpty(),
                    waiting = core.waitingEdits().toInt(),
                    plan = space?.let(core::homePlan),
                    jobs = space?.let(core::maintenance).orEmpty(),
                    meters = space?.let(core::meters).orEmpty(),
                    manual = space?.let(core::manual).orEmpty(),
                    expiringSoon = space?.let { core.expiringItems(it, today(), 3u).size } ?: 0,
                    runningLow = space?.let { core.lowStock(it, today()).size } ?: 0,
                )
            }
            _state.update {
                it.copy(
                    status = shown.status,
                    household = shown.household,
                    notes = shown.notes,
                    waiting = shown.waiting,
                    plan = shown.plan,
                    jobs = shown.jobs,
                    meters = shown.meters,
                    manual = shown.manual,
                    expiringSoon = shown.expiringSoon,
                    runningLow = shown.runningLow,
                    revision = it.revision + 1,
                )
            }
            if (shown.household != null) onCore { Reminders.plan(getApplication(), it) } else onCore { EmergencyLock.refresh(getApplication(), it) }
            Widgets.update(getApplication())
        } catch (e: CoreException) {
            _state.update { it.copy(error = e) }
        }
    }

    private class Shown(
        val status: Status,
        val household: HouseholdInfo?,
        val notes: List<Note>,
        val waiting: Int,
        val plan: HomePlan?,
        val jobs: List<MaintenanceInfo>,
        val meters: List<MeterInfo>,
        val manual: List<ManualInfo>,
        val expiringSoon: Int,
        val runningLow: Int,
    )

    private fun notesIn(core: Core, space: String): List<Note> =
        core.records(space).mapNotNull { record ->
            val fields = JSONObject(record.fieldsJson)
            if (fields.optString("kind") != "note" || !fields.has("text")) return@mapNotNull null
            Note(
                record.id,
                fields.optString("text"),
                fields.optString("author"),
                fields.optString("author_id"),
                fields.optLong("created"),
                fields.optString("photo"),
            )
        }.sortedByDescending { it.created }

    private fun run(busy: Busy, always: Boolean = false, block: suspend (Core) -> Unit) {
        // A second tap while the first is still at work does nothing.
        if (!always && _state.value.busy != null) return
        _state.update { it.copy(busy = busy, error = null, notice = null) }
        viewModelScope.launch {
            val error = try {
                onCore(block)
                null
            } catch (e: CoreException) {
                e
            }
            show()
            _state.update { it.copy(busy = null, error = error ?: it.error) }
        }
    }

    private suspend fun <T> onCore(block: suspend (Core) -> T): T =
        withContext(Dispatchers.IO) { block(getApplication<LaFamiliaApp>().core) }
}
