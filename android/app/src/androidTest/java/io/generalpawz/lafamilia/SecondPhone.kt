package io.generalpawz.lafamilia

import io.generalpawz.lafamilia.core.Core
import io.generalpawz.lafamilia.core.CoreConfig
import io.generalpawz.lafamilia.core.PlainHttp
import io.generalpawz.lafamilia.core.SecureStore
import io.generalpawz.lafamilia.platform.OkHttpTransport
import java.io.File
import kotlinx.coroutines.runBlocking
import okhttp3.Cookie
import okhttp3.CookieJar
import okhttp3.FormBody
import okhttp3.HttpUrl
import okhttp3.HttpUrl.Companion.toHttpUrl
import okhttp3.OkHttpClient
import okhttp3.Request

/** What a phone keeps in the Keystore, kept in memory: this phone is gone when the test ends. */
private class KeysInMemory : SecureStore {
    private val values = mutableMapOf<String, String>()
    override fun get(key: String): String? = synchronized(values) { values[key] }
    override fun set(key: String, value: String) = synchronized(values) { values[key] = value; Unit }
    override fun remove(key: String) = synchronized(values) { values.remove(key); Unit }
}

/**
 * The family's other phone: another core, with a database of its own and the
 * same transport as the app's, opened in the test process. Nobody holds it, so
 * its sign-in goes the way `scripts/smoke.sh` takes it, with plain http
 * requests in place of a person at a browser.
 */
class SecondPhone(private val server: String, private val redirect: String, dir: File) {
    val core: Core = Core.open(
        CoreConfig(File(dir, "second.db").path, "lafamilia-android", redirect, File(dir, "photos").path, "test", PlainHttp.LOOPBACK),
        OkHttpTransport(),
        KeysInMemory(),
    )

    private val jar = mutableMapOf<String, MutableList<Cookie>>()
    private val browser = OkHttpClient.Builder()
        .followRedirects(false)
        .followSslRedirects(false)
        .cookieJar(object : CookieJar {
            override fun saveFromResponse(url: HttpUrl, cookies: List<Cookie>) {
                val held = jar.getOrPut(url.host) { mutableListOf() }
                for (cookie in cookies) {
                    held.removeAll { it.name == cookie.name && it.path == cookie.path }
                    held.add(cookie)
                }
            }

            override fun loadForRequest(url: HttpUrl): List<Cookie> = jar[url.host].orEmpty().filter { it.matches(url) }
        })
        .build()

    /** Signs [login] in at Dex, with the server's own provider "dex", and the core finishes the sign-in. */
    fun signIn(login: String) = runBlocking {
        core.connect(server)
        core.finishSignIn(approve(core.beginSignIn("dex"), login))
    }

    private class Answer(val location: String?, val body: String)

    private fun send(url: String, form: Map<String, String>?, origin: String?): Answer {
        val request = Request.Builder().url(url)
        if (form != null) request.post(FormBody.Builder().apply { form.forEach { (name, value) -> add(name, value) } }.build())
        if (origin != null) request.header("Origin", origin)
        browser.newCall(request.build()).execute().use { return Answer(it.header("Location"), it.body.string()) }
    }

    /**
     * Follows the redirects a browser would, from the server's authorize
     * address to the page of Dex, to the consent page of the server, to the
     * address of the app, which is what it returns.
     */
    private fun approve(start: String, login: String): String {
        var url = start
        var form: Map<String, String>? = null
        var origin: String? = null
        repeat(20) {
            val answer = send(url, form, origin)
            form = null
            origin = null
            val location = answer.location
            if (location != null) {
                url = url.toHttpUrl().resolve(location)?.toString() ?: return location
                return@repeat
            }
            val token = Regex("name=\"token\" value=\"([^\"]*)\"").find(answer.body)?.groupValues?.get(1)
            when {
                "/dex/auth/local/login" in url -> form = mapOf("login" to login, "password" to "password")
                token != null -> {
                    origin = server.toHttpUrl().let { "${it.scheme}://${it.host}:${it.port}" }
                    form = mapOf("token" to token, "decision" to "approve")
                    url = "$server/v1/auth/app/consent"
                }
                else -> error("the sign-in of $login ended at $url")
            }
        }
        error("the sign-in of $login did not end")
    }
}
