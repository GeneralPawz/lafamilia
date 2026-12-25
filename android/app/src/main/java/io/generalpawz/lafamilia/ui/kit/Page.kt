package io.generalpawz.lafamilia.ui.kit

import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.RowScope
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.asPaddingValues
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.statusBars
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.LazyListScope
import androidx.compose.foundation.lazy.LazyListState
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.compositionLocalOf
import androidx.compose.runtime.remember
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.drawWithContent
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Shape
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.rememberTextMeasurer
import androidx.compose.ui.text.style.Hyphens
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp

/** From this width on a page has room for two columns: a tablet lying down, on the wall perhaps. */
private val TWO_COLUMNS = 900.dp

/** The widest a page's content gets. */
private val WIDEST = 660.dp

/** From the screen's edge to the page's content: more on a tablet. */
val LocalPageMargin = compositionLocalOf { Space.page }

/** Room at the end of every list, so that the menu's orb covers nothing. */
val BelowLists: Dp = 112.dp

/**
 * A screen that is a list under a large title. The title scrolls away with
 * the list; [actions] stand to its right. What is [beside] the content
 * follows below it, or stands to its right where there is room for both.
 */
@Composable
fun Page(
    title: String,
    modifier: Modifier = Modifier,
    subtitle: String? = null,
    list: LazyListState = rememberLazyListState(),
    actions: @Composable RowScope.() -> Unit = {},
    beside: (LazyListScope.() -> Unit)? = null,
    content: LazyListScope.() -> Unit,
) {
    val bar = WindowInsets.statusBars.asPaddingValues().calculateTopPadding()
    val ground = Look.tones.wash
    // What scrolls away goes under the clock and the battery, not through them.
    val covered = Modifier.drawWithContent {
        drawContent()
        drawRect(ground.copy(alpha = 0.94f), size = Size(size.width, bar.toPx()))
    }
    BoxWithConstraints(modifier.fillMaxSize().then(covered)) {
        val top = bar + Space.xl
        if (beside != null && maxWidth >= TWO_COLUMNS) {
            val side = maxOf(Space.page, (maxWidth - WIDEST * 2) / 2)
            Row(Modifier.fillMaxSize().padding(horizontal = side), horizontalArrangement = Arrangement.spacedBy(Space.xl * 2)) {
                CompositionLocalProvider(LocalPageMargin provides 0.dp) {
                    LazyColumn(state = list, modifier = Modifier.weight(1f).fillMaxHeight(), contentPadding = PaddingValues(top = top, bottom = Space.xl)) {
                        item(key = "title") { PageTitle(title, subtitle, actions = actions) }
                        content()
                    }
                    LazyColumn(modifier = Modifier.weight(1f).fillMaxHeight(), contentPadding = PaddingValues(top = top, bottom = BelowLists)) {
                        // The list holds on to its first row: what loads later must not end up above the edge.
                        item(key = "top") { Box(Modifier.height(1.dp)) }
                        beside()
                    }
                }
            }
            return@BoxWithConstraints
        }
        // On a tablet a single page is a column in the middle, not rows from edge to edge.
        val side = maxOf(Space.page, (maxWidth - WIDEST) / 2)
        CompositionLocalProvider(LocalPageMargin provides side) {
            LazyColumn(
                state = list,
                modifier = Modifier.fillMaxSize(),
                contentPadding = PaddingValues(start = side, end = side, top = top, bottom = BelowLists),
                horizontalAlignment = Alignment.CenterHorizontally,
            ) {
                item(key = "title") { PageTitle(title, subtitle, actions = actions) }
                content()
                beside?.invoke(this)
            }
        }
    }
}

@Composable
fun PageTitle(
    title: String,
    subtitle: String? = null,
    modifier: Modifier = Modifier,
    actions: @Composable RowScope.() -> Unit = {},
) {
    Row(
        modifier.fillMaxWidth().padding(bottom = Space.m),
        horizontalArrangement = Arrangement.spacedBy(Space.s),
        verticalAlignment = Alignment.Top,
    ) {
        Column(Modifier.weight(1f)) {
            BoxWithConstraints {
                // The longest word fits on a line: "Werkzeugkiste" gets
                // smaller rather than broken anywhere.
                val style = MaterialTheme.typography.headlineLarge
                val measurer = rememberTextMeasurer()
                val word = remember(title, style) { title.split(' ').maxOf { measurer.measure(it, style, softWrap = false).size.width } }
                val share = (constraints.maxWidth * 0.98f / (word + 1f)).coerceIn(0.62f, 1f)
                Text(
                    title,
                    style = style.copy(fontSize = style.fontSize * share, lineHeight = style.lineHeight * share, hyphens = Hyphens.Auto),
                    modifier = Modifier.semantics { heading() },
                )
            }
            if (subtitle != null) {
                Text(
                    subtitle,
                    style = MaterialTheme.typography.bodyMedium,
                    color = Look.tones.inkSoft,
                    modifier = Modifier.padding(top = Space.xs),
                )
            }
        }
        actions()
    }
}

/** A quiet round button with an icon, for a title's side. */
@Composable
fun RoundButton(icon: ImageVector, description: String, onClick: () -> Unit, modifier: Modifier = Modifier, chosen: Boolean = false, size: Dp = 44.dp) {
    Box(
        modifier
            .size(size)
            .clip(CircleShape)
            .background(if (chosen) Look.tones.accent else Look.tones.raised)
            .clickable(role = Role.Button, onClick = onClick)
            .semantics { contentDescription = description },
        contentAlignment = Alignment.Center,
    ) { Icon(icon, contentDescription = null, tint = if (chosen) Look.tones.onAccent else Look.tones.ink, modifier = Modifier.size(22.dp)) }
}

/** What the rows below it have in common. */
fun LazyListScope.section(text: String, key: Any = "section-$text", trailing: (@Composable () -> Unit)? = null) =
    item(key = key, contentType = "section") { SectionTitle(text, trailing) }

@Composable
fun SectionTitle(text: String, trailing: (@Composable () -> Unit)? = null) {
    Row(
        Modifier.fillMaxWidth().padding(top = Space.l, bottom = Space.s).heightIn(min = 24.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Text(
            text,
            style = MaterialTheme.typography.titleSmall,
            color = Look.tones.inkSoft,
            modifier = Modifier.weight(1f).semantics { heading() },
        )
        trailing?.invoke()
    }
}

/** The shape of row [index] of [count] that stand together: round outside, nearly square where they touch. */
fun groupShape(index: Int, count: Int): Shape {
    val top = if (index == 0) Radius.card else Radius.inner
    val bottom = if (index == count - 1) Radius.card else Radius.inner
    return RoundedCornerShape(topStart = top, topEnd = top, bottomStart = bottom, bottomEnd = bottom)
}

/** Rows that belong together, as one block. Each gets the shape of its place in it. */
fun <T> LazyListScope.group(items: List<T>, key: (T) -> Any, row: @Composable (T, Shape) -> Unit) =
    items(
        count = items.size,
        key = { key(items[it]) },
        contentType = { "row" },
    ) { index ->
        Box(Modifier.animateItem().padding(bottom = if (index < items.size - 1) 3.dp else 0.dp)) {
            row(items[index], groupShape(index, items.size))
        }
    }

/**
 * One row of a list. [leading] is its badge, avatar or check ring, [below]
 * what stands under the supporting line, such as state labels.
 */
@Composable
fun ListRow(
    title: String,
    modifier: Modifier = Modifier,
    supporting: String? = null,
    shape: Shape = RoundedCornerShape(Radius.card),
    leading: (@Composable () -> Unit)? = null,
    trailing: (@Composable RowScope.() -> Unit)? = null,
    below: (@Composable () -> Unit)? = null,
    quiet: Boolean = false,
    whole: Boolean = false,
    onClick: (() -> Unit)? = null,
) {
    Row(
        modifier
            .fillMaxWidth()
            .clip(shape)
            .background(Look.tones.surface)
            .then(if (onClick != null) Modifier.clickable(role = Role.Button, onClick = onClick) else Modifier)
            .heightIn(min = 66.dp)
            .padding(start = 14.dp, end = if (trailing != null) 10.dp else 16.dp, top = 12.dp, bottom = 12.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        if (leading != null) {
            leading()
            Box(Modifier.size(14.dp))
        }
        Column(Modifier.weight(1f)) {
            Text(
                title,
                style = MaterialTheme.typography.titleMedium,
                color = if (quiet) Look.tones.inkSoft else Look.tones.ink,
                maxLines = 3,
                overflow = TextOverflow.Ellipsis,
            )
            if (!supporting.isNullOrEmpty()) {
                Text(
                    supporting,
                    style = MaterialTheme.typography.bodyMedium,
                    color = Look.tones.inkSoft,
                    // A text that explains something is never cut.
                    maxLines = if (whole) Int.MAX_VALUE else 2,
                    overflow = TextOverflow.Ellipsis,
                )
            }
            below?.invoke()
        }
        if (trailing != null) {
            Box(Modifier.size(Space.s))
            Row(verticalAlignment = Alignment.CenterVertically, content = trailing)
        }
    }
}

/** A block of its own on the page, for what is no row. */
@Composable
fun Card(modifier: Modifier = Modifier, onClick: (() -> Unit)? = null, content: @Composable () -> Unit) {
    Surface(
        color = Look.tones.surface,
        shape = RoundedCornerShape(Radius.card),
        modifier = modifier.fillMaxWidth().then(
            if (onClick != null) Modifier.clip(RoundedCornerShape(Radius.card)).clickable(onClick = onClick) else Modifier,
        ),
        content = content,
    )
}

/** What a screen says while it has nothing to show, and what to do about it. */
@Composable
fun Empty(
    icon: ImageVector,
    title: String,
    text: String,
    modifier: Modifier = Modifier,
    action: String? = null,
    onAction: () -> Unit = {},
) {
    Column(
        modifier.fillMaxWidth().padding(vertical = 48.dp, horizontal = Space.l),
        horizontalAlignment = Alignment.CenterHorizontally,
    ) {
        Box(
            Modifier.size(104.dp).clip(RoundedCornerShape(38.dp)).background(Look.tones.soft),
            contentAlignment = Alignment.Center,
        ) { Icon(icon, contentDescription = null, tint = Look.tones.onSoft, modifier = Modifier.size(48.dp)) }
        Text(
            title,
            style = MaterialTheme.typography.headlineSmall,
            textAlign = TextAlign.Center,
            modifier = Modifier.padding(top = Space.xl),
        )
        Text(
            text,
            style = MaterialTheme.typography.bodyLarge,
            color = Look.tones.inkSoft,
            textAlign = TextAlign.Center,
            modifier = Modifier.padding(top = Space.s).widthIn(max = 340.dp),
        )
        if (action != null) MainButton(action, onAction, Modifier.padding(top = Space.xl), wide = false)
    }
}
