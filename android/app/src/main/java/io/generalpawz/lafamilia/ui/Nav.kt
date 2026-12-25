package io.generalpawz.lafamilia.ui

import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateListOf
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.saveable.Saver
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.runtime.toMutableStateList

const val TODAY = "today"
const val INBOX = "inbox"
const val SEARCH = "search"
const val SETTINGS = "settings"

/**
 * Where the app is. A route is a section of the menu by its id, and after a
 * slash what is open in it: `inventory_places/<box>`.
 */
class Nav(routes: List<String> = listOf(TODAY), level: Int = 0) {
    private val routes = routes.toMutableStateList()

    /** The storey that the plan, the 3D view and the rooms show. */
    var level by mutableIntStateOf(level)

    /** Whether the calendars show tasks among the events. */
    var withTasks by mutableStateOf(false)

    /** What is being searched for; it stays while a hit is looked at. */
    var query by mutableStateOf("")

    /** Whose health records are shown; `null`: one's own. */
    var whose by mutableStateOf<String?>(null)

    /** The kind of thing being made in the sheet from below; `null`: none. */
    var adding by mutableStateOf<String?>(null)

    /** The day and time that something new starts with, while a calendar is on screen. */
    var day by mutableStateOf<String?>(null)
    var time by mutableStateOf<String?>(null)

    /** Set when the menu was used, until the screen it opened has seen it: the scanner then opens the camera at once. */
    var chosen by mutableStateOf(false)

    /** What was made last, for the screen that wants to go on with it. */
    var made by mutableStateOf<String?>(null)

    val route: String get() = routes.last()
    val section: String get() = route.substringBefore('/')
    val argument: String? get() = route.substringAfter('/', "").ifEmpty { null }
    val canGoBack: Boolean get() = routes.size > 1

    /** Goes to a section from the menu or the bar: Back leads to Today from there. */
    fun start(section: String) {
        chosen = false
        whose = null
        routes.clear()
        routes += TODAY
        if (section != TODAY) routes += section
    }

    /** Goes one step further in; Back leads here again. */
    fun open(section: String, argument: String? = null) {
        val next = if (argument == null) section else "$section/$argument"
        // Going back to where one came from takes the steps off again.
        val before = routes.indexOf(next)
        if (before >= 0) routes.removeRange(before + 1, routes.size) else routes += next
    }

    fun back() {
        if (canGoBack) routes.removeAt(routes.lastIndex)
    }

    companion object {
        val Saver: Saver<Nav, Any> = Saver(
            save = { ArrayList<Any>(it.routes).apply { add(it.level) } },
            restore = { saved ->
                val list = saved as ArrayList<*>
                Nav(list.dropLast(1).map { it as String }, list.last() as Int)
            },
        )
    }
}

@Composable
fun rememberNav(): Nav = rememberSaveable(saver = Nav.Saver) { Nav() }
