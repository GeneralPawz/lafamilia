package io.generalpawz.lafamilia.ui.kit

import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.filled.KeyboardArrowRight
import androidx.compose.material.icons.filled.DeleteOutline
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.ModalBottomSheet
import androidx.compose.material3.Switch
import androidx.compose.material3.Text
import androidx.compose.material3.TextField
import androidx.compose.material3.TextFieldDefaults
import androidx.compose.material3.SheetValue
import androidx.compose.material3.rememberBottomSheetState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.remember
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.input.KeyboardCapitalization
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import io.generalpawz.lafamilia.R

/**
 * Where things are made and changed: a sheet from below with its title, a
 * way to delete at the top, and the button that saves always in reach.
 *
 * [above] stands over the title, such as the choice of what is being made.
 */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun Sheet(
    title: String,
    onDismiss: () -> Unit,
    save: String? = null,
    canSave: Boolean = true,
    onSave: () -> Unit = {},
    onDelete: (() -> Unit)? = null,
    tool: (@Composable () -> Unit)? = null,
    above: (@Composable () -> Unit)? = null,
    content: @Composable ColumnScope.() -> Unit,
) {
    ModalBottomSheet(
        onDismissRequest = onDismiss,
        sheetState = rememberBottomSheetState(SheetValue.Hidden, enabledValues = setOf(SheetValue.Hidden, SheetValue.Expanded)),
        containerColor = Look.tones.wash,
        contentColor = Look.tones.ink,
        shape = RoundedCornerShape(topStart = Radius.sheet, topEnd = Radius.sheet),
    ) {
        Column(Modifier.imePadding().navigationBarsPadding()) {
            above?.invoke()
            Row(
                Modifier.fillMaxWidth().padding(start = Space.xl, end = Space.l, bottom = Space.s),
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(Space.s),
            ) {
                Text(
                    title,
                    style = MaterialTheme.typography.headlineMedium,
                    maxLines = 2,
                    overflow = TextOverflow.Ellipsis,
                    modifier = Modifier.weight(1f).semantics { heading() },
                )
                tool?.invoke()
                if (onDelete != null) {
                    RoundButton(Icons.Filled.DeleteOutline, stringResource(R.string.shell_delete), onDelete)
                }
            }
            Column(
                Modifier
                    .weight(1f, fill = false)
                    .verticalScroll(rememberScrollState())
                    .padding(horizontal = Space.xl)
                    .padding(top = Space.s, bottom = Space.l),
                verticalArrangement = Arrangement.spacedBy(Space.m),
                content = content,
            )
            if (save != null) {
                MainButton(
                    save,
                    onSave,
                    enabled = canSave,
                    modifier = Modifier.padding(horizontal = Space.xl).padding(bottom = Space.l),
                )
            }
        }
    }
}

/** Where a person writes something. [first]: the keyboard opens on it. [keepOpen]: it stays for the next line after Enter. */
@Composable
fun Field(
    value: String,
    onChange: (String) -> Unit,
    label: String,
    modifier: Modifier = Modifier,
    enabled: Boolean = true,
    lines: Int = 1,
    keyboard: KeyboardType = KeyboardType.Text,
    first: Boolean = false,
    keepOpen: Boolean = false,
    error: String? = null,
    suffix: String? = null,
    leading: ImageVector? = null,
    trailing: (@Composable () -> Unit)? = null,
    onEnter: (() -> Unit)? = null,
) {
    val focus = remember { FocusRequester() }
    if (first) LaunchedEffect(Unit) { focus.requestFocus() }
    TextField(
        value = value,
        onValueChange = onChange,
        label = { Text(label) },
        enabled = enabled,
        singleLine = lines == 1,
        minLines = lines,
        maxLines = if (lines == 1) 1 else 8,
        isError = error != null,
        supportingText = error?.let { { Text(it) } },
        suffix = suffix?.let { { Text(it, color = Look.tones.inkSoft) } },
        leadingIcon = leading?.let { { Icon(it, contentDescription = null, tint = Look.tones.inkSoft) } },
        trailingIcon = trailing,
        shape = RoundedCornerShape(Radius.field),
        keyboardOptions = KeyboardOptions(
            capitalization = if (keyboard == KeyboardType.Text) KeyboardCapitalization.Sentences else KeyboardCapitalization.None,
            keyboardType = keyboard,
            imeAction = if (keepOpen) ImeAction.Next else if (onEnter != null) ImeAction.Done else ImeAction.Default,
        ),
        keyboardActions = KeyboardActions(onDone = { onEnter?.invoke(); defaultKeyboardAction(ImeAction.Done) }, onNext = { if (keepOpen) onEnter?.invoke() else defaultKeyboardAction(ImeAction.Next) }),
        colors = TextFieldDefaults.colors(
            focusedContainerColor = Look.tones.raised,
            unfocusedContainerColor = Look.tones.raised,
            disabledContainerColor = Look.tones.raised,
            errorContainerColor = Look.states.alarm.soft,
            focusedIndicatorColor = Color.Transparent,
            unfocusedIndicatorColor = Color.Transparent,
            disabledIndicatorColor = Color.Transparent,
            errorIndicatorColor = Color.Transparent,
            disabledTextColor = Look.tones.ink,
            disabledLabelColor = Look.tones.inkSoft,
        ),
        modifier = modifier.fillMaxWidth().focusRequester(focus),
    )
}

/** A line of a sheet that opens something to choose from: a day, a place, a person. */
@Composable
fun PickLine(
    icon: ImageVector,
    label: String,
    value: String?,
    onClick: () -> Unit,
    modifier: Modifier = Modifier,
    enabled: Boolean = true,
    onClear: (() -> Unit)? = null,
) {
    Row(
        modifier
            .fillMaxWidth()
            .clip(RoundedCornerShape(Radius.field))
            .background(Look.tones.raised)
            .clickable(enabled = enabled, role = Role.Button, onClick = onClick)
            .heightIn(min = 58.dp)
            .padding(start = Space.l, end = Space.s),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Icon(icon, contentDescription = null, tint = Look.tones.inkSoft, modifier = Modifier.size(22.dp))
        Column(Modifier.weight(1f).padding(horizontal = Space.m, vertical = Space.s)) {
            if (value != null && label.isEmpty()) {
                Text(value, style = MaterialTheme.typography.bodyLarge, maxLines = 1)
            } else if (value != null) {
                Text(label, style = MaterialTheme.typography.bodySmall, color = Look.tones.inkSoft)
                Text(value, style = MaterialTheme.typography.bodyLarge, maxLines = 2, overflow = TextOverflow.Ellipsis)
            } else {
                Text(label, style = MaterialTheme.typography.bodyLarge, color = Look.tones.inkSoft)
            }
        }
        if (value != null && onClear != null && enabled) {
            QuietButton(stringResource(R.string.shell_clear), onClear, mood = Mood.Quiet)
        } else if (enabled) {
            Icon(Icons.AutoMirrored.Filled.KeyboardArrowRight, contentDescription = null, tint = Look.tones.inkSoft)
        }
    }
}

/** Something that is on or off. */
@Composable
fun SwitchLine(text: String, on: Boolean, onChange: (Boolean) -> Unit, modifier: Modifier = Modifier, supporting: String? = null) {
    Row(
        modifier
            .fillMaxWidth()
            .clip(RoundedCornerShape(Radius.field))
            .background(Look.tones.raised)
            .clickable(role = Role.Switch) { onChange(!on) }
            .heightIn(min = 58.dp)
            .padding(horizontal = Space.l, vertical = Space.s),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Column(Modifier.weight(1f).padding(end = Space.m)) {
            Text(text, style = MaterialTheme.typography.bodyLarge)
            if (supporting != null) Text(supporting, style = MaterialTheme.typography.bodySmall, color = Look.tones.inkSoft)
        }
        Switch(checked = on, onCheckedChange = null)
    }
}

/** A few choices with a word above them. They wrap, or scroll sideways as one [line]. */
@OptIn(ExperimentalLayoutApi::class)
@Composable
fun Choices(label: String?, modifier: Modifier = Modifier, line: Boolean = false, content: @Composable () -> Unit) {
    Column(modifier.fillMaxWidth(), verticalArrangement = Arrangement.spacedBy(Space.s)) {
        if (label != null) Text(label, style = MaterialTheme.typography.titleSmall, color = Look.tones.inkSoft)
        if (line) {
            Row(Modifier.horizontalScroll(rememberScrollState()), horizontalArrangement = Arrangement.spacedBy(Space.s)) { content() }
        } else {
            FlowRow(
                horizontalArrangement = Arrangement.spacedBy(Space.s),
                verticalArrangement = Arrangement.spacedBy(Space.s),
            ) { content() }
        }
    }
}

/** The bar that says what just happened and offers to take it back. */
@Composable
fun UndoBar(text: String, onUndo: () -> Unit, modifier: Modifier = Modifier) {
    Row(
        modifier
            .clip(CircleShape)
            .background(Look.tones.ink)
            .padding(start = 20.dp, end = 6.dp)
            .heightIn(min = 52.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Text(
            text,
            color = Look.tones.wash,
            style = MaterialTheme.typography.bodyMedium,
            maxLines = 2,
            overflow = TextOverflow.Ellipsis,
            modifier = Modifier.weight(1f, fill = false),
        )
        Box(
            Modifier.padding(start = Space.s).clip(CircleShape).clickable(role = Role.Button, onClick = onUndo).padding(horizontal = 14.dp, vertical = 11.dp),
        ) { Text(stringResource(R.string.shell_undo), color = Look.tones.soft, style = MaterialTheme.typography.labelLarge) }
    }
}
