package io.generalpawz.lafamilia.ui.health

import android.app.Application
import androidx.activity.compose.BackHandler
import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.safeDrawing
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.layout.windowInsetsPadding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.Check
import androidx.compose.material.icons.filled.Warning
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableLongStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.selected
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import androidx.lifecycle.AndroidViewModel
import androidx.lifecycle.viewModelScope
import io.generalpawz.lafamilia.LaFamiliaApp
import io.generalpawz.lafamilia.R
import io.generalpawz.lafamilia.core.AttackDraft
import io.generalpawz.lafamilia.core.AttackState
import io.generalpawz.lafamilia.core.Core
import io.generalpawz.lafamilia.core.CoreException
import io.generalpawz.lafamilia.core.Effect
import io.generalpawz.lafamilia.core.MigraineMedicineInfo
import io.generalpawz.lafamilia.core.Pain
import io.generalpawz.lafamilia.core.RunningAttack
import io.generalpawz.lafamilia.core.Said
import io.generalpawz.lafamilia.core.Side
import io.generalpawz.lafamilia.core.Status
import io.generalpawz.lafamilia.platform.Attacks
import io.generalpawz.lafamilia.platform.Reminders
import io.generalpawz.lafamilia.platform.SyncWorker
import io.generalpawz.lafamilia.ui.dayText
import io.generalpawz.lafamilia.ui.kit.Card
import io.generalpawz.lafamilia.ui.kit.LaFamiliaTheme
import io.generalpawz.lafamilia.ui.kit.ListRow
import io.generalpawz.lafamilia.ui.kit.Look
import io.generalpawz.lafamilia.ui.kit.MainButton
import io.generalpawz.lafamilia.ui.kit.Page
import io.generalpawz.lafamilia.ui.kit.Radius
import io.generalpawz.lafamilia.ui.kit.Space
import io.generalpawz.lafamilia.ui.kit.Tones
import io.generalpawz.lafamilia.ui.kit.group
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.NonCancellable
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.launch
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.withLock
import kotlinx.coroutines.withContext
import java.time.LocalDate
import java.time.format.DateTimeFormatter
import java.time.format.FormatStyle

/*
 * The screen of somebody who has an attack and opens it with one eye closed.
 * Everything is decided so that nothing has to be read:
 *
 * - black, and warm tones that keep 4.5 to 1 without glaring; no red, no
 *   motion, no ripple, no ticking clock (the start time is fixed);
 * - buttons at least 88 dp high; a tap is saved by the core at once and can be
 *   taken back; a failure says so with the time of the first tap;
 * - the end is on another page and at the other end of the screen than the
 *   start, so that a double tap cannot end what it began;
 * - what the core decides (names hidden, a question due, an end that needs a
 *   time) is only drawn here.
 */

/** The tones of this screen. Contrast of text on ground: ink 13.8, soft ink 8.2, on accent 5.3, on soft 10.3. */
internal val QuietTones = Tones(
    wash = Color(0xFF000000),
    surface = Color(0xFF17110C),
    raised = Color(0xFF221A12),
    line = Color(0xFF4A3A28),
    ink = Color(0xFFE2CFAE),
    inkSoft = Color(0xFFB49F7E),
    accent = Color(0xFFA87F46),
    onAccent = Color(0xFF140D05),
    soft = Color(0xFF3B2A17),
    onSoft = Color(0xFFF0DDBB),
)

@Composable
internal fun QuietTheme(content: @Composable () -> Unit) = LaFamiliaTheme(dark = true, own = QuietTones, content = content)

/** Where the screen is. */
internal enum class Step { Main, Medicine, How, StartTime, End, EndTime, Ended, Help, Who }

/** A save that did not work: the time of the first tap stays what is noted when it is tried again. */
/** [again] is `null` for a refusal that can never work: the same tap would be refused again, so only the truth is shown. */
internal class Failure(val at: Long, val again: (() -> Unit)?)

/** What takes the last save back. */
internal class Undo(val at: Long, val what: String, val mistake: Boolean = false, val undo: () -> Unit)

/**
 * What the quiet screen shows and does. Every call goes to the core, which
 * works with the identity from the secure store: it has to work while the
 * phone is locked and offline.
 */
internal class QuietModel(app: Application) : AndroidViewModel(app) {
    private val core: Core get() = getApplication<LaFamiliaApp>().core
    private val lock = Mutex()
    private var me: String? = null
    private var key: String? = null

    /** Whether the screen was opened on this model: after the process died, Android makes a new model for an old screen. */
    var opened = false
        private set
    var loaded by mutableStateOf(false)
        private set
    /** The diary is off, or nobody is signed in. */
    var off by mutableStateOf(false)
        private set
    var hidden by mutableStateOf(false)
        private set
    var attack by mutableStateOf<RunningAttack?>(null)
        private set
    /** Every attack that runs, for the choice when more than one does. */
    var running by mutableStateOf<List<RunningAttack>>(emptyList())
        private set
    var names by mutableStateOf<Map<String, String>>(emptyMap())
        private set
    var step by mutableStateOf(Step.Main)
    var failure by mutableStateOf<Failure?>(null)
        private set
    /** The core could not be read at all: what is on screen would be a guess. */
    var unreadable by mutableStateOf(false)
        private set
    var undo by mutableStateOf<Undo?>(null)
        private set
    /** The end that was just said, on the page that follows it. */
    var endedAt by mutableStateOf<Long?>(null)
        private set
    /** The time the page of a time shows, moved by its buttons. */
    var pick by mutableLongStateOf(0L)
    var closing by mutableStateOf(false)
        private set
    /** Whether somebody may start an attack here: nothing of the person's own runs. */
    val canStart: Boolean get() = running.none { it.person == me }

    fun name(person: String): String? = names[person]?.takeIf { person != me }

    /**
     * Opens what `key` names, or the person's own attack, or begins one (unless
     * [begin] is off, as when the screen comes back after Android recreated
     * it and nobody tapped). [at] is the moment of the first tap, kept
     * through every retry. With [end] the page that asks how it ended opens.
     */
    fun open(key: String?, at: Long? = null, end: Boolean = false, begin: Boolean = true) {
        opened = true
        val first = at ?: System.currentTimeMillis()
        this.key = key
        step = Step.Main
        failure = null
        undo = null
        endedAt = null
        attack = null
        viewModelScope.launch {
            lock.withLock {
                if (!look(first) { open(key, first, end, begin) }) return@withLock
                if (key != null) {
                    if (end && attack?.attack?.state != AttackState.UNSURE) step = Step.End
                    return@withLock
                }
                val own = running.filter { it.person == me }
                when {
                    running.isEmpty() -> if (begin) begin(first)
                    own.size == 1 && running.size == 1 -> attack = own.single().also { this@QuietModel.key = it.key }
                    else -> step = Step.Who
                }
            }
        }
        fresh()
    }

    /** Looks again, as when the screen comes back. */
    fun again() {
        if (!loaded) return
        viewModelScope.launch { lock.withLock { look(System.currentTimeMillis()) { open(key, begin = false) } } }
        fresh()
    }

    /** The key to open again after Android recreated the screen. */
    fun currentKey(): String? = attack?.key ?: key

    /**
     * Asks the server what the others noted meanwhile, without holding
     * anything up: the other parent may have given the dose a minute ago. The
     * screen is read again when something came.
     */
    private fun fresh() {
        viewModelScope.launch {
            val came = withContext(Dispatchers.IO) {
                try {
                    core.sync()
                    true
                } catch (_: CoreException) {
                    false
                }
            }
            if (came) {
                lock.withLock { look(System.currentTimeMillis()) { open(key, begin = false) } }
                // What the notification and the widget show follows what the others noted.
                withContext(Dispatchers.IO) { Reminders.plan(getApplication(), core) }
            }
        }
    }

    private suspend fun look(first: Long, retry: () -> Unit): Boolean {
        try {
            val answer = withContext(Dispatchers.IO) {
                val mine = (core.status() as? Status.SignedIn)?.account?.personId
                val people = core.households().flatMap { it.members }.associate { it.personId to it.name.substringBefore(' ') }
                Triple(mine, people, core.migraineNow(System.currentTimeMillis()))
            }
            me = answer.first
            names = answer.second
            val now = answer.third
            hidden = now.namesHidden
            off = me == null || !now.enabled
            running = now.running
            val found = select(now.running)
            if (found != null) {
                attack = found
                key = found.key
            } else if (endedAt == null) {
                attack = null
            }
            // A start that was just made can be taken back, whoever made it and however the screen was opened; once the core says no, the offer goes.
            if (found != null && found.canCancel && undo == null) {
                undo = Undo(found.attack.start, "", mistake = true) { cancel() }
            } else if (undo?.mistake == true && found?.canCancel != true) {
                undo = null
            }
            // Only a failed reading is replaced by a good one: a change that was not saved stays said until it is saved.
            if (unreadable) failure = null
            unreadable = false
        } catch (_: CoreException) {
            unreadable = true
            failure = Failure(first, retry)
        }
        loaded = true
        return !unreadable && !off
    }

    private fun select(list: List<RunningAttack>): RunningAttack? {
        val wanted = key
        return if (wanted == null) {
            list.singleOrNull { it.person == me }
        } else {
            // Another phone may have tidied up: the key changed, the person did not.
            list.firstOrNull { it.key == wanted } ?: attack?.let { was -> list.singleOrNull { it.person == was.person } }
        }
    }

    fun choose(chosen: RunningAttack) {
        key = chosen.key
        attack = chosen
        step = Step.Main
    }

    /**
     * Saves one change at the moment of the tap. When the core refuses, the
     * screen says so and offers the same change again with that same time.
     * [change] returns what takes it back, if anything does.
     */
    private fun save(at: Long, after: Step? = null, then: () -> Unit = {}, what: String = "", change: (Core) -> (() -> Unit)?) {
        // Not in the scope of the screen: a tap is written, and a second one that waits for the first is too, if the screen is closed right after.
        writes.launch {
            lock.withLock {
                try {
                    val back = withContext(Dispatchers.IO + NonCancellable) {
                        change(core).also {
                            SyncWorker.soon(getApplication())
                            Reminders.plan(getApplication(), core)
                        }
                    }
                    if (failure?.at == at) failure = null
                    undo = back?.let { Undo(at, what, undo = it) }
                    look(at) { open(key, begin = false) }
                    if (after != null) step = after
                    then()
                } catch (e: CoreException) {
                    // The truth may have changed under the tap (ended on another phone): look, then say what is not saved.
                    look(at) { open(key, begin = false) }
                    failure = failureOf(e, at) { save(at, after, then, what, change) }
                }
            }
        }
    }

    private fun failureOf(e: CoreException, at: Long, again: () -> Unit) = Failure(at, again.takeUnless { e is CoreException.Invalid })

    private suspend fun begin(at: Long) {
        val person = me ?: return
        try {
            val made = withContext(Dispatchers.IO + NonCancellable) {
                core.migraineStart(person, at, here(), false).also { Reminders.plan(getApplication(), core) }
            }
            key = made
            SyncWorker.soon(getApplication())
            failure = null
            // The widget shows the start as saved, also after an earlier tap of it failed.
            Attacks.failedStart = null
            look(at) { open(key, at, begin = true) }
        } catch (e: CoreException) {
            failure = failureOf(e, at) { viewModelScope.launch { lock.withLock { begin(at) } } }
        }
    }

    /** "Attack starts", from the page that says that none runs. */
    fun start() {
        val at = System.currentTimeMillis()
        viewModelScope.launch { lock.withLock { begin(at); step = Step.Main } }
    }

    private fun text(id: Int, vararg with: Any): String = getApplication<Application>().getString(id, *with)

    private fun cancel() {
        val k = attack?.key ?: return
        save(System.currentTimeMillis(), then = { closing = true }) { it.migraineCancel(k); null }
    }

    fun take(medicine: MigraineMedicineInfo?) {
        val k = attack?.key ?: return
        val at = System.currentTimeMillis()
        val what = if (medicine == null || hidden) text(R.string.health_quiet_taken_plain) else text(R.string.health_quiet_taken, medicine.name)
        save(at, Step.Main, what = what) { core ->
            val dose = core.migraineTake(k, medicine?.id.orEmpty(), at, here())
            val back: () -> Unit = { save(System.currentTimeMillis()) { it.migraineUntake(k, dose); null } }
            back
        }
    }

    private fun note(draft: AttackDraft, back: AttackDraft? = null) {
        val k = attack?.key ?: return
        save(System.currentTimeMillis(), what = text(R.string.health_quiet_start_earlier)) { core ->
            core.migraineNote(k, draft)
            back?.let { earlier -> { note(earlier) } }
        }
    }

    fun pain(value: Pain) = note(blank().copy(pain = value))
    fun side(value: Side) = note(blank().copy(side = value))
    fun aura(value: Said) = note(blank().copy(aura = value))
    fun nausea(value: Said) = note(blank().copy(nausea = value))
    fun light(value: Said) = note(blank().copy(light = value))
    fun sound(value: Said) = note(blank().copy(sound = value))

    fun startedAt(ms: Long) {
        val was = attack?.attack?.start ?: return
        note(blank().copy(start = ms), blank().copy(start = was))
        step = Step.Main
    }

    fun effect(value: Effect) {
        val k = attack?.key ?: return
        val at = System.currentTimeMillis()
        val word = text(
            when (value) {
                Effect.FREE -> R.string.health_quiet_free
                Effect.BETTER -> R.string.health_quiet_better
                else -> R.string.health_quiet_worse
            },
        )
        // What is asked is answered for every dose that was due; a wrong tap is taken back, and the question is due again.
        save(at, what = text(R.string.health_quiet_answered, word), then = { attack = attack?.copy(asksEffect = false) }) { core ->
            core.migraineEffect(k, value, at)
            val back: () -> Unit = { save(System.currentTimeMillis()) { it.migraineEffect(k, Effect.NOT_SAID, System.currentTimeMillis()); null } }
            back
        }
    }

    fun still() {
        val k = attack?.key ?: return
        val at = System.currentTimeMillis()
        save(at) { it.migraineStill(k, at); null }
    }

    /** The old attack has no end that is known, and this one begins now. */
    fun another() {
        val old = attack ?: return
        val at = System.currentTimeMillis()
        save(at, Step.Main) { core ->
            key = core.migraineStart(old.person, at, here(), true)
            null
        }
    }

    fun over(at: Long) {
        val k = attack?.key ?: return
        val said = System.currentTimeMillis()
        endedAt = at
        save(said, Step.Ended) { it.migraineEnd(k, at); null }
    }

    fun goesOn() {
        val k = attack?.key ?: return
        endedAt = null
        save(System.currentTimeMillis(), Step.Main) { it.migraineResume(k); null }
    }

    fun dismiss() {
        undo = null
    }

    /** A refusal was read. */
    fun dismissFailure() {
        failure = null
    }

    fun undoNow() {
        val back = undo ?: return
        undo = null
        back.undo()
    }

    private companion object {
        /** Lives as long as the process: what was tapped is saved even when the screen is already gone. */
        val writes = CoroutineScope(SupervisorJob() + Dispatchers.Main.immediate)
    }

    private fun blank() = AttackDraft("", null, null, null, null, null, null, null, null, null, null, null, null, null)
}

// --- time ----------------------------------------------------------------------------------------

private fun clock(at: Long): String = momentOf(at).toLocalTime().format(DateTimeFormatter.ofLocalizedTime(FormatStyle.SHORT))

/** The time, and the day before it when that is not today. */
@Composable
private fun stamp(at: Long): String {
    val day = momentOf(at).toLocalDate()
    return if (day == LocalDate.now()) clock(at) else "${dayText(day.toString())}, ${clock(at)}"
}

/** `Seit 14:10`; of another day, `Seit gestern, 22:40`. */
@Composable
internal fun sinceText(at: Long): String {
    val day = momentOf(at).toLocalDate()
    if (day == LocalDate.now()) return stringResource(R.string.health_quiet_since, clock(at))
    // In the middle of a sentence "yesterday" is not capitalised, a weekday's name is.
    val word = if (day == LocalDate.now().minusDays(1)) stringResource(R.string.calendar_yesterday).lowercase() else dayText(day.toString())
    return stringResource(R.string.health_quiet_since_day, word, clock(at))
}

/** `Vorbei um 22:40`; of another day, `Vorbei: gestern, 22:40`. */
@Composable
private fun endedText(at: Long): String {
    val day = momentOf(at).toLocalDate()
    if (day == LocalDate.now()) return stringResource(R.string.health_quiet_ended_at, clock(at))
    val word = if (day == LocalDate.now().minusDays(1)) stringResource(R.string.calendar_yesterday).lowercase() else dayText(day.toString())
    return stringResource(R.string.health_quiet_ended_at_day, word, clock(at))
}

private const val QUARTER = 15 * 60_000L
private const val HOUR = 60 * 60_000L
private const val DAY = 24 * HOUR

// --- parts ---------------------------------------------------------------------------------------

internal enum class Weight { Main, Plain, Outline }

/** A button that cannot be missed: at least 88 dp high, a tick and a frame (not only a colour) when it is the answer. */
@Composable
internal fun Big(
    text: String,
    onClick: () -> Unit,
    modifier: Modifier = Modifier,
    weight: Weight = Weight.Plain,
    /** `null`: not one of several answers; otherwise whether it is the one that was said. */
    chosen: Boolean? = null,
    /** Three side by side: less room around the word. */
    tight: Boolean = false,
    /** What a screen reader says when the word alone would not say what it answers. */
    description: String? = null,
) {
    val tones = Look.tones
    val shape = RoundedCornerShape(Radius.card + 6.dp)
    val picked = chosen == true
    val ground = when {
        picked -> tones.soft
        weight == Weight.Main -> tones.accent
        weight == Weight.Plain -> tones.raised
        else -> Color.Transparent
    }
    val ink = when {
        picked -> tones.onSoft
        weight == Weight.Main -> tones.onAccent
        else -> tones.ink
    }
    val frame = when {
        picked -> BorderStroke(3.dp, tones.accent)
        weight == Weight.Outline -> BorderStroke(2.dp, tones.inkSoft)
        weight == Weight.Plain -> BorderStroke(1.dp, tones.line)
        else -> null
    }
    Row(
        modifier
            .fillMaxWidth()
            .heightIn(min = 88.dp)
            .clip(shape)
            .background(ground)
            .then(if (frame != null) Modifier.border(frame, shape) else Modifier)
            .semantics {
                if (chosen != null) selected = chosen
                if (description != null) contentDescription = description
            }
            .clickable(interactionSource = remember { MutableInteractionSource() }, indication = null, role = Role.Button, onClick = onClick)
            .padding(horizontal = if (tight) 6.dp else 20.dp, vertical = 16.dp),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.Center,
    ) {
        if (picked) {
            Icon(Icons.Filled.Check, contentDescription = null, tint = ink, modifier = Modifier.size(28.dp))
            Spacer(Modifier.size(Space.s))
        }
        Text(text, style = if (tight) MaterialTheme.typography.titleLarge else MaterialTheme.typography.headlineSmall, color = ink, textAlign = TextAlign.Center)
    }
}

/** A small line to tap, still at least 56 dp high. */
@Composable
private fun Line(text: String, onClick: () -> Unit, modifier: Modifier = Modifier, at: Alignment = Alignment.Center) {
    Box(
        modifier
            .heightIn(min = 56.dp)
            .clickable(interactionSource = remember { MutableInteractionSource() }, indication = null, role = Role.Button, onClick = onClick)
            .padding(horizontal = Space.m),
        contentAlignment = at,
    ) { Text(text, style = MaterialTheme.typography.titleMedium, color = Look.tones.inkSoft) }
}

@Composable
private fun Heading(text: String, modifier: Modifier = Modifier) =
    Text(text, style = MaterialTheme.typography.headlineMedium, color = Look.tones.ink, modifier = modifier.semantics { heading() })

/** The room of a page: what is done on top, what ends it at the foot, whatever the size of the type. */
@Composable
private fun Frame(top: @Composable () -> Unit, foot: @Composable () -> Unit) {
    BoxWithConstraints(Modifier.fillMaxSize().windowInsetsPadding(WindowInsets.safeDrawing)) {
        Column(
            Modifier
                .align(Alignment.TopCenter)
                .widthIn(max = 560.dp)
                .verticalScroll(rememberScrollState())
                .heightIn(min = maxHeight)
                .padding(horizontal = Space.page, vertical = Space.xl),
            verticalArrangement = Arrangement.SpaceBetween,
        ) {
            Column(verticalArrangement = Arrangement.spacedBy(Space.l)) { top() }
            Column(Modifier.padding(top = Space.xxl * 2), verticalArrangement = Arrangement.spacedBy(Space.s)) { foot() }
        }
    }
}

/** What the last save was, to take back: a bar, not a message that goes away by itself. */
@Composable
private fun UndoLine(undo: Undo, onUndo: () -> Unit) {
    Row(
        Modifier
            .fillMaxWidth()
            .background(Look.tones.surface, RoundedCornerShape(Radius.card))
            .border(1.dp, Look.tones.line, RoundedCornerShape(Radius.card))
            .semantics { liveRegion = LiveRegionMode.Polite }
            .padding(start = Space.l),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Text(
            // The words of a start by mistake are read when drawn, so that they follow the language of the screen.
            if (undo.mistake) stringResource(R.string.health_quiet_by_mistake, clock(undo.at)) else stringResource(R.string.health_quiet_last_dose, undo.what, clock(undo.at)),
            style = MaterialTheme.typography.titleMedium,
            color = Look.tones.ink,
            modifier = Modifier.weight(1f).padding(vertical = Space.m),
        )
        Box(
            Modifier
                .padding(Space.s)
                .heightIn(min = 64.dp)
                .border(2.dp, Look.tones.inkSoft, RoundedCornerShape(Radius.card))
                .clickable(interactionSource = remember { MutableInteractionSource() }, indication = null, role = Role.Button, onClick = onUndo)
                .padding(horizontal = Space.l),
            contentAlignment = Alignment.Center,
        ) { Text(stringResource(R.string.shell_undo), style = MaterialTheme.typography.titleMedium, color = Look.tones.ink) }
    }
}

/** A save that did not work. It says so, since when, and offers the same again. */
@Composable
private fun Failed(failure: Failure, onRefused: () -> Unit = {}) {
    Column(
        Modifier
            .fillMaxWidth()
            .background(Look.tones.surface, RoundedCornerShape(Radius.card))
            .border(3.dp, Look.tones.accent, RoundedCornerShape(Radius.card))
            .semantics { liveRegion = LiveRegionMode.Assertive }
            .padding(Space.l),
        verticalArrangement = Arrangement.spacedBy(Space.m),
    ) {
        Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(Space.s)) {
            Icon(Icons.Filled.Warning, contentDescription = null, tint = Look.tones.accent, modifier = Modifier.size(32.dp))
            Text(stringResource(R.string.health_quiet_not_noted), style = MaterialTheme.typography.headlineSmall, color = Look.tones.ink)
        }
        val again = failure.again
        if (again != null) {
            Text(stringResource(R.string.health_quiet_not_noted_at, clock(failure.at)), style = MaterialTheme.typography.titleMedium, color = Look.tones.inkSoft)
            Big(stringResource(R.string.health_quiet_again), again, weight = Weight.Main)
        } else {
            // The same tap would be refused again: say so, and let the screen show what is true.
            Text(stringResource(R.string.health_quiet_refused), style = MaterialTheme.typography.titleMedium, color = Look.tones.ink)
            Big(stringResource(R.string.health_quiet_refused_ok), onRefused, weight = Weight.Main)
        }
    }
}

// --- the screen ----------------------------------------------------------------------------------

/** The quiet screen: every page of it, drawn from what the core said. */
@Composable
internal fun QuietScreen(model: QuietModel, onClose: () -> Unit) {
    QuietTheme {
        Box(Modifier.fillMaxSize().background(Look.tones.wash)) {
            // After the end, back leaves: the page before it would show an attack that is over as running.
            BackHandler(enabled = model.step != Step.Main && model.step != Step.Ended) {
                model.step = if (model.step == Step.EndTime && model.attack?.attack?.state != AttackState.UNSURE) Step.End else Step.Main
            }
            val attack = model.attack
            when {
                !model.loaded -> Unit
                model.closing -> LaunchedEffect(Unit) { onClose() }
                model.unreadable -> Frame(
                    top = { Failed(model.failure!!, model::dismissFailure) },
                    foot = { Big(stringResource(R.string.health_quiet_close), onClose, weight = Weight.Outline) },
                )
                model.off -> Frame(
                    top = { Heading(stringResource(R.string.health_quiet_off)) },
                    foot = { Big(stringResource(R.string.health_quiet_close), onClose, weight = Weight.Outline) },
                )
                model.step == Step.Help -> Box(Modifier.windowInsetsPadding(WindowInsets.safeDrawing)) { HelpAtOnce(onBack = { model.step = Step.Main }, large = true) }
                model.step == Step.Who -> Who(model, onClose)
                attack == null -> Idle(model, onClose)
                else -> when (model.step) {
                    Step.Main -> if (attack.attack.state == AttackState.UNSURE) Unsure(model, attack, onClose) else Main(model, attack, onClose)
                    Step.Medicine -> Medicines(model, attack)
                    Step.How -> How(model, attack)
                    Step.StartTime -> TimePage(
                        model, stringResource(R.string.health_quiet_start_when), attack.attack.start, null,
                        onDone = { model.startedAt(it) }, onBack = { model.step = Step.Main },
                    )
                    Step.End -> End(model, attack)
                    Step.EndTime -> TimePage(
                        model, stringResource(R.string.health_quiet_end_when), null, attack.attack.start,
                        onDone = { model.over(it) }, onBack = { model.step = if (attack.attack.state == AttackState.UNSURE) Step.Main else Step.End },
                    )
                    Step.Ended -> Ended(model, attack, onClose)
                    Step.Help, Step.Who -> Unit
                }
            }
        }
    }
}

/**
 * Did it help? One answer for the doses that are due. Side by side while
 * the type is of the usual size, so that "It is over" stays near the screen's
 * foot; one under the other when it is large.
 */
@Composable
private fun EffectQuestion(model: QuietModel) {
    val answers = listOf(
        Effect.FREE to R.string.health_quiet_free, Effect.BETTER to R.string.health_quiet_better, Effect.NONE to R.string.health_quiet_worse,
    )
    // The question is what is due now: its answers are what stands out.
    Column(verticalArrangement = Arrangement.spacedBy(Space.s)) {
        Heading(stringResource(R.string.health_quiet_effect))
        if (LocalDensity.current.fontScale <= 1.15f) {
            Row(horizontalArrangement = Arrangement.spacedBy(Space.s)) {
                for ((value, text) in answers) Big(stringResource(text), { model.effect(value) }, Modifier.weight(1f), weight = Weight.Main, tight = true)
            }
        } else {
            for ((value, text) in answers) Big(stringResource(text), { model.effect(value) }, weight = Weight.Main)
        }
    }
}

@Composable
private fun Header(model: QuietModel, attack: RunningAttack) {
    Column(verticalArrangement = Arrangement.spacedBy(Space.xs)) {
        Text(
            sinceText(attack.attack.start),
            style = MaterialTheme.typography.displayMedium,
            color = Look.tones.ink,
            modifier = Modifier.semantics { heading() },
        )
        model.name(attack.person)?.let {
            Text(stringResource(R.string.health_quiet_for, it), style = MaterialTheme.typography.titleLarge, color = Look.tones.inkSoft)
        }
    }
}

/** The last dose, with the medicine's name unless the phone hides names. */
@Composable
private fun LastDose(model: QuietModel, attack: RunningAttack) {
    val last = attack.attack.doses.maxByOrNull { it.at } ?: return
    val name = last.name.ifEmpty { stringResource(R.string.health_quiet_plain) }
    val dose = stringResource(R.string.health_quiet_last_dose, if (model.hidden) stringResource(R.string.health_quiet_plain) else name, clock(last.at))
    // Who gave it: with two parents, the other one may have given it a minute ago.
    val by = model.name(last.by)
    Text(
        if (by != null) stringResource(R.string.health_quiet_dose_by, dose, by) else dose,
        style = MaterialTheme.typography.titleLarge,
        color = Look.tones.inkSoft,
    )
}

@Composable
private fun Feet(model: QuietModel, onClose: () -> Unit) {
    Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.SpaceBetween, verticalAlignment = Alignment.CenterVertically) {
        Line(stringResource(R.string.health_quiet_help), { model.step = Step.Help }, Modifier.weight(1f), Alignment.CenterStart)
        Line(stringResource(R.string.health_quiet_close), onClose, at = Alignment.CenterEnd)
    }
}

@Composable
private fun Main(model: QuietModel, attack: RunningAttack, onClose: () -> Unit) {
    val first = attack.medicines.firstOrNull()
    Frame(
        top = {
            Header(model, attack)
            LastDose(model, attack)
            model.failure?.let { Failed(it, model::dismissFailure) }
            if (attack.long) {
                Card { Text(stringResource(R.string.health_quiet_long), Modifier.padding(Space.l), style = MaterialTheme.typography.titleMedium, color = Look.tones.ink) }
            }
            if (attack.asksEffect) EffectQuestion(model)
            // Only the first dose of an attack is the bright one: the screen never looks like an invitation to take more.
            Big(
                if (first != null && !model.hidden) stringResource(R.string.health_quiet_taken, first.name) else stringResource(R.string.health_quiet_taken_plain),
                { model.take(first) },
                weight = if (attack.attack.doses.isEmpty()) Weight.Main else Weight.Plain,
            )
            if (attack.medicines.isNotEmpty()) Big(stringResource(R.string.health_quiet_other), { model.step = Step.Medicine })
            if (model.hidden) Text(stringResource(R.string.health_quiet_name_later), style = MaterialTheme.typography.titleMedium, color = Look.tones.inkSoft)
            Big(stringResource(R.string.health_quiet_how), { model.step = Step.How })
            Text(stringResource(R.string.health_quiet_later), style = MaterialTheme.typography.titleMedium, color = Look.tones.inkSoft)
        },
        foot = {
            model.undo?.let { UndoLine(it, model::undoNow) }
            Big(stringResource(R.string.health_quiet_over), { model.step = Step.End }, weight = Weight.Outline)
            Feet(model, onClose)
        },
    )
}

/** Nothing is noted since the last sign: is it on? Only the person can say. */
@Composable
private fun Unsure(model: QuietModel, attack: RunningAttack, onClose: () -> Unit) {
    Frame(
        top = {
            Header(model, attack)
            model.failure?.let { Failed(it, model::dismissFailure) }
            Heading(stringResource(R.string.health_quiet_unsure))
            Big(stringResource(R.string.health_quiet_unsure_yes), model::still, weight = Weight.Main)
            Big(stringResource(R.string.health_quiet_unsure_over), { model.pick = System.currentTimeMillis(); model.step = Step.EndTime })
            Big(stringResource(R.string.health_quiet_unsure_new), model::another)
        },
        foot = { Feet(model, onClose) },
    )
}

@Composable
private fun Medicines(model: QuietModel, attack: RunningAttack) {
    Frame(
        top = {
            Heading(stringResource(R.string.health_quiet_medicine))
            model.failure?.let { Failed(it, model::dismissFailure) }
            for (medicine in attack.medicines) {
                Big(listOf(medicine.name, medicine.dose).filter { it.isNotEmpty() }.joinToString(" "), { model.take(medicine) })
            }
            Big(stringResource(R.string.health_quiet_other_unnamed), { model.take(null) })
        },
        foot = { Big(stringResource(R.string.health_quiet_back), { model.step = Step.Main }, weight = Weight.Outline) },
    )
}

/** Strength, side and what else came with it: each a tap, each saved. */
@Composable
private fun How(model: QuietModel, attack: RunningAttack) {
    val info = attack.attack
    Frame(
        top = {
            model.failure?.let { Failed(it, model::dismissFailure) }
            Heading(stringResource(R.string.health_quiet_strength))
            Options(
                listOf(Pain.NONE to R.string.health_quiet_pain_none, Pain.MILD to R.string.health_quiet_pain_mild, Pain.MODERATE to R.string.health_quiet_pain_moderate, Pain.SEVERE to R.string.health_quiet_pain_severe),
                info.pain, Pain.NOT_SAID, model::pain,
            )
            Heading(stringResource(R.string.health_quiet_side))
            Options(
                listOf(Side.LEFT to R.string.health_quiet_left, Side.RIGHT to R.string.health_quiet_right, Side.BOTH to R.string.health_quiet_both),
                info.side, Side.NOT_SAID, model::side,
            )
            Answer(R.string.health_migraine_aura, info.aura, model::aura)
            Answer(R.string.health_quiet_nausea, info.nausea, model::nausea)
            Answer(R.string.health_quiet_light, info.light, model::light)
            Answer(R.string.health_quiet_sound, info.sound, model::sound)
            Big(stringResource(R.string.health_quiet_start_earlier), { model.step = Step.StartTime })
        },
        foot = { Big(stringResource(R.string.health_quiet_back), { model.step = Step.Main }, weight = Weight.Main) },
    )
}

/**
 * One answer of several, two side by side; one under the other when the type
 * is large, so that no word is broken. Tapping the one that was said takes it
 * back to [none].
 */
@Composable
private fun <T> Options(options: List<Pair<T, Int>>, said: T, none: T, say: (T) -> Unit) {
    val stacked = LocalDensity.current.fontScale > 1.15f
    for (row in if (stacked) options.map { listOf(it) } else options.chunked(2)) {
        if (row.size == 1) {
            val (value, text) = row.single()
            Big(stringResource(text), { say(if (said == value) none else value) }, chosen = said == value)
        } else {
            Row(horizontalArrangement = Arrangement.spacedBy(Space.s)) {
                for ((value, text) in row) Big(stringResource(text), { say(if (said == value) none else value) }, Modifier.weight(1f), chosen = said == value)
            }
        }
    }
}

/** Yes or no to one thing; what was said stays marked, and tapping it again takes it back. */
@Composable
private fun Answer(text: Int, said: Said, say: (Said) -> Unit) {
    val question = stringResource(text)
    val yes = stringResource(R.string.health_quiet_yes)
    val no = stringResource(R.string.health_quiet_no)
    Column(verticalArrangement = Arrangement.spacedBy(Space.s)) {
        Text(question, style = MaterialTheme.typography.titleLarge, color = Look.tones.ink)
        Row(horizontalArrangement = Arrangement.spacedBy(Space.s)) {
            // Moving by touch or by control, "Yes" alone would not say what it is the answer to.
            Big(yes, { say(if (said == Said.YES) Said.NOT_SAID else Said.YES) }, Modifier.weight(1f), chosen = said == Said.YES, description = stringResource(R.string.health_quiet_answer_for, question, yes))
            Big(no, { say(if (said == Said.NO) Said.NOT_SAID else Said.NO) }, Modifier.weight(1f), chosen = said == Said.NO, description = stringResource(R.string.health_quiet_answer_for, question, no))
        }
    }
}

/** How it ends. "Now" is missing when nothing was noted for hours: it would be a guess. */
@Composable
private fun End(model: QuietModel, attack: RunningAttack) {
    Frame(
        top = {
            Heading(stringResource(R.string.health_quiet_end_when))
            model.failure?.let { Failed(it, model::dismissFailure) }
            if (!attack.endNeedsTime) Big(stringResource(R.string.health_quiet_over_now), { model.over(System.currentTimeMillis()) }, weight = Weight.Main)
            Big(stringResource(R.string.health_quiet_over_earlier), { model.pick = System.currentTimeMillis(); model.step = Step.EndTime })
            // With no sign for hours, "now" would be a guess: the time is asked for here as well.
            Big(stringResource(R.string.health_quiet_over_waking), { if (attack.endNeedsTime) { model.pick = System.currentTimeMillis(); model.step = Step.EndTime } else model.over(System.currentTimeMillis()) })
        },
        foot = { Big(stringResource(R.string.health_quiet_back), { model.step = Step.Main }, weight = Weight.Outline) },
    )
}

/** A time to set with big steps, so that nothing has to be typed. */
@Composable
private fun TimePage(
    model: QuietModel,
    title: String,
    /** The time to begin with and move; `null`: now. */
    from: Long?,
    /** Not before this. */
    after: Long?,
    onDone: (Long) -> Unit,
    onBack: () -> Unit,
) {
    val now = System.currentTimeMillis()
    var pick by remember(from) { mutableLongStateOf(from ?: model.pick.takeIf { it > 0 } ?: now) }
    fun move(by: Long) {
        pick = (pick + by).coerceAtMost(now).coerceAtLeast((after ?: Long.MIN_VALUE / 2) + 60_000)
    }
    Frame(
        top = {
            Heading(title)
            model.failure?.let { Failed(it, model::dismissFailure) }
            Text(
                stamp(pick),
                style = MaterialTheme.typography.displayMedium,
                color = Look.tones.ink,
                modifier = Modifier.fillMaxWidth().semantics { liveRegion = LiveRegionMode.Polite },
                textAlign = TextAlign.Center,
            )
            Row(horizontalArrangement = Arrangement.spacedBy(Space.s)) {
                Big(stringResource(R.string.health_quiet_hour_earlier), { move(-HOUR) }, Modifier.weight(1f))
                Big(stringResource(R.string.health_quiet_quarter_earlier), { move(-QUARTER) }, Modifier.weight(1f))
            }
            Row(horizontalArrangement = Arrangement.spacedBy(Space.s)) {
                Big(stringResource(R.string.health_quiet_quarter_later), { move(QUARTER) }, Modifier.weight(1f))
                Big(stringResource(R.string.health_quiet_hour_later), { move(HOUR) }, Modifier.weight(1f))
            }
            // An attack that was forgotten for days: an hour at a time would take dozens of taps.
            Row(horizontalArrangement = Arrangement.spacedBy(Space.s)) {
                Big(stringResource(R.string.health_quiet_day_earlier), { move(-DAY) }, Modifier.weight(1f))
                Big(stringResource(R.string.health_quiet_day_later), { move(DAY) }, Modifier.weight(1f))
            }
        },
        foot = {
            Big(stringResource(R.string.health_quiet_right_time), { onDone(pick) }, weight = Weight.Main)
            Big(stringResource(R.string.health_quiet_back), onBack, weight = Weight.Outline)
        },
    )
}

/** After the end: when it was over, and the question whether the medicine helped, if it is still open. */
@Composable
private fun Ended(model: QuietModel, attack: RunningAttack, onClose: () -> Unit) {
    Frame(
        top = {
            Text(
                endedText(model.endedAt ?: attack.attack.end ?: attack.attack.start),
                style = MaterialTheme.typography.displaySmall,
                color = Look.tones.ink,
                modifier = Modifier.semantics { heading() },
            )
            model.failure?.let { Failed(it, model::dismissFailure) }
            if (attack.asksEffect) EffectQuestion(model)
            Big(stringResource(R.string.health_quiet_close), onClose, weight = Weight.Main)
        },
        foot = {
            model.undo?.let { UndoLine(it, model::undoNow) }
            Big(stringResource(R.string.health_quiet_goes_on), model::goesOn, weight = Weight.Outline)
        },
    )
}

/** More than one attack runs, the person's own and a child's: which one? */
@Composable
private fun Who(model: QuietModel, onClose: () -> Unit) {
    Frame(
        top = {
            Heading(stringResource(R.string.health_quiet_who))
            model.failure?.let { Failed(it, model::dismissFailure) }
            for (one in model.running) {
                val name = model.name(one.person)
                val since = sinceText(one.attack.start)
                Big(if (name != null) "$name: $since" else since, { model.choose(one) })
            }
            if (model.canStart) Big(stringResource(R.string.health_quiet_start), model::start, weight = Weight.Main)
        },
        foot = { Big(stringResource(R.string.health_quiet_close), onClose, weight = Weight.Outline) },
    )
}

/** No attack runs (it was ended on another phone, or none ever began here). Beginning one is at the top, closing at the foot. */
@Composable
private fun Idle(model: QuietModel, onClose: () -> Unit) {
    Frame(
        top = {
            Heading(stringResource(R.string.health_quiet_idle))
            model.failure?.let { Failed(it, model::dismissFailure) }
            Big(stringResource(R.string.health_quiet_start), model::start, weight = Weight.Main)
        },
        foot = {
            Feet(model, onClose)
        },
    )
}

// --- when to get help ----------------------------------------------------------------------------

/**
 * The page about when to get help at once. It names the emergency numbers of
 * Germany and the UK and does not guess the country from the language; it
 * does not dial. It stands on the quiet screen and on the Migraine page; with
 * [onBack] it ends with a button that goes back, [large] for the quiet
 * screen's size of a button.
 */
@Composable
fun HelpAtOnce(onBack: (() -> Unit)? = null, large: Boolean = false) {
    val signs = listOf(
        R.string.health_quiet_help_1, R.string.health_quiet_help_2, R.string.health_quiet_help_3,
        R.string.health_quiet_help_4, R.string.health_quiet_help_5, R.string.health_quiet_help_6,
    ).map { stringResource(it) }
    Page(stringResource(R.string.health_quiet_help)) {
        item(key = "lead") {
            Text(
                stringResource(R.string.health_quiet_help_lead),
                style = MaterialTheme.typography.titleLarge,
                color = Look.tones.ink,
                modifier = Modifier.padding(bottom = Space.m),
            )
        }
        group(signs, key = { it }) { sign, shape -> ListRow(sign, shape = shape, whole = true) }
        item(key = "doubt") {
            Text(
                stringResource(R.string.health_quiet_help_doubt),
                style = MaterialTheme.typography.titleLarge,
                color = Look.tones.ink,
                modifier = Modifier.fillMaxWidth().padding(vertical = Space.l),
            )
        }
        item(key = "urgent") {
            Card { Text(stringResource(R.string.health_quiet_help_urgent), Modifier.padding(Space.l), style = MaterialTheme.typography.bodyLarge, color = Look.tones.ink) }
        }
        item(key = "unreviewed") {
            Text(
                stringResource(R.string.health_unreviewed), style = MaterialTheme.typography.bodyMedium, color = Look.tones.inkSoft,
                modifier = Modifier.fillMaxWidth().padding(top = Space.m, start = Space.xs, end = Space.xs),
            )
        }
        if (onBack != null) {
            item(key = "back") {
                Box(Modifier.padding(top = Space.xl)) {
                    if (large) Big(stringResource(R.string.health_quiet_back), onBack, weight = Weight.Main)
                    else MainButton(stringResource(R.string.health_quiet_back), onBack)
                }
            }
        }
    }
}
