package io.generalpawz.lafamilia.ui.home

import android.content.Context
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.background
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.KeyboardArrowDown
import androidx.compose.material.icons.filled.KeyboardArrowUp
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.draw.clip
import io.generalpawz.lafamilia.core.readTypedNumber
import io.generalpawz.lafamilia.R
import io.generalpawz.lafamilia.ui.kit.Look
import java.text.NumberFormat

/** A storey's name: the ground floor, or counted up or down from it. */
@Composable
fun levelName(level: Int): String = when {
    level == 0 -> stringResource(R.string.home_level_ground)
    level > 0 -> stringResource(R.string.home_level_upper, level.toString())
    else -> stringResource(R.string.home_level_lower, (-level).toString())
}

/** A text of the home module by the id the core uses: `home_<group>_<id>`. */
fun homeText(context: Context, group: String, id: String): String {
    val resource = context.resources.getIdentifier("home_${group}_$id", "string", context.packageName)
    return if (resource != 0) context.getString(resource) else id
}

/** A number as people here write it, with at most [digits] after the point. */
fun number(value: Double, digits: Int = 2): String =
    NumberFormat.getNumberInstance().apply { maximumFractionDigits = digits }.format(value)

/** The same to fill a field with: no `1.500`, which somebody may edit into `1.50`. */
fun numberToEdit(value: Double, digits: Int = 2): String =
    NumberFormat.getNumberInstance().apply { maximumFractionDigits = digits; isGroupingUsed = false }.format(value)

/** An amount of money: `20` or `89,90`. */
fun money(value: Double): String =
    NumberFormat.getNumberInstance().apply {
        maximumFractionDigits = 2
        minimumFractionDigits = if (Math.round(value * 100) % 100 == 0L) 0 else 2
    }.format(value)

/** What somebody typed into a field for a number, read in the phone's language. */
fun typedNumber(text: String): Double? =
    readTypedNumber(text, java.text.DecimalFormatSymbols.getInstance().decimalSeparator == ',')

/** Steps through the storeys. */
@Composable
fun LevelStepper(level: Int, onChange: (Int) -> Unit, modifier: Modifier = Modifier) {
    val tones = Look.tones
    Row(modifier.clip(CircleShape).background(tones.surface), verticalAlignment = Alignment.CenterVertically) {
        IconButton(onClick = { onChange(level - 1) }, enabled = level > -3) {
            Icon(Icons.Filled.KeyboardArrowDown, contentDescription = stringResource(R.string.home_level_down))
        }
        Text(levelName(level), style = MaterialTheme.typography.labelLarge)
        IconButton(onClick = { onChange(level + 1) }, enabled = level < 9) {
            Icon(Icons.Filled.KeyboardArrowUp, contentDescription = stringResource(R.string.home_level_up))
        }
    }
}
