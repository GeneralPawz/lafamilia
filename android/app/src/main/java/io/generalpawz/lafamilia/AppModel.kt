package io.generalpawz.lafamilia

import android.app.Application
import androidx.lifecycle.AndroidViewModel
import androidx.lifecycle.viewModelScope
import io.generalpawz.lafamilia.core.Core
import io.generalpawz.lafamilia.core.CoreException
import io.generalpawz.lafamilia.core.Status
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.channels.Channel
import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.receiveAsFlow
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext

/** What keeps the person waiting. */
enum class Busy { Connecting, SigningIn, Working }

/** Something the screen has to tell that the core has no word for. */
enum class Notice { NoBrowser }

data class UiState(
    /** Where the app stands; `null` until the phone's own database is read. */
    val status: Status? = null,
    val busy: Busy? = null,
    val error: CoreException? = null,
    val notice: Notice? = null,
)

/**
 * The screens' view of the core. Every decision is the core's; this class
 * only runs its calls off the main thread and holds what the screen shows.
 */
class AppModel(app: Application) : AndroidViewModel(app) {
    private val _state = MutableStateFlow(UiState())
    val state: StateFlow<UiState> = _state.asStateFlow()

    private val _browser = Channel<String>(Channel.BUFFERED)

    /** Addresses to open in the browser, each exactly once. */
    val browser: Flow<String> = _browser.receiveAsFlow()

    init {
        viewModelScope.launch {
            val status = onCore { it.status() }
            _state.update { it.copy(status = status) }
            if (status is Status.SignedIn) {
                // The phone's memory decides the first screen; the server
                // has the last word, when it can be reached.
                try {
                    onCore { it.refreshAccount() }
                } catch (_: CoreException) {
                }
                val now = onCore { it.status() }
                _state.update { it.copy(status = now) }
            }
        }
    }

    fun connect(address: String) = run(Busy.Connecting) { it.connect(address) }

    fun signIn(providerId: String?) = run(Busy.Working) { _browser.send(it.beginSignIn(providerId)) }

    /** The browser has handed the sign-in back. This is never dropped. */
    fun finishSignIn(callback: String) = run(Busy.SigningIn, always = true) { it.finishSignIn(callback) }

    fun signOut() = run(Busy.Working) { it.signOut() }

    fun forgetServer() = run(Busy.Working) { it.forgetServer() }

    fun browserMissing() = _state.update { it.copy(notice = Notice.NoBrowser) }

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
            val status = try {
                onCore { it.status() }
            } catch (e: CoreException) {
                null
            }
            _state.update { it.copy(status = status ?: it.status, busy = null, error = error) }
        }
    }

    private suspend fun <T> onCore(block: suspend (Core) -> T): T =
        withContext(Dispatchers.IO) { block(getApplication<LaFamiliaApp>().core) }
}
