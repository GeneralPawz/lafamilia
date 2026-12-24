package io.generalpawz.lafamilia.core

import java.nio.file.Files
import kotlinx.coroutines.runBlocking
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertThrows
import org.junit.Assert.assertTrue
import org.junit.Test

/**
 * The bindings on this machine's JVM, against the core built for this
 * machine. What the core does is tested in Rust; these tests are about the
 * crossing: records, errors, `suspend` calls and the two interfaces that
 * Kotlin implements for the core.
 */
class BindingsTest {
    private val server = "https://family.example.org"

    /** A server that exists only as its answers. */
    private class Answers(private val byUrl: Map<String, String>) : Transport {
        val asked = mutableListOf<String>()

        override suspend fun send(request: HttpRequest): HttpResponse {
            asked += "${request.method} ${request.url}"
            val body = byUrl[request.url] ?: throw TransportException.Failed("unplugged")
            return HttpResponse(200u, listOf(HttpHeader("content-type", "application/json")), body.toByteArray())
        }
    }

    private class Secrets : SecureStore {
        val values = mutableMapOf<String, String>()

        override fun get(key: String): String? = values[key]

        override fun set(key: String, value: String) {
            values[key] = value
        }

        override fun remove(key: String) {
            values.remove(key)
        }
    }

    private fun open(
        transport: Transport,
        secrets: SecureStore = Secrets(),
        plainHttp: PlainHttp = PlainHttp.NEVER,
    ): Core {
        val dir = Files.createTempDirectory("lafamilia-bindings")
        dir.toFile().deleteOnExit()
        return Core.open(
            CoreConfig(
                dbPath = dir.resolve("app.db").toString(),
                clientId = "lafamilia-android",
                redirectUri = "io.generalpawz.lafamilia.dev:/oauth",
                filesDir = dir.resolve("photos").toString(),
                appVersion = "test",
                plainHttp = plainHttp,
            ),
            transport,
            secrets,
        )
    }

    @Test
    fun aNewCoreHasNoServer() {
        val core = open(Answers(emptyMap()))
        assertEquals(Status.NoServer, core.status())
        assertThrows(CoreException.NoServer::class.java) { core.beginSignIn(null) }
    }

    @Test
    fun aFailureOfTheTransportReachesKotlinAsTheCoresError() {
        val transport = Answers(emptyMap())
        val core = open(transport)
        val error = assertThrows(CoreException.Offline::class.java) { runBlocking { core.connect("family.example.org") } }
        assertEquals("unplugged", error.reason)
        assertEquals(listOf("GET $server/.well-known/oauth-authorization-server"), transport.asked)
        assertThrows(CoreException.Insecure::class.java) { runBlocking { core.connect("http://family.example.org") } }
    }

    @Test
    fun plainHttpReachesOnlyThisMachineWhenTheAppAllowsIt() {
        val transport = Answers(emptyMap())
        val core = open(transport, plainHttp = PlainHttp.LOOPBACK)
        assertThrows(CoreException.Insecure::class.java) { runBlocking { core.connect("http://192.168.1.2:8787") } }
        assertThrows(CoreException.Offline::class.java) { runBlocking { core.connect("http://127.0.0.1:8787") } }
        assertEquals(listOf("GET http://127.0.0.1:8787/.well-known/oauth-authorization-server"), transport.asked)
        assertThrows(CoreException.Insecure::class.java) {
            runBlocking { open(Answers(emptyMap())).connect("http://127.0.0.1:8787") }
        }
    }

    @Test
    fun connectingAndBeginningASignInCrossBothWays() {
        val transport = Answers(
            mapOf(
                "$server/.well-known/oauth-authorization-server" to """
                    {"issuer":"$server",
                     "authorization_endpoint":"$server/v1/auth/app/authorize",
                     "token_endpoint":"$server/v1/auth/app/token",
                     "revocation_endpoint":"$server/v1/auth/app/revoke",
                     "response_types_supported":["code"],
                     "grant_types_supported":["authorization_code","refresh_token"],
                     "code_challenge_methods_supported":["S256"],
                     "token_endpoint_auth_methods_supported":["none"],
                     "authorization_response_iss_parameter_supported":true}
                """.trimIndent(),
                "$server/v1/meta" to """{"name":"The Hoppers","version":"0.1.0","api":1}""",
                "$server/v1/auth/providers" to """{"providers":[{"id":"home","name":"Home"}]}""",
            ),
        )
        val secrets = Secrets()
        val core = open(transport, secrets)

        val info = runBlocking { core.connect("$server/connect") }
        assertEquals(ServerInfo(server, "The Hoppers", listOf(SignInProvider("home", "Home"))), info)
        assertEquals(Status.SignedOut(info), core.status())

        val url = core.beginSignIn("home")
        assertTrue(url, url.startsWith("$server/v1/auth/app/authorize?response_type=code&client_id=lafamilia-android"))
        assertTrue(url, url.contains("code_challenge_method=S256"))
        // The verifier of the sign-in went to Kotlin's secure store.
        assertNotNull(secrets.values["pending_verifier"])
    }
}
