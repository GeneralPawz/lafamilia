package io.generalpawz.lafamilia.ui.kit

import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.compose.runtime.Composable
import com.journeyapps.barcodescanner.ScanContract
import com.journeyapps.barcodescanner.ScanOptions

/** The camera as a reader of codes: call what comes back to open it. [onCode] gets the text of the code. */
@Composable
fun rememberScanner(prompt: String, onlyQr: Boolean = false, onCode: (String) -> Unit): () -> Unit {
    val launcher = rememberLauncherForActivityResult(ScanContract()) { result -> result.contents?.let(onCode) }
    return {
        launcher.launch(
            ScanOptions()
                .apply { if (onlyQr) setDesiredBarcodeFormats(ScanOptions.QR_CODE) }
                .setPrompt(prompt)
                .setBeepEnabled(false)
                .setOrientationLocked(false),
        )
    }
}
