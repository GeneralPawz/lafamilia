package io.generalpawz.lafamilia.ui.health

import android.content.Context
import android.graphics.Canvas
import android.graphics.Paint
import android.graphics.Typeface
import android.graphics.pdf.PdfDocument
import android.os.Bundle
import android.os.CancellationSignal
import android.os.ParcelFileDescriptor
import android.print.PageRange
import android.print.PrintAttributes
import android.print.PrintDocumentAdapter
import android.print.PrintDocumentInfo
import android.print.PrintManager
import android.print.pdf.PrintedPdfDocument
import android.text.Layout
import android.text.StaticLayout
import android.text.TextPaint
import io.generalpawz.lafamilia.R
import io.generalpawz.lafamilia.core.Effect
import io.generalpawz.lafamilia.core.MigraineReport
import io.generalpawz.lafamilia.core.Pain
import io.generalpawz.lafamilia.core.Said
import io.generalpawz.lafamilia.core.Side
import io.generalpawz.lafamilia.ui.home.number
import java.io.FileOutputStream
import java.time.Instant
import java.time.LocalDate
import java.time.YearMonth
import java.time.ZoneId
import java.time.format.DateTimeFormatter
import java.time.format.FormatStyle

/** Prints the recovery key on one page. It goes to the printer the person picks, and nowhere else. */
internal fun print(context: Context, title: String, text: String, groups: List<String>) {
    val from = context.activity() ?: return
    val printer = from.getSystemService(PrintManager::class.java)
    printer.print(title, object : PrintDocumentAdapter() {
        private var attributes: PrintAttributes? = null

        override fun onLayout(old: PrintAttributes?, new: PrintAttributes, cancel: CancellationSignal, answer: LayoutResultCallback, extras: Bundle?) {
            attributes = new
            if (cancel.isCanceled) {
                answer.onLayoutCancelled()
                return
            }
            val info = PrintDocumentInfo.Builder("la-familia.pdf").setContentType(PrintDocumentInfo.CONTENT_TYPE_DOCUMENT).setPageCount(1).build()
            answer.onLayoutFinished(info, new != old)
        }

        override fun onWrite(pages: Array<out PageRange>, to: ParcelFileDescriptor, cancel: CancellationSignal, answer: WriteResultCallback) {
            val document = PrintedPdfDocument(from, attributes ?: return answer.onWriteFailed(null))
            try {
                draw(document, title, text, groups)
                FileOutputStream(to.fileDescriptor).use(document::writeTo)
                answer.onWriteFinished(arrayOf(PageRange.ALL_PAGES))
            } catch (e: java.io.IOException) {
                answer.onWriteFailed(e.message)
            } finally {
                document.close()
            }
        }
    }, null)
}

private fun draw(document: PrintedPdfDocument, title: String, text: String, groups: List<String>) {
    val page: PdfDocument.Page = document.startPage(0)
    val area = document.pageContentRect
    val canvas = page.canvas
    val left = area.left + 40f
    var y = area.top + 70f
    canvas.drawText(title, left, y, Paint(Paint.ANTI_ALIAS_FLAG).apply { textSize = 24f; typeface = Typeface.DEFAULT_BOLD })
    y += 24f
    val body = TextPaint(Paint.ANTI_ALIAS_FLAG).apply { textSize = 12f }
    val lines = StaticLayout.Builder.obtain(text, 0, text.length, body, area.width() - 80).setAlignment(Layout.Alignment.ALIGN_NORMAL).setLineSpacing(3f, 1f).build()
    canvas.save()
    canvas.translate(left, y)
    lines.draw(canvas)
    canvas.restore()
    y += lines.height + 50f
    val code = Paint(Paint.ANTI_ALIAS_FLAG).apply { textSize = 26f; typeface = Typeface.MONOSPACE }
    for (line in groups.chunked(4)) {
        canvas.drawText(line.joinToString("  "), left, y, code)
        y += 42f
    }
    document.finishPage(page)
}

// --- the migraine summary for the practice --------------------------------------------

private const val MARGIN = 40f

/** What a page of the summary is made of: drawing steps, so that the page count is known before the first is drawn. */
private class Pages(val width: Float, val height: Float) {
    val pages = mutableListOf(mutableListOf<(Canvas) -> Unit>())
    var y = MARGIN
    private val bottom get() = height - MARGIN - 16f
    val inner get() = width - 2 * MARGIN

    fun room(needed: Float): Boolean {
        if (y + needed <= bottom || y == MARGIN) return false
        pages.add(mutableListOf())
        y = MARGIN
        return true
    }

    fun gap(by: Float) {
        y += by
    }

    fun text(text: String, paint: TextPaint, after: Float = 0f) {
        val lines = block(text, paint, inner)
        room(lines.height.toFloat())
        val at = y
        pages.last().add { canvas -> put(canvas, lines, MARGIN, at) }
        y += lines.height + after
    }

    /** Rows of cells in columns; the head is drawn again on every page. */
    fun table(designed: List<Float>, head: List<String>, rows: List<List<String>>, plain: TextPaint, bold: TextPaint, strong: Set<Int> = emptySet()) {
        // The columns are drawn for the width of an A4 sheet and fitted to the one that was chosen, so nothing falls off a smaller one.
        val widths = designed.map { it * inner / designed.sum() }
        fun row(cells: List<String>, paint: TextPaint, rule: Boolean) {
            val blocks = cells.mapIndexed { i, cell -> block(cell, if (i in strong && !rule) bold else paint, widths[i] - 6f) }
            val high = blocks.maxOf { it.height }.toFloat() + 5f
            if (room(high + 20f) && head.isNotEmpty()) row(head, bold, true)
            val at = y
            pages.last().add { canvas ->
                var x = MARGIN
                blocks.forEachIndexed { i, lines ->
                    put(canvas, lines, x, at + 2.5f)
                    x += widths[i]
                }
                canvas.drawLine(MARGIN, at + high, MARGIN + widths.sum(), at + high, Paint().apply { color = if (rule) 0xFF444444.toInt() else 0xFFCCCCCC.toInt(); strokeWidth = if (rule) 0.8f else 0.4f })
            }
            y += high
        }
        if (head.isNotEmpty()) row(head, bold, true)
        for (cells in rows) row(cells, plain, false)
    }

    private fun block(text: String, paint: TextPaint, wide: Float): StaticLayout =
        StaticLayout.Builder.obtain(text, 0, text.length, paint, wide.toInt()).setLineSpacing(1.5f, 1f).build()

    private fun put(canvas: Canvas, lines: StaticLayout, x: Float, y: Float) {
        canvas.save()
        canvas.translate(x, y)
        lines.draw(canvas)
        canvas.restore()
    }
}

private fun paper(size: Float, bold: Boolean = false, grey: Boolean = false) = TextPaint(Paint.ANTI_ALIAS_FLAG).apply {
    textSize = size
    typeface = if (bold) Typeface.DEFAULT_BOLD else Typeface.DEFAULT
    color = if (grey) 0xFF555555.toInt() else 0xFF000000.toInt()
}

/**
 * The pages of the migraine summary for a sheet of [width] by [height]
 * points, each a way to draw itself. Everything on it comes from the
 * report, which is of the diary alone; a field with nothing in it is left
 * empty, and the header says that empty means "not noted".
 */
internal fun migrainePages(context: Context, report: MigraineReport, name: String, width: Float, height: Float): List<(Canvas) -> Unit> {
    val out = Pages(width, height)
    val date = DateTimeFormatter.ofLocalizedDate(FormatStyle.MEDIUM)
    val clock = DateTimeFormatter.ofLocalizedTime(FormatStyle.SHORT)
    fun s(id: Int, vararg with: String) = context.getString(id, *with)
    fun day(text: String) = LocalDate.parse(text).format(date)
    fun count(value: UInt) = number(value.toDouble(), 0)
    val body = paper(9.5f)
    val bold = paper(9.5f, bold = true)
    val small = paper(8f, grey = true)
    val heading = paper(12.5f, bold = true)

    out.text(s(R.string.health_migraine_paper_title), paper(20f, bold = true), after = 2f)
    out.text(s(R.string.health_migraine_paper_person, name, day(report.from), day(report.to)) + ". " + s(R.string.health_migraine_paper_made, day(report.madeOn)), body, after = 8f)
    out.text(s(R.string.health_migraine_paper_header), body, after = 10f)

    val figures = buildList {
        add(s(R.string.health_migraine_paper_attacks) to count(report.attacks))
        add(s(R.string.health_migraine_paper_headache_days) to count(report.headacheDays))
        add(s(R.string.health_migraine_paper_migraine_days) to count(report.migraineDays))
        add(s(R.string.health_migraine_paper_pill_days) to count(report.painkillerDays))
        report.medianMinutes?.let { add(s(R.string.health_migraine_paper_usual) to minutesWords(context, it.toInt())) }
        if (report.withoutEnd > 0u) add(s(R.string.health_migraine_paper_without_end) to count(report.withoutEnd))
        if (report.endUnknown > 0u) add(s(R.string.health_migraine_paper_end_unknown) to count(report.endUnknown))
    }
    out.table(listOf(300f, 215f), emptyList(), figures.map { listOf(it.first, it.second) }, body, bold, strong = setOf(1))
    out.gap(6f)
    out.text(s(R.string.health_migraine_paper_counted), small)
    out.text(s(R.string.health_migraine_paper_scale), small)
    out.text(s(R.string.health_migraine_notice) + " " + s(R.string.health_unreviewed), small, after = 12f)

    out.text(s(R.string.health_migraine_paper_months), heading, after = 4f)
    out.table(
        listOf(150f, 70f, 90f, 80f, 125f),
        listOf(R.string.health_migraine_paper_month, R.string.health_migraine_paper_attacks, R.string.health_migraine_paper_headache_days, R.string.health_migraine_paper_migraine_days, R.string.health_migraine_paper_pill_days).map { s(it) },
        report.months.map { month ->
            val name = YearMonth.of(month.year, month.month.toInt()).format(DateTimeFormatter.ofPattern("LLLL y")).replaceFirstChar { it.titlecase() }
            val label = month.sinceDay?.let { "$name, " + s(R.string.health_migraine_paper_from_day, it.toString()) } ?: name
            listOf(label, count(month.attacks), count(month.headacheDays), count(month.migraineDays), count(month.painkillerDays))
        },
        body, bold,
    )
    out.gap(12f)

    if (report.medicines.isNotEmpty()) {
        out.text(s(R.string.health_migraine_paper_medicines), heading, after = 4f)
        out.table(
            listOf(150f, 45f, 45f, 75f, 70f, 60f, 70f),
            listOf(R.string.health_migraine_paper_medicines, R.string.health_migraine_paper_days, R.string.health_migraine_paper_doses, R.string.health_migraine_paper_answered, R.string.health_migraine_paper_free, R.string.health_migraine_paper_better, R.string.health_migraine_paper_none).map { s(it) },
            report.medicines.map { each ->
                listOf(each.name.ifEmpty { s(R.string.health_migraine_paper_no_name) }, count(each.days), count(each.doses), "${each.effects.answered} / ${each.effects.alone}", count(each.effects.free), count(each.effects.better), count(each.effects.none))
            },
            body, bold,
        )
        out.text(s(R.string.health_migraine_paper_effects_note), small, after = 12f)
    }

    out.text(s(R.string.health_migraine_paper_all), heading, after = 4f)
    if (report.lines.isEmpty()) {
        out.text(s(R.string.health_migraine_paper_none_in), body)
    } else {
        out.table(
            listOf(98f, 62f, 78f, 112f, 165f),
            listOf(R.string.health_migraine_paper_when, R.string.health_migraine_paper_length, R.string.health_migraine_paper_strength, R.string.health_migraine_paper_with, R.string.health_migraine_paper_medicines).map { s(it) },
            report.lines.map { line ->
                val zone = ZoneId.of(line.zone)
                val from = Instant.ofEpochMilli(line.start).atZone(zone)
                val until = line.end?.let { Instant.ofEpochMilli(it).atZone(zone) }
                val when_ = buildList {
                    add(from.format(date))
                    val over = until?.let { it.format(clock) + if (it.toLocalDate() != from.toLocalDate()) " (" + it.format(DateTimeFormatter.ofLocalizedDate(FormatStyle.SHORT)) + ")" else "" }
                    add(if (over != null) s(R.string.health_migraine_paper_until, from.format(clock), over) else from.format(clock))
                    line.cycleDay?.let { add(s(R.string.health_migraine_paper_cycle, it.toString())) }
                }
                val length = line.minutes?.let { minutesWords(context, it.toInt()) } ?: s(if (line.endUnknown) R.string.health_migraine_end_unknown_row else R.string.health_migraine_paper_open_end)
                val strength = listOfNotNull(
                    paperPain(context, line.pain), paperSide(context, line.side), s(R.string.health_migraine_paper_other).takeIf { line.headacheOnly },
                )
                val with = buildList {
                    val marks = listOf(line.aura to R.string.health_migraine_paper_aura, line.nausea to R.string.health_migraine_paper_nausea, line.light to R.string.health_migraine_paper_light, line.sound to R.string.health_migraine_paper_sound)
                    add(marks.filter { it.first == Said.YES }.joinToString(", ") { s(it.second) })
                    // A "no" was an answer: it is not the same as an empty field, which the header calls not noted.
                    marks.filter { it.first == Said.NO }.takeIf { it.isNotEmpty() }?.let { add(s(R.string.health_migraine_paper_said_no, it.joinToString(", ") { mark -> s(mark.second) })) }
                    if (line.triggers.isNotEmpty()) add(s(R.string.health_migraine_paper_triggers) + ": " + line.triggers.joinToString(", ") { healthText(context, "migraine_trigger", it) })
                    if (line.note.isNotEmpty()) add(s(R.string.health_migraine_paper_note, line.note))
                }.filter { it.isNotEmpty() }
                val doses = line.doses.map { dose ->
                    val at = Instant.ofEpochMilli(dose.at).atZone(ZoneId.of(dose.zone))
                    listOfNotNull(listOf(dose.name, dose.dose).filter { it.isNotEmpty() }.joinToString(" ").ifEmpty { s(R.string.health_migraine_paper_no_name) }, at.format(clock), paperEffect(context, dose.effect)).joinToString(", ")
                }
                listOf(when_.joinToString("\n"), length, strength.joinToString("\n"), with.joinToString("\n"), doses.joinToString("\n"))
            },
            body, bold,
        )
    }
    val steps = out.pages.map { it.toList() }
    return steps.mapIndexed { index, ops ->
        { canvas: Canvas ->
            ops.forEach { it(canvas) }
            val footer = s(R.string.app_name) + ", " + s(R.string.health_migraine_paper_page, (index + 1).toString(), steps.size.toString())
            canvas.drawText(footer, width - MARGIN - small.measureText(footer), height - MARGIN + 6f, small)
        }
    }
}

private fun minutesWords(context: Context, minutes: Int): String =
    if (minutes < 60) context.getString(R.string.health_minutes, minutes.toString()) else context.getString(R.string.health_hours, (minutes / 60).toString(), "%02d".format(minutes % 60))

private fun paperPain(context: Context, pain: Pain): String? = when (pain) {
    Pain.NOT_SAID -> null
    Pain.NONE -> context.getString(R.string.health_migraine_pain_none)
    Pain.MILD -> context.getString(R.string.health_migraine_pain_mild)
    Pain.MODERATE -> context.getString(R.string.health_migraine_pain_moderate)
    Pain.SEVERE -> context.getString(R.string.health_migraine_pain_severe)
}

private fun paperSide(context: Context, side: Side): String? = when (side) {
    Side.NOT_SAID -> null
    Side.LEFT -> context.getString(R.string.health_migraine_side_left)
    Side.RIGHT -> context.getString(R.string.health_migraine_side_right)
    Side.BOTH -> context.getString(R.string.health_migraine_side_both)
}

private fun paperEffect(context: Context, effect: Effect): String? = when (effect) {
    Effect.NOT_SAID -> null
    Effect.FREE -> context.getString(R.string.health_migraine_effect_free)
    Effect.BETTER -> context.getString(R.string.health_migraine_effect_better)
    Effect.NONE -> context.getString(R.string.health_migraine_effect_none)
}

/** Prints the summary for the practice. The job is called "La Familia": a print queue shows its name, and it must say nothing about health. */
internal fun printMigraine(context: Context, report: MigraineReport, name: String) {
    val from = context.activity() ?: return
    val printer = from.getSystemService(PrintManager::class.java)
    printer.print(context.getString(R.string.app_name), object : PrintDocumentAdapter() {
        private var pages: List<(Canvas) -> Unit> = emptyList()
        private var size: PrintAttributes.MediaSize = PrintAttributes.MediaSize.ISO_A4

        override fun onLayout(old: PrintAttributes?, new: PrintAttributes, cancel: CancellationSignal, answer: LayoutResultCallback, extras: Bundle?) {
            if (cancel.isCanceled) {
                answer.onLayoutCancelled()
                return
            }
            size = new.mediaSize ?: PrintAttributes.MediaSize.ISO_A4
            // Mils are a thousandth of an inch, a point a seventy-second.
            pages = migrainePages(context, report, name, size.widthMils * 72f / 1000f, size.heightMils * 72f / 1000f)
            val info = PrintDocumentInfo.Builder("la-familia.pdf").setContentType(PrintDocumentInfo.CONTENT_TYPE_DOCUMENT).setPageCount(pages.size).build()
            answer.onLayoutFinished(info, new != old)
        }

        override fun onWrite(range: Array<out PageRange>, to: ParcelFileDescriptor, cancel: CancellationSignal, answer: WriteResultCallback) {
            val document = PdfDocument()
            try {
                pages.forEachIndexed { index, draw ->
                    val page = document.startPage(PdfDocument.PageInfo.Builder((size.widthMils * 72 / 1000), (size.heightMils * 72 / 1000), index + 1).create())
                    draw(page.canvas)
                    document.finishPage(page)
                }
                FileOutputStream(to.fileDescriptor).use(document::writeTo)
                answer.onWriteFinished(arrayOf(PageRange.ALL_PAGES))
            } catch (e: java.io.IOException) {
                answer.onWriteFailed(e.message)
            } finally {
                document.close()
            }
        }
    }, null)
}
