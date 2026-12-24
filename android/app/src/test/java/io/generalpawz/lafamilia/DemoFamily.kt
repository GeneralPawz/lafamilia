package io.generalpawz.lafamilia

import androidx.work.Configuration
import androidx.work.WorkManager
import io.generalpawz.lafamilia.core.Core
import io.generalpawz.lafamilia.core.CoreConfig
import io.generalpawz.lafamilia.core.PlainHttp
import io.generalpawz.lafamilia.core.HttpHeader
import io.generalpawz.lafamilia.core.HttpRequest
import io.generalpawz.lafamilia.core.HttpResponse
import io.generalpawz.lafamilia.core.SecureStore
import io.generalpawz.lafamilia.core.Transport
import io.generalpawz.lafamilia.core.TransportException
import java.io.File
import java.net.URI
import java.nio.file.Files
import java.time.LocalDate
import kotlinx.coroutines.runBlocking
import org.json.JSONArray
import org.json.JSONObject

private const val SERVER = "https://family.example.org"
private const val REDIRECT = "io.generalpawz.lafamilia.dev:/oauth"
const val SPACE = "space-home"

/** A server that knows one family and takes every edit. */
private class DemoServer(private val household: Boolean) : Transport {
    var online = true

    override suspend fun send(request: HttpRequest): HttpResponse {
        if (!online) throw TransportException.Failed("no network")
        val path = URI(request.url).path
        // Every photo has arrived already.
        if ("/blobs/" in path) return HttpResponse(200u, emptyList(), ByteArray(0))
        val answer = when (path) {
            "/.well-known/oauth-authorization-server" -> """
                {"issuer":"$SERVER","authorization_endpoint":"$SERVER/v1/auth/app/authorize",
                 "token_endpoint":"$SERVER/v1/auth/app/token","revocation_endpoint":"$SERVER/v1/auth/app/revoke",
                 "response_types_supported":["code"],"grant_types_supported":["authorization_code","refresh_token"],
                 "code_challenge_methods_supported":["S256"],"token_endpoint_auth_methods_supported":["none"],
                 "authorization_response_iss_parameter_supported":true}"""
            "/v1/meta" -> """{"name":"Familie Lovelace","version":"0.1.0","api":1}"""
            "/v1/auth/providers" -> """{"providers":[{"id":"home","name":"Familien-Login"}]}"""
            "/v1/auth/app/token" ->
                """{"access_token":"lfa_a","token_type":"Bearer","expires_in":900,"refresh_token":"lfr_r"}"""
            "/v1/me" -> """{"person_id":"ada","name":"Ada Lovelace","email":"ada@example.org","instance_admin":true}"""
            "/v1/households" -> if (household) HOUSEHOLDS else """{"households":[]}"""
            "/v1/households/h1/invitations" ->
                """{"invitations":[{"id":"i1","role":"guest","created_ms":${now()},"expires_ms":${now() + 6 * 86_400_000L},"created_by":"ada","created_by_name":"Ada Lovelace"}]}"""
            "/v1/sync" -> {
                val asked = JSONObject(String(request.body!!))
                """{"changes":[],"cursor":${asked.getLong("cursor")},"more":false}"""
            }
            else -> return HttpResponse(404u, emptyList(), """{"code":"not_found","reason":"no"}""".toByteArray())
        }
        return HttpResponse(200u, listOf(HttpHeader("content-type", "application/json")), answer.toByteArray())
    }

    private fun now() = System.currentTimeMillis()

    private companion object {
        const val HOUSEHOLDS = """{"households":[{"id":"h1","name":"Familie Lovelace","role":"admin","members":[
            {"person_id":"ada","name":"Ada Lovelace","role":"admin"},
            {"person_id":"grace","name":"Grace Hopper","role":"adult"},
            {"person_id":"alan","name":"Alan Turing","role":"teen"},
            {"person_id":"katherine","name":"Katherine Johnson","role":"child"},
            {"person_id":"emmy","name":"Emmy Noether","role":"guest"}],
            "spaces":[{"id":"$SPACE","kind":"household"},{"id":"space-ada","kind":"personal"}]}]}"""
    }
}

private class Memory : SecureStore {
    private val values = mutableMapOf<String, String>()
    override fun get(key: String): String? = values[key]
    override fun set(key: String, value: String) {
        values[key] = value
    }
    override fun remove(key: String) {
        values.remove(key)
    }
}

/** How far the family has come when a screen is drawn. */
enum class Stage { Fresh, SignedOut, NoHousehold, EmptyHome, Full }

/** A core with the demo family of `demo/family.json` in it, and no network. */
fun demoCore(stage: Stage): Core {
    val dir = Files.createTempDirectory("lafamilia-shots").toFile().apply { deleteOnExit() }
    val core = Core.open(
        CoreConfig(File(dir, "app.db").path, "lafamilia-android", REDIRECT, File(dir, "photos").path, "test", PlainHttp.NEVER),
        DemoServer(household = stage >= Stage.EmptyHome),
        Memory(),
    )
    if (stage == Stage.Fresh) return core
    runBlocking {
        core.connect(SERVER)
        if (stage == Stage.SignedOut) return@runBlocking
        val state = core.beginSignIn("home").substringAfter("state=").substringBefore("&")
        core.finishSignIn("$REDIRECT?code=c&state=$state&iss=$SERVER")
        core.sync()
    }
    if (stage == Stage.Full) fill(core)
    return core
}

private fun fill(core: Core) {
    val records = JSONArray(File(System.getProperty("lafamilia.demo")!!).readText())
    val now = System.currentTimeMillis()
    for (i in 0 until records.length()) {
        val record = records.getJSONObject(i)
        val fields = record.getJSONObject("fields")
        val all = fields.keys().asSequence().joinToString(",", "{", "}") {
            val value = fields.get(it)
            val filled = if (value is JSONObject && value.has("\$photo")) JSONObject.quote(photo(core, value.getString("\$photo"))) else json(value, now)
            "${JSONObject.quote(it)}:$filled"
        }
        core.setFields(SPACE, record.getString("id"), all)
    }
    // The edits are the server's too: nothing waits.
    runBlocking { core.sync() }
}

/** Keeps a picture of `demo/photos` as the family's own and tells its name. */
private fun photo(core: Core, name: String): String =
    core.addPhoto(SPACE, File(System.getProperty("lafamilia.demo")!!).resolveSibling("photos/$name.jpg").readBytes())

/** A value of the demo file as JSON, with its times and people filled in. */
private fun json(value: Any, now: Long): String = when {
    value is JSONObject && value.has("\$ago") -> (now - value.getLong("\$ago") * 3_600_000).toString()
    value is JSONObject && value.has("\$date") -> "\"${LocalDate.now().plusDays(value.getLong("\$date"))}\""
    value is JSONObject && value.has("\$person") -> JSONObject.quote(value.getString("\$person"))
    value is JSONArray -> (0 until value.length()).joinToString(",", "[", "]") { json(value.get(it), now) }
    value is String -> JSONObject.quote(value)
    else -> value.toString()
}

/** The app with a core that a test chose. */
class DemoApp : LaFamiliaApp() {
    override val core: Core get() = demo

    override fun onCreate() {
        super.onCreate()
        // What Android starts by itself on a phone.
        if (!WorkManager.isInitialized()) WorkManager.initialize(this, Configuration.Builder().build())
    }

    companion object {
        lateinit var demo: Core
    }
}
