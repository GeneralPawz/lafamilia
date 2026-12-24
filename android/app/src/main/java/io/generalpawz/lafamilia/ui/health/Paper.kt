package io.generalpawz.lafamilia.ui.health

import android.content.Context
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
import java.io.FileOutputStream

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
