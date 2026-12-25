package io.generalpawz.lafamilia

import androidx.work.Configuration
import androidx.work.WorkManager
import io.generalpawz.lafamilia.core.Core
import io.generalpawz.lafamilia.core.CoreConfig
import io.generalpawz.lafamilia.core.CycleDayDraft
import io.generalpawz.lafamilia.core.CycleSettings
import io.generalpawz.lafamilia.core.EpisodeDraft
import io.generalpawz.lafamilia.core.HttpHeader
import io.generalpawz.lafamilia.core.HttpRequest
import io.generalpawz.lafamilia.core.HttpResponse
import io.generalpawz.lafamilia.core.MedicationDraft
import io.generalpawz.lafamilia.core.OutsideDraft
import io.generalpawz.lafamilia.core.PlainHttp
import io.generalpawz.lafamilia.core.RepeatRule
import io.generalpawz.lafamilia.core.SecureStore
import io.generalpawz.lafamilia.core.SleepDraft
import io.generalpawz.lafamilia.core.StepsDraft
import io.generalpawz.lafamilia.core.SymptomDraft
import io.generalpawz.lafamilia.core.TemperatureDraft
import io.generalpawz.lafamilia.core.Transport
import io.generalpawz.lafamilia.core.TransportException
import io.generalpawz.lafamilia.core.VaccinationDraft
import io.generalpawz.lafamilia.core.VisitDraft
import io.generalpawz.lafamilia.core.WeightDraft
import io.generalpawz.lafamilia.core.WorkoutDraft
import java.io.File
import java.net.URI
import java.nio.file.Files
import java.time.LocalDate
import java.time.ZoneId
import kotlinx.coroutines.runBlocking
import org.json.JSONArray
import org.json.JSONObject

private const val SERVER = "https://family.example.org"
private const val REDIRECT = "io.generalpawz.lafamilia.dev:/oauth"
const val SPACE = "space-home"

/** The server has lost the first vault that was made, as an old backup would. */
var vaultLost = false

/** A server that knows one family and takes every edit. */
private class DemoServer(private val household: Boolean) : Transport {
    var online = true

    /** Ada's keys as she posted them, and her vaults with the people who hold a grant. */
    private var keys: JSONObject? = null
    private val vaults = mutableListOf<JSONObject>()

    private fun health(method: String, path: String, body: JSONObject?): JSONObject {
        when {
            path == "/v1/keys" && method == "POST" -> {
                keys = body
                return body!!
            }
            path == "/v1/vaults" && method == "POST" -> body!!.getJSONArray("vaults").let { made ->
                for (i in 0 until made.length()) {
                    val vault = made.getJSONObject(i)
                    vaults += JSONObject()
                        .put("id", vault.getString("id")).put("person_id", body.getString("person_id"))
                        .put("epochs", vault.getJSONArray("epochs")).put("grant", mine(vault))
                }
            }
            path.startsWith("/v1/vaults/") && method == "DELETE" -> vaults.removeAll { it.getString("id") in path }
            path.endsWith("/epochs") -> vaults.first { it.getString("id") in path }.let { vault ->
                val new = body!!.getJSONArray("epochs")
                for (i in 0 until new.length()) vault.getJSONArray("epochs").put(new.getJSONObject(i))
                vault.put("grant", mine(body))
            }
        }
        // Grace and Alan have keys of their own; nobody ever opens what is sealed to them.
        val others = JSONArray(listOf("grace" to "Bw".repeat(43), "alan" to "CQ".repeat(43)).map { (id, key) -> JSONObject().put("person_id", id).put("public_key", key) })
        return if (path.startsWith("/v1/vaults")) {
            JSONObject().put("vaults", JSONArray(if (vaultLost) vaults.drop(1) else vaults))
        } else {
            JSONObject().put("mine", keys?.let { JSONObject().put("public_key", it.getString("public_key")).put("recovery_box", it.getString("recovery_box")) } ?: JSONObject.NULL).put("members", others)
        }
    }

    /** Ada's own grant among those she posted. */
    private fun mine(posted: JSONObject): String {
        val grants = posted.getJSONArray("grants")
        return (0 until grants.length()).map(grants::getJSONObject).first { it.getString("person_id") == "ada" }.getString("sealed")
    }

    override suspend fun send(request: HttpRequest): HttpResponse {
        if (!online) throw TransportException.Failed("no network")
        val path = URI(request.url).path
        // The web outside the family: one waste calendar.
        if (request.url.startsWith("https://abfall.example.org/")) return HttpResponse(200u, listOf(HttpHeader("content-type", "text/calendar")), WASTE.toByteArray())
        // A recipe page on the web, for the share menu's address.
        if (request.url.startsWith("https://rezepte.example.org/")) return HttpResponse(200u, listOf(HttpHeader("content-type", "text/html; charset=utf-8")), RECIPE_PAGE.toByteArray())
        // Every photo has arrived already.
        if ("/blobs/" in path) return HttpResponse(200u, emptyList(), ByteArray(0))
        if (path.startsWith("/v1/keys") || path.startsWith("/v1/vaults")) {
            val body = request.body?.let { JSONObject(String(it)) }
            return HttpResponse(200u, listOf(HttpHeader("content-type", "application/json")), health(request.method, path, body).toString().toByteArray())
        }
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
            "/v1/spaces/$SPACE/feeds" -> """{"feeds":[]}"""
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
    val records = JSONArray(String(demoFile("family.json")))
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
    core.saveOutsideCalendar(SPACE, OutsideDraft("", "Müllabfuhr Erfurt", "webcal://abfall.example.org/lindenstrasse.ics", "waste", emptyList(), listOf(900u), false))
    // The edits are the server's too: nothing waits.
    runBlocking {
        core.sync()
        core.refreshOutsideCalendars(SPACE, true)
    }
}

/** Keeps a picture of `demo/photos` as the family's own and tells its name. */
private fun photo(core: Core, name: String): String =
    core.addPhoto(SPACE, demoFile("photos/$name.jpg"))

/** A recipe page as sites publish them: the recipe as JSON for search engines. */
private val RECIPE_PAGE: String = """<html><head><title>Rote Linsensuppe</title>
<script type="application/ld+json">
{"@context":"https://schema.org","@type":"Recipe","name":"Rote Linsensuppe","recipeYield":"4 Portionen","prepTime":"PT10M","totalTime":"PT30M",
 "keywords":"Suppe, Linsen","recipeIngredient":["250 g rote Linsen","2 Zwiebeln","1 l Gemüsebrühe"],
 "recipeInstructions":[{"@type":"HowToStep","text":"Zwiebeln anbraten."},{"@type":"HowToStep","text":"Linsen und Brühe dazugeben und 20 Minuten köcheln."}]}
</script></head><body></body></html>"""

/** A waste calendar as towns publish them. */
private val WASTE: String = buildString {
    append("BEGIN:VCALENDAR\r\nVERSION:2.0\r\nX-WR-CALNAME:Abfallkalender Lindenstraße\r\n")
    for ((name, first, every) in listOf(Triple("Restmüll", 1L, 14), Triple("Gelber Sack", 4L, 14), Triple("Papier", 8L, 28), Triple("Bioabfall", 1L, 7))) {
        val day = LocalDate.now().plusDays(first).toString().replace("-", "")
        append("BEGIN:VEVENT\r\nUID:$name\r\nSUMMARY:$name\r\nDTSTART;VALUE=DATE:$day\r\nRRULE:FREQ=DAILY;INTERVAL=$every;COUNT=40\r\nEND:VEVENT\r\n")
    }
    append("END:VCALENDAR\r\n")
}

/** A value of the demo file as JSON, with its times and people filled in. */
private fun json(value: Any, now: Long): String = when {
    value is JSONObject && value.has("\$ago") -> (now - value.getLong("\$ago") * 3_600_000).toString()
    value is JSONObject && value.has("\$date") -> "\"${LocalDate.now().plusDays(value.getLong("\$date"))}\""
    value is JSONObject && value.has("\$person") -> JSONObject.quote(value.getString("\$person"))
    value is JSONArray -> (0 until value.length()).joinToString(",", "[", "]") { json(value.get(it), now) }
    value is String -> JSONObject.quote(value)
    else -> value.toString()
}

/** Some weeks of Ada's health, once her keys are made. */
fun fillHealth(core: Core) = runBlocking {
    val me = "ada"
    val today = LocalDate.now()
    fun at(day: Long, hour: Int, minute: Int = 0) = today.plusDays(day).atTime(hour, minute).atZone(ZoneId.systemDefault()).toInstant().toEpochMilli()
    for ((day, sport, minutes, metres) in listOf(listOf(0, "run", 32, 5200), listOf(-1, "yoga", 25, 0), listOf(-3, "cycle", 55, 14300), listOf(-6, "run", 40, 6400), listOf(-9, "swim", 30, 1000), listOf(-15, "hike", 190, 11800), listOf(-20, "run", 28, 4600))) {
        core.saveWorkout(me, WorkoutDraft("", sport as String, at((day as Int).toLong(), 7), (minutes as Int).toUInt(), (metres as Int).toUInt(), 0u, 3u, "", ""))
    }
    for ((week, grams) in listOf(66400, 66100, 66300, 65700, 65500, 65600, 65100, 64900).withIndex()) core.saveWeight(me, WeightDraft("", at(-7L * (7 - week), 7, 30), grams.toUInt(), "", ""))
    for ((day, count) in listOf(8421, 10350, 6120, 9100, 12480, 4300, 7650).withIndex()) core.saveSteps(me, StepsDraft("", today.minusDays(6L - day).toString(), count.toUInt(), ""))
    core.saveSleep(me, SleepDraft("", at(-1, 23, 10), at(0, 6, 40), 4u, ""))
    val cold = core.saveEpisode(me, EpisodeDraft("", "Grippe", today.minusDays(2).toString(), "", ""))
    for ((day, hour, centi) in listOf(Triple(-2L, 18, 3830), Triple(-2L, 22, 3910), Triple(-1L, 8, 3850), Triple(-1L, 20, 3870), Triple(0L, 7, 3790))) core.saveTemperature(me, TemperatureDraft("", cold, at(day, hour), centi.toUInt(), ""))
    core.saveSymptom(me, SymptomDraft("", cold, at(-2, 17), "headache", 3u, ""))
    core.saveSymptom(me, SymptomDraft("", cold, at(-1, 9), "cough", 2u, ""))
    core.saveSymptom(me, SymptomDraft("", cold, at(0, 7, 5), "tired", 1u, ""))
    core.saveMedication(me, MedicationDraft("", "Vitamin D", "1 Kapsel", listOf("08:00"), RepeatRule.Days(1u), today.minusDays(40).toString(), "", false, listOf(me), ""))
    core.saveMedication(me, MedicationDraft("", "Hustensaft", "10 ml", listOf("08:00", "20:00"), RepeatRule.Days(1u), today.minusDays(2).toString(), today.plusDays(4).toString(), false, listOf(me), ""))
    core.saveMedication(me, MedicationDraft("", "Ibuprofen", "400 mg", emptyList(), RepeatRule.Never, today.minusDays(100).toString(), "", false, listOf(me), ""))
    core.answerDose(core.medicationDay(me, today.toString()).first { it.name == "Vitamin D" }.key, true)
    core.saveVaccination(me, VaccinationDraft("", "Tetanus", today.minusYears(9).toString(), "", "Praxis Dr. Curie", today.plusDays(20).toString()))
    core.saveVisit(me, VisitDraft("", "", at(6, 10, 30), "Praxis Dr. Curie", "Vorsorge", ""))
    core.saveCycleSettings(me, CycleSettings(true))
    for ((start, length) in listOf(-129L to 5, -101L to 5, -72L to 6, -45L to 5, -16L to 5)) {
        for (day in 0 until length) core.saveCycleDay(me, CycleDayDraft(today.plusDays(start + day).toString(), listOf(3, 4, 4, 3, 2, 1)[day].toUByte(), null, null, null, null, null, null))
    }
    fillMigraine(core, me)
}

/** The app with a core that a test chose. */
class DemoApp : LaFamiliaApp() {
    override val core: Core get() = demo
    override val hidesFromPictures: Boolean get() = false

    override fun onCreate() {
        super.onCreate()
        // What Android starts by itself on a phone.
        if (!WorkManager.isInitialized()) WorkManager.initialize(this, Configuration.Builder().build())
    }

    companion object {
        lateinit var demo: Core
    }
}
