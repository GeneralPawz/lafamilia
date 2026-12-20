package io.generalpawz.lafamilia.platform

import io.generalpawz.lafamilia.core.HttpHeader
import io.generalpawz.lafamilia.core.HttpRequest
import io.generalpawz.lafamilia.core.HttpResponse
import io.generalpawz.lafamilia.core.Transport
import io.generalpawz.lafamilia.core.TransportException
import java.io.IOException
import java.util.concurrent.TimeUnit
import kotlin.coroutines.resume
import kotlin.coroutines.resumeWithException
import kotlinx.coroutines.suspendCancellableCoroutine
import okhttp3.Call
import okhttp3.Callback
import okhttp3.OkHttpClient
import okhttp3.Request
import okhttp3.RequestBody.Companion.toRequestBody
import okhttp3.Response

/** How the core's requests leave the phone. */
class OkHttpTransport(
    private val client: OkHttpClient = OkHttpClient.Builder()
        // The core decides where requests go; a redirect is an answer like
        // any other.
        .followRedirects(false)
        .followSslRedirects(false)
        .connectTimeout(10, TimeUnit.SECONDS)
        .readTimeout(20, TimeUnit.SECONDS)
        .writeTimeout(20, TimeUnit.SECONDS)
        .callTimeout(40, TimeUnit.SECONDS)
        .build(),
) : Transport {
    override suspend fun send(request: HttpRequest): HttpResponse =
        suspendCancellableCoroutine { continuation ->
            val call = try {
                client.newCall(request.toOkHttp())
            } catch (e: IllegalArgumentException) {
                continuation.resumeWithException(failed(e))
                return@suspendCancellableCoroutine
            }
            continuation.invokeOnCancellation { call.cancel() }
            call.enqueue(object : Callback {
                override fun onFailure(call: Call, e: IOException) {
                    continuation.resumeWithException(failed(e))
                }

                override fun onResponse(call: Call, response: Response) {
                    val answer = try {
                        response.use { it.toCore() }
                    } catch (e: IOException) {
                        continuation.resumeWithException(failed(e))
                        return
                    }
                    continuation.resume(answer)
                }
            })
        }

    private fun HttpRequest.toOkHttp(): Request {
        val builder = Request.Builder().url(url)
        for (header in headers) builder.header(header.name, header.value)
        // OkHttp wants a body for POST even when there is nothing to send.
        val content = body?.toRequestBody() ?: if (method == "POST") ByteArray(0).toRequestBody() else null
        return builder.method(method, content).build()
    }

    private fun Response.toCore(): HttpResponse {
        val source = body?.source()
        val bytes = when {
            source == null -> ByteArray(0)
            source.request(MAX_ANSWER_BYTES + 1) -> throw IOException("the answer is larger than the app accepts")
            else -> source.readByteArray()
        }
        return HttpResponse(
            status = code.toUShort(),
            headers = headers.map { (name, value) -> HttpHeader(name, value) },
            body = bytes,
        )
    }

    private fun failed(e: Exception) = TransportException.Failed(e.message ?: e.javaClass.simpleName)

    private companion object {
        /** No answer of the server's API comes near this; more is a mistake or an attack. */
        const val MAX_ANSWER_BYTES = 16L * 1024 * 1024
    }
}
