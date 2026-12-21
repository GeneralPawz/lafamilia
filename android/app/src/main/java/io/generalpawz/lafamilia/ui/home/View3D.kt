package io.generalpawz.lafamilia.ui.home

import androidx.compose.foundation.gestures.awaitEachGesture
import androidx.compose.foundation.gestures.awaitFirstDown
import androidx.compose.foundation.gestures.calculatePan
import androidx.compose.foundation.gestures.calculateZoom
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.Close
import androidx.compose.material3.FilterChip
import androidx.compose.material3.Icon
import androidx.compose.material3.InputChip
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.input.pointer.positionChange
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.unit.dp
import androidx.compose.ui.viewinterop.AndroidView
import io.generalpawz.lafamilia.AppModel
import io.generalpawz.lafamilia.R
import io.generalpawz.lafamilia.core.HomePlan

/**
 * The home as a model to turn in the hand: all of it, or one storey.
 * [highlight] is a place or thing to mark, on storey [highlightLevel].
 */
@Composable
fun View3D(
    model: AppModel,
    plan: HomePlan,
    highlight: String? = null,
    highlightLevel: Int? = null,
    onClearHighlight: () -> Unit = {},
    modifier: Modifier = Modifier,
) {
    val context = LocalContext.current
    val surface = MaterialTheme.colorScheme.surface
    val scene = remember { HomeScene(context, floatArrayOf(surface.red, surface.green, surface.blue)) }
    // `null`: every storey.
    // A marked thing on another storey than the ground floor shows its storey alone.
    var level by rememberSaveable(highlight) {
        mutableStateOf(highlightLevel?.takeIf { highlight != null && plan.levels.size > 1 })
    }
    var shownLevel by remember { mutableStateOf<Int?>(-99) }

    LaunchedEffect(plan, level, highlight) {
        val glb = model.homeModel(level, highlight) ?: return@LaunchedEffect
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
        Column(Modifier.fillMaxWidth().padding(top = 8.dp)) {
            Row(
                Modifier.fillMaxWidth().horizontalScroll(rememberScrollState()).padding(horizontal = 12.dp),
                horizontalArrangement = Arrangement.spacedBy(8.dp),
            ) {
                FilterChip(level == null, { level = null }, { Text(stringResource(R.string.home_level_all)) })
                if (plan.levels.size > 1) {
                    for (each in plan.levels) FilterChip(level == each, { level = each }, { Text(levelName(each)) })
                }
                if (highlight != null) {
                    InputChip(
                        selected = true,
                        onClick = onClearHighlight,
                        label = { Text(stringResource(R.string.stock_show_in_home)) },
                        trailingIcon = { Icon(Icons.Filled.Close, contentDescription = stringResource(R.string.shell_dismiss)) },
                    )
                }
            }
            Surface(
                color = surface.copy(alpha = 0.85f),
                shape = MaterialTheme.shapes.medium,
                modifier = Modifier.padding(horizontal = 16.dp, vertical = 4.dp),
            ) {
                Text(
                    stringResource(if (plan.rooms.isEmpty()) R.string.home_no_rooms else R.string.home_view_hint),
                    style = MaterialTheme.typography.bodySmall,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                    modifier = Modifier.padding(8.dp),
                )
            }
        }
    }
}
