package io.generalpawz.lafamilia.ui.health

import android.content.Context

/**
 * Where the Migraine page opens the quiet screen of a running attack. It
 * does nothing yet: the screen itself replaces this object.
 */
object QuietDoor {
    /** [key]: the running attack's `mig|vault|attack`, or `null` to look for one. */
    fun open(context: Context, key: String?) {}
}
