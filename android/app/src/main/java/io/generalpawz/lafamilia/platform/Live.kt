package io.generalpawz.lafamilia.platform

import android.content.Context
import android.net.ConnectivityManager
import android.net.Network
import io.generalpawz.lafamilia.core.Core
import io.generalpawz.lafamilia.core.CoreException
import io.generalpawz.lafamilia.core.HttpRequest
import java.io.IOException
import java.util.concurrent.TimeUnit
import kotlin.coroutines.resume
import kotlin.coroutines.resumeWithException
import kotlin.random.Random
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.async
import kotlinx.coroutines.channels.Channel
import kotlinx.coroutines.coroutineScope
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.flow.buffer
import kotlinx.coroutines.flow.channelFlow
import kotlinx.coroutines.isActive
import kotlinx.coroutines.suspendCancellableCoroutine
import kotlinx.coroutines.withTimeoutOrNull
import okhttp3.Call
import okhttp3.Callback
import okhttp3.OkHttpClient
import okhttp3.Request
import okhttp3.Response

/**
 * Keeps the server's stream of "something changed" events open while somebody
 * collects [changes]. The events carry nothing the app needs: every one of them
 * means "sync now". The core builds the request; this class only opens it,
 * reads it, and opens it again when it ends, with back-off.
 */
class Live(
    context: Context,
    private val client: OkHttpClient = OkHttpClient.Builder()
        .followRedirects(false)
        .followSslRedirects(false)
        .connectTimeout(10, TimeUnit.SECONDS)
        // The server says something (at least a comment) every 25 seconds; a
        // minute without a byte means the connection is dead.
        .readTimeout(SILENCE_SECONDS, TimeUnit.SECONDS)
        .writeTimeout(10, TimeUnit.SECONDS)
        .callTimeout(0, TimeUnit.SECONDS)
        .build(),
) {
    private val connectivity = context.applicationContext.getSystemService(ConnectivityManager::class.java)

    /**
     * A signal for each moment the app should sync: an event of the server, and
     * once more after every reconnect, for what was missed meanwhile. Signals
     * pile up into one while the collector is busy. The stream is open as long
     * as the flow is collected; cancelling the collector closes it. The flow
     * ends by itself when nobody is signed in any more.
     */
    fun changes(core: Core): Flow<Unit> = channelFlow {
        val networkBack = Channel<Unit>(Channel.CONFLATED)
        val callback = object : ConnectivityManager.NetworkCallback() {
            override fun onAvailable(network: Network) {
                networkBack.trySend(Unit)
            }
        }
        val watching = try {
            connectivity.registerDefaultNetworkCallback(callback)
            true
        } catch (_: RuntimeException) {
            // Without the callback the back-off alone decides, up to a minute.
            false
        }
        networkBack.tryReceive() // the network that is there now is no news
        try {
            var failures = 0
            var connectedBefore = false
            while (isActive) {
                val started = System.nanoTime()
                val request = try {
                    core.liveRequest()
                } catch (_: CoreException.SignInRequired) {
                    return@channelFlow
                } catch (_: CoreException.NoServer) {
                    return@channelFlow
                } catch (_: CoreException) {
                    null
                }
                if (request != null) {
                    val greeted = listen(request) { trySend(Unit) }
                    if (greeted) {
                        if (connectedBefore) trySend(Unit)
                        connectedBefore = true
                    }
                }
                // A stream that lived a while was healthy: start the back-off over.
                val lived = System.nanoTime() - started
                failures = if (lived >= HEALTHY_NANOS) 0 else failures + 1
                // Wait, but not for long when the network comes back.
                withTimeoutOrNull(backOff(failures)) { networkBack.receive() }
            }
        } finally {
            if (watching) connectivity.unregisterNetworkCallback(callback)
            networkBack.cancel()
        }
    }.buffer(Channel.CONFLATED)

    /**
     * Opens the stream and reads it until it ends or fails. Returns whether the
     * server greeted us; [onEvent] is called for each event but the greeting.
     */
    private suspend fun listen(request: HttpRequest, onEvent: () -> Unit): Boolean {
        val call = try {
            client.newCall(request.toOkHttp())
        } catch (_: IllegalArgumentException) {
            return false
        }
        val response = try {
            call.open()
        } catch (e: IOException) {
            return false
        }
        return coroutineScope {
            // Reading blocks a thread; cancelling the collector closes the call,
            // which ends the read.
            val reader = async(Dispatchers.IO) {
                response.use { read(it, onEvent) }
            }
            try {
                reader.await()
            } catch (e: CancellationException) {
                call.cancel()
                throw e
            }
        }
    }

    private fun read(response: Response, onEvent: () -> Unit): Boolean {
        if (response.code == 401) {
            // The token is not good any more; syncing renews it or ends the sign-in.
            onEvent()
            return false
        }
        if (response.code != 200) return false
        var greeted = false
        try {
            val source = response.body.source()
            var name = ""
            while (true) {
                val line = source.readUtf8Line() ?: break
                when {
                    line.isEmpty() -> {
                        when (name) {
                            "" -> {}
                            "hello" -> greeted = true
                            else -> onEvent()
                        }
                        name = ""
                    }
                    line.startsWith("event:") -> name = line.removePrefix("event:").trim()
                    // Comments and data say nothing the app needs.
                }
            }
        } catch (_: IOException) {
            // Cut off, silent for too long, or closed by cancelling: the caller decides what next.
        }
        return greeted
    }

    private fun HttpRequest.toOkHttp(): Request {
        val builder = Request.Builder().url(url)
        for (header in headers) builder.header(header.name, header.value)
        return builder.method(method, null).build()
    }

    private suspend fun Call.open(): Response = suspendCancellableCoroutine { continuation ->
        continuation.invokeOnCancellation { cancel() }
        enqueue(object : Callback {
            override fun onFailure(call: Call, e: IOException) {
                continuation.resumeWithException(e)
            }

            override fun onResponse(call: Call, response: Response) {
                if (continuation.isActive) continuation.resume(response) else response.close()
            }
        })
    }

    private companion object {
        const val SILENCE_SECONDS = 60L
        /** A stream that stayed open this long counts as having worked. */
        const val HEALTHY_NANOS = 20_000_000_000L
        const val FIRST_MILLIS = 1_000L
        const val LAST_MILLIS = 60_000L

        /** 1 s, 2 s, 4 s … up to 60 s, each between half and all of it so that phones do not come back together. */
        fun backOff(failures: Int): Long {
            val step = FIRST_MILLIS shl (failures - 1).coerceIn(0, 6)
            val capped = step.coerceAtMost(LAST_MILLIS)
            return capped / 2 + Random.nextLong(capped / 2 + 1)
        }
    }
}
