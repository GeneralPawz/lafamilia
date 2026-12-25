package io.generalpawz.lafamilia.ui.home

import androidx.compose.foundation.background
import androidx.compose.foundation.gestures.awaitEachGesture
import androidx.compose.foundation.gestures.awaitFirstDown
import androidx.compose.foundation.gestures.calculatePan
import androidx.compose.foundation.gestures.calculateZoom
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.LocationOn
import androidx.compose.material.icons.outlined.ViewInAr
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.input.pointer.positionChange
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.unit.dp
import androidx.lifecycle.compose.LifecycleStartEffect
import androidx.compose.ui.viewinterop.AndroidView
import io.generalpawz.lafamilia.R
import io.generalpawz.lafamilia.core.HomePlan
import io.generalpawz.lafamilia.today
import io.generalpawz.lafamilia.ui.Scope
import io.generalpawz.lafamilia.ui.kit.Choice
import io.generalpawz.lafamilia.ui.kit.Empty
import io.generalpawz.lafamilia.ui.kit.Look
import io.generalpawz.lafamilia.ui.kit.QuietButton
import io.generalpawz.lafamilia.ui.kit.Radius
import io.generalpawz.lafamilia.ui.kit.Space

/** What the 3D view marks: its name, and the storey it is on. */
private class Marked(val name: String, val level: Int?)

/**
 * The home as a model to turn in the hand: all of it, or one storey.
 * [highlight] is a place or a thing to mark.
 */
@Composable
fun View3D(scope: Scope, plan: HomePlan, highlight: String?, modifier: Modifier = Modifier) {
    if (plan.rooms.isEmpty()) {
        Box(modifier.fillMaxSize(), contentAlignment = Alignment.Center) {
            Empty(
                Icons.Outlined.ViewInAr,
                stringResource(R.string.home_no_rooms_title),
                stringResource(R.string.home_no_rooms),
                action = stringResource(R.string.home_add_room).takeIf { scope.canEdit },
                onAction = { scope.nav.adding = "room" },
            )
        }
        return
    }
    val context = LocalContext.current
    val tones = Look.tones
    // The last time ended before a picture was drawn: ask before trying again.
    var troubled by remember { mutableStateOf(Trouble.seen(context)) }
    if (troubled) {
        Box(modifier.fillMaxSize(), contentAlignment = Alignment.Center) {
            Empty(
                Icons.Outlined.ViewInAr,
                stringResource(R.string.home_no_3d_title),
                stringResource(R.string.home_no_3d),
                action = stringResource(R.string.home_open_plan),
                onAction = { scope.nav.open("home_plan") },
            )
            QuietButton(
                stringResource(R.string.home_try_3d),
                {
                    Trouble.over(context)
                    troubled = false
                },
                modifier = Modifier.align(Alignment.BottomCenter).padding(bottom = 96.dp),
            )
        }
        return
    }
    val scene = remember {
        Trouble.begin(context)
        HomeScene(context)
    }
    LifecycleStartEffect(scene) {
        scene.awake = true
        onStopOrDispose {
            scene.awake = false
            // Left before it drew: that says nothing about the driver.
            Trouble.over(context)
        }
    }
    // `null`: every storey.
    var level by rememberSaveable { mutableStateOf<Int?>(null) }
    var shownLevel by remember { mutableStateOf<Int?>(-99) }
    var marked by remember { mutableStateOf<Marked?>(null) }

    LaunchedEffect(highlight) {
        marked = highlight?.let { id ->
            scope.model.read { core, space ->
                // A thing, or a place.
                runCatching { core.item(space, id, today()) }.map { Marked(it.name, it.level) }
                    .recoverCatching { core.inventoryPlace(space, id, today()).here!!.let { Marked(it.place.name, it.level) } }
                    .getOrNull()
            }
        }
        // The storey of what is marked stands alone, so that nothing hides it.
        if (plan.levels.size > 1) marked?.level?.let { level = it }
    }
    LaunchedEffect(plan, level, highlight) {
        val glb = scope.model.homeModel(level, highlight) ?: return@LaunchedEffect
        scene.show(glb, refit = shownLevel != level)
        shownLevel = level
    }

    Box(modifier.fillMaxSize()) {
        AndroidView(
            factory = { scene.view },
            modifier = Modifier.fillMaxSize().pointerInput(Unit) {
                awaitEachGesture {
                    awaitFirstDown(requireUnconsumed = false)
                    while (true) {
                        val event = awaitPointerEvent()
                        val pressed = event.changes.filter { it.pressed }
                        if (pressed.isEmpty()) break
                        if (pressed.size == 1) {
                            val by = pressed.first().positionChange()
                            scene.turn(by.x / size.width, by.y / size.height)
                        } else {
                            val by = event.calculatePan()
                            scene.zoom(event.calculateZoom())
                            scene.move(by.x / size.height, by.y / size.height)
                        }
                        event.changes.forEach { it.consume() }
                    }
                }
            },
        )
        if (plan.levels.size > 1) {
            Row(
                Modifier.fillMaxWidth().statusBarsPadding().horizontalScroll(rememberScrollState()).padding(Space.m),
                horizontalArrangement = Arrangement.spacedBy(Space.s),
            ) {
                Choice(stringResource(R.string.home_level_all), level == null, { level = null })
                for (each in plan.levels.sortedDescending()) Choice(levelName(each), level == each, { level = each })
            }
        }
        marked?.let { what ->
            Row(
                Modifier
                    .align(Alignment.BottomStart)
                    .padding(start = Space.m, bottom = 18.dp, end = 84.dp)
                    .clip(RoundedCornerShape(Radius.card))
                    .background(tones.surface)
                    .padding(start = Space.l),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Icon(Icons.Filled.LocationOn, contentDescription = null, tint = Look.states.warn.text)
                Text(
                    what.name.ifEmpty { stringResource(R.string.home_marked) },
                    style = MaterialTheme.typography.titleMedium,
                    maxLines = 1,
                    modifier = Modifier.weight(1f, fill = false).padding(start = Space.s),
                )
                QuietButton(stringResource(R.string.shell_done), { scope.nav.back() })
            }
        }
    }
}
