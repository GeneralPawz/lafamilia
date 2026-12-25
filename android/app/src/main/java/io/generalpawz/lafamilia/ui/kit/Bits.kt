package io.generalpawz.lafamilia.ui.kit

import androidx.compose.animation.animateColorAsState
import androidx.compose.animation.core.Spring
import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.animation.core.spring
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.Add
import androidx.compose.material.icons.filled.Remove
import androidx.compose.material3.Button
import androidx.compose.material3.ButtonDefaults
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.ripple
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.remember
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.Path
import androidx.compose.ui.graphics.PathMeasure
import androidx.compose.ui.graphics.StrokeCap
import androidx.compose.ui.graphics.StrokeJoin
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.hapticfeedback.HapticFeedbackType
import androidx.compose.ui.platform.LocalHapticFeedback
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.stateDescription
import androidx.compose.ui.semantics.toggleableState
import androidx.compose.ui.state.ToggleableState
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp

/** An icon on a soft ground. [module]: in the colours of what it stands for, not of the screen. */
@Composable
fun Badge(icon: ImageVector, modifier: Modifier = Modifier, module: String? = null, size: Dp = 42.dp) {
    val tones = if (module != null) Look.of(module) else Look.tones
    Box(
        modifier.size(size).clip(RoundedCornerShape(Radius.badge)).background(tones.soft),
        contentAlignment = Alignment.Center,
    ) { Icon(icon, contentDescription = null, tint = tones.onSoft, modifier = Modifier.size(size * 0.54f)) }
}

/** How much something wants to be seen. */
enum class Mood { Quiet, Accent, Good, Warn, Alarm }

@Composable
fun moodColor(mood: Mood): Color = when (mood) {
    Mood.Quiet -> Look.tones.inkSoft
    Mood.Accent -> Look.tones.accent
    Mood.Good -> Look.states.good.text
    Mood.Warn -> Look.states.warn.text
    Mood.Alarm -> Look.states.alarm.text
}

/** A state in a word or two. */
@Composable
fun Pill(text: String, mood: Mood = Mood.Quiet, modifier: Modifier = Modifier, icon: ImageVector? = null) {
    val (ground, ink) = when (mood) {
        Mood.Quiet -> Look.tones.raised to Look.tones.inkSoft
        Mood.Accent -> Look.tones.soft to Look.tones.onSoft
        Mood.Good -> Look.states.good.soft to Look.states.good.text
        Mood.Warn -> Look.states.warn.soft to Look.states.warn.text
        Mood.Alarm -> Look.states.alarm.soft to Look.states.alarm.text
    }
    Row(
        modifier.clip(RoundedCornerShape(13.dp)).background(ground).padding(horizontal = 10.dp, vertical = 4.dp),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(5.dp),
    ) {
        if (icon != null) Icon(icon, contentDescription = null, tint = ink, modifier = Modifier.size(14.dp))
        Text(text, style = MaterialTheme.typography.labelMedium, color = ink, maxLines = 2, overflow = TextOverflow.Ellipsis)
    }
}

// The calendar's own blue comes last: there it stands for everybody.
private val PersonHues = listOf("health", "lists", "tasks", "family", "inventory", "kitchen", "home", "calendar")

/** A person's colour: the same everywhere, and nobody else's while the household has at most eight members. */
@Composable
fun personTones(personId: String): Tones {
    val place = LocalPeople.current.indexOf(personId)
    return Look.of(PersonHues[(if (place >= 0) place else personId.hashCode()).mod(PersonHues.size)])
}

/** A person as their first letter in their own colour. */
@Composable
fun Avatar(name: String, personId: String, modifier: Modifier = Modifier, size: Dp = 42.dp) {
    val tones = personTones(personId)
    Box(
        modifier.size(size).clip(CircleShape).background(tones.accent).semantics { contentDescription = name },
        contentAlignment = Alignment.Center,
    ) {
        Text(
            name.trim().take(1).uppercase(),
            color = tones.onAccent,
            fontFamily = TitleFace,
            fontWeight = FontWeight(700),
            fontSize = (size.value * 0.44f).sp,
            lineHeight = (size.value * 0.5f).sp,
        )
    }
}

/** The one thing a screen or sheet is for. */
@Composable
fun MainButton(
    text: String,
    onClick: () -> Unit,
    modifier: Modifier = Modifier,
    enabled: Boolean = true,
    wide: Boolean = true,
    icon: ImageVector? = null,
    quiet: Boolean = false,
) {
    Button(
        onClick = onClick,
        enabled = enabled,
        shape = RoundedCornerShape(18.dp),
        // Quiet: the same button while another one is the way on, so that nothing moves when they change places.
        colors = ButtonDefaults.buttonColors(
            containerColor = if (quiet) Look.tones.raised else MaterialTheme.colorScheme.primary,
            contentColor = if (quiet) Look.tones.ink else MaterialTheme.colorScheme.onPrimary,
            disabledContainerColor = Look.tones.raised,
            disabledContentColor = Look.tones.inkSoft,
        ),
        modifier = modifier.heightIn(min = 54.dp).then(if (wide) Modifier.fillMaxWidth() else Modifier.widthIn(min = 160.dp)),
    ) {
        if (icon != null) {
            Icon(icon, contentDescription = null, modifier = Modifier.size(20.dp))
            Box(Modifier.size(Space.s))
        }
        Text(text, style = MaterialTheme.typography.labelLarge)
    }
}

/** What one can do as well. */
@Composable
fun SideButton(
    text: String,
    onClick: () -> Unit,
    modifier: Modifier = Modifier,
    enabled: Boolean = true,
    wide: Boolean = false,
    icon: ImageVector? = null,
    compact: Boolean = false,
) {
    Button(
        onClick = onClick,
        enabled = enabled,
        shape = RoundedCornerShape(16.dp),
        colors = ButtonDefaults.buttonColors(containerColor = Look.tones.raised, contentColor = Look.tones.ink),
        contentPadding = if (compact) PaddingValues(horizontal = 14.dp, vertical = 8.dp) else ButtonDefaults.ContentPadding,
        modifier = modifier.heightIn(min = 48.dp).then(if (wide) Modifier.fillMaxWidth() else Modifier),
    ) {
        if (icon != null) {
            Icon(icon, contentDescription = null, modifier = Modifier.size(19.dp))
            Box(Modifier.size(Space.s))
        }
        Text(text, style = MaterialTheme.typography.labelLarge)
    }
}

@Composable
fun QuietButton(text: String, onClick: () -> Unit, modifier: Modifier = Modifier, enabled: Boolean = true, mood: Mood = Mood.Accent) {
    TextButton(onClick = onClick, enabled = enabled, modifier = modifier) {
        Text(text, style = MaterialTheme.typography.labelLarge, color = moodColor(mood))
    }
}

/** One of a few choices; the chosen one is filled. */
@Composable
fun Choice(text: String, chosen: Boolean, onClick: () -> Unit, modifier: Modifier = Modifier, icon: ImageVector? = null) {
    val ground by animateColorAsState(if (chosen) Look.tones.accent else Look.tones.raised, label = "choice")
    val ink by animateColorAsState(if (chosen) Look.tones.onAccent else Look.tones.ink, label = "choice ink")
    Row(
        modifier
            .clip(CircleShape)
            .background(ground)
            .clickable(role = Role.RadioButton, onClick = onClick)
            .semantics { toggleableState = ToggleableState(chosen) }
            .heightIn(min = 40.dp)
            .padding(horizontal = 15.dp, vertical = 8.dp),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(7.dp),
    ) {
        if (icon != null) Icon(icon, contentDescription = null, tint = ink, modifier = Modifier.size(18.dp))
        Text(text, style = MaterialTheme.typography.labelLarge, color = ink, maxLines = 1)
    }
}

/** The ring that is tapped when something is done: it fills, and the tick draws itself. */
@Composable
fun CheckRing(done: Boolean, description: String, onClick: (() -> Unit)?, modifier: Modifier = Modifier, module: String? = null) {
    val tones = if (module != null) Look.of(module) else Look.tones
    val haptics = LocalHapticFeedback.current
    val drawn by animateFloatAsState(
        if (done) 1f else 0f,
        spring(dampingRatio = Spring.DampingRatioLowBouncy, stiffness = Spring.StiffnessMediumLow),
        label = "tick",
    )
    Box(
        modifier
            .size(42.dp)
            .clip(CircleShape)
            .then(
                if (onClick != null) {
                    Modifier.clickable(
                        interactionSource = remember { MutableInteractionSource() },
                        indication = ripple(color = tones.accent),
                        role = Role.Checkbox,
                    ) {
                        haptics.performHapticFeedback(HapticFeedbackType.LongPress)
                        onClick()
                    }
                } else {
                    Modifier
                },
            )
            .semantics {
                contentDescription = description
                toggleableState = ToggleableState(done)
            },
        contentAlignment = Alignment.Center,
    ) {
        Canvas(Modifier.size(28.dp).graphicsLayer { scaleX = 1f + 0.08f * (drawn * (1f - drawn)) * 4f; scaleY = scaleX }) {
            val line = 2.4.dp.toPx()
            drawCircle(tones.accent.copy(alpha = 0.75f), radius = size.minDimension / 2 - line / 2, style = Stroke(line))
            if (drawn > 0f) {
                drawCircle(tones.accent, radius = size.minDimension / 2 * drawn.coerceIn(0f, 1f))
                val tick = Path().apply {
                    moveTo(size.width * 0.28f, size.height * 0.52f)
                    lineTo(size.width * 0.44f, size.height * 0.67f)
                    lineTo(size.width * 0.73f, size.height * 0.35f)
                }
                val measure = PathMeasure().apply { setPath(tick, false) }
                val part = Path()
                measure.getSegment(0f, measure.length * drawn.coerceIn(0f, 1f), part)
                drawPath(part, tones.onAccent, style = Stroke(3.dp.toPx(), cap = StrokeCap.Round, join = StrokeJoin.Round))
            }
        }
    }
}

/** Counts something up and down with the count between the buttons. */
@Composable
fun Stepper(
    text: String,
    less: String,
    more: String,
    onLess: (() -> Unit)?,
    onMore: (() -> Unit)?,
    modifier: Modifier = Modifier,
) {
    val haptics = LocalHapticFeedback.current
    @Composable
    fun Step(icon: ImageVector, description: String, action: (() -> Unit)?) = Box(
        Modifier
            .size(40.dp)
            .clip(CircleShape)
            .clickable(enabled = action != null, role = Role.Button) {
                haptics.performHapticFeedback(HapticFeedbackType.TextHandleMove)
                action?.invoke()
            }
            .semantics { contentDescription = description },
        contentAlignment = Alignment.Center,
    ) {
        Icon(
            icon,
            contentDescription = null,
            tint = if (action != null) Look.tones.ink else Look.tones.inkSoft.copy(alpha = 0.4f),
            modifier = Modifier.size(20.dp),
        )
    }
    Row(modifier.clip(CircleShape).background(Look.tones.raised), verticalAlignment = Alignment.CenterVertically) {
        Step(Icons.Filled.Remove, less, onLess)
        Text(
            text,
            style = MaterialTheme.typography.labelLarge,
            textAlign = TextAlign.Center,
            maxLines = 1,
            modifier = Modifier.widthIn(min = 26.dp),
        )
        Step(Icons.Filled.Add, more, onMore)
    }
}

/** How far something has come, from 0 to 1, as a ring with something in its middle. */
@Composable
fun ProgressRing(share: Float, modifier: Modifier = Modifier, size: Dp = 64.dp, color: Color = Look.tones.accent, content: @Composable () -> Unit = {}) {
    val shown by animateFloatAsState(share.coerceIn(0f, 1f), spring(stiffness = Spring.StiffnessLow), label = "progress")
    val track = Look.tones.raised
    Box(modifier.size(size), contentAlignment = Alignment.Center) {
        Canvas(Modifier.matchParentSize()) {
            val line = 7.dp.toPx()
            val inset = Offset(line / 2, line / 2)
            val area = androidx.compose.ui.geometry.Size(this.size.width - line, this.size.height - line)
            drawArc(track, 0f, 360f, false, inset, area, style = Stroke(line))
            if (shown > 0f) drawArc(color, -90f, 360f * shown, false, inset, area, style = Stroke(line, cap = StrokeCap.Round))
        }
        content()
    }
}
