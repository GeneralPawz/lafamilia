package io.generalpawz.lafamilia.ui

import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.IntrinsicSize
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.statusBars
import androidx.compose.foundation.layout.windowInsetsPadding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.DonutLarge
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.layout.onGloballyPositioned
import androidx.compose.ui.layout.positionInRoot
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.selected
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.style.Hyphens
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import io.generalpawz.lafamilia.R
import io.generalpawz.lafamilia.core.NavModule
import io.generalpawz.lafamilia.ui.kit.BelowLists
import io.generalpawz.lafamilia.ui.kit.Look
import io.generalpawz.lafamilia.ui.kit.PageTitle
import io.generalpawz.lafamilia.ui.kit.Radius
import io.generalpawz.lafamilia.ui.kit.RoundButton
import io.generalpawz.lafamilia.ui.kit.Space
import io.generalpawz.lafamilia.ui.kit.SwitchLine

/** The size of a module's icon on the page. */
internal val LANDED = 40.dp

/**
 * The whole menu on one page: every module with all its sections, by name.
 * The dial's icons fly to the ones here: [onPlace] tells where each stands,
 * and they show themselves once [landed]. [onDial] goes back to the dial,
 * where there is room for it.
 */
@Composable
internal fun AllPlaces(modules: List<NavModule>, current: String?, landed: () -> Boolean, onPlace: (Int, Offset) -> Unit, onOpen: (String) -> Unit, onDial: (() -> Unit)?) {
    val context = LocalContext.current
    BoxWithConstraints(Modifier.fillMaxSize()) {
        val wide = maxWidth >= 700.dp
        Column(
            Modifier.fillMaxSize().verticalScroll(rememberScrollState()).windowInsetsPadding(WindowInsets.statusBars)
                .padding(horizontal = Space.page).padding(top = Space.xl, bottom = BelowLists),
            verticalArrangement = Arrangement.spacedBy(Space.m),
        ) {
            PageTitle(stringResource(R.string.shell_menu_all)) {
                if (onDial != null) RoundButton(Icons.Filled.DonutLarge, stringResource(R.string.shell_menu_dial), onDial)
            }
            val numbered = modules.withIndex().toList()
            if (wide) {
                Row(horizontalArrangement = Arrangement.spacedBy(Space.m)) {
                    for (half in 0..1) Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(Space.m)) {
                        for ((index, module) in numbered.filter { it.index % 2 == half }) ModuleCard(module, current, landed, { onPlace(index, it) }, onOpen)
                    }
                }
            } else {
                for ((index, module) in numbered) ModuleCard(module, current, landed, { onPlace(index, it) }, onOpen)
            }
            SwitchLine(
                stringResource(R.string.shell_menu_always), MenuChoice.asPage(context), { MenuChoice.set(context, it) },
                supporting = stringResource(R.string.shell_menu_always_text),
            )
        }
    }
}

@Composable
private fun ModuleCard(module: NavModule, current: String?, landed: () -> Boolean, onPlace: (Offset) -> Unit, onOpen: (String) -> Unit) {
    val context = LocalContext.current
    val tones = Look.of(module.id)
    // Large type gets wider tiles, and so fewer beside each other.
    val columns = if (LocalDensity.current.fontScale > 1.2f) 2 else 3
    Column(Modifier.fillMaxWidth().clip(RoundedCornerShape(Radius.card)).background(Look.tones.surface).padding(Space.m), verticalArrangement = Arrangement.spacedBy(Space.s)) {
        Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(Space.m)) {
            Box(
                Modifier.size(LANDED)
                    .onGloballyPositioned { onPlace(it.positionInRoot() + Offset(it.size.width / 2f, it.size.height / 2f)) }
                    .graphicsLayer { alpha = if (landed()) 1f else 0f }
                    .background(moduleColor(module), CircleShape),
                contentAlignment = Alignment.Center,
            ) { Icon(navIcon(module.id), contentDescription = null, tint = Color.White, modifier = Modifier.size(20.dp)) }
            Text(navLabel(context, module.id), style = MaterialTheme.typography.titleLarge, modifier = Modifier.semantics { heading() })
        }
        for (row in module.sections.chunked(columns)) {
            Row(Modifier.fillMaxWidth().height(IntrinsicSize.Min), horizontalArrangement = Arrangement.spacedBy(Space.s)) {
                for (section in row) {
                    val here = section == current
                    Column(
                        Modifier.weight(1f).fillMaxHeight().heightIn(min = 84.dp).clip(RoundedCornerShape(Radius.field))
                            .background(if (here) tones.accent else tones.soft)
                            .clickable(role = Role.Button) { onOpen(section) }
                            .semantics { selected = here }
                            .padding(horizontal = 6.dp, vertical = 10.dp),
                        horizontalAlignment = Alignment.CenterHorizontally, verticalArrangement = Arrangement.spacedBy(6.dp, Alignment.CenterVertically),
                    ) {
                        val ink = if (here) tones.onAccent else tones.onSoft
                        Icon(navIcon(section), contentDescription = null, tint = ink, modifier = Modifier.size(26.dp))
                        Text(navLabel(context, section), style = MaterialTheme.typography.labelMedium.copy(hyphens = Hyphens.Auto), color = ink, textAlign = TextAlign.Center)
                    }
                }
                // What is left of a row stays empty: tiles of one size are found by their place.
                repeat(columns - row.size) { Box(Modifier.weight(1f)) }
            }
        }
    }
}
