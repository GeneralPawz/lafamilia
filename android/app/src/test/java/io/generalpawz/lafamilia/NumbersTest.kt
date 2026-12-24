package io.generalpawz.lafamilia

import io.generalpawz.lafamilia.ui.home.money
import io.generalpawz.lafamilia.ui.home.number
import io.generalpawz.lafamilia.ui.home.numberToEdit
import io.generalpawz.lafamilia.ui.home.typedNumber
import java.util.Locale
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Test

/** What stands in a field and what the app shows are read back as the same number. */
class NumbersTest {
    private val before = Locale.getDefault()

    @After
    fun back() = Locale.setDefault(before)

    @Test
    fun aNumberSurvivesBeingShownAndSaved() {
        for (locale in listOf(Locale.GERMANY, Locale.UK, Locale.forLanguageTag("de-CH"), Locale.FRANCE)) {
            Locale.setDefault(locale)
            for (value in listOf(0.0, 0.5, 1.5, 36.6, 1500.0, 12360.0, 1234567.25)) {
                assertEquals("$locale", value, typedNumber(numberToEdit(value, 3))!!, 0.0)
                assertEquals("$locale", value, typedNumber(number(value, 3))!!, 0.0)
            }
        }
    }

    @Test
    fun moneyHasCentsOrNone() {
        Locale.setDefault(Locale.GERMANY)
        assertEquals("89,90", money(89.9))
        assertEquals("20", money(20.0))
        assertEquals("1.200", money(1200.0))
    }
}
