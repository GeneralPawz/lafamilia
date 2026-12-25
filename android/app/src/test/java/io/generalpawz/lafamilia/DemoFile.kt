package io.generalpawz.lafamilia

import java.io.File

/** A file of `demo/`, from the folder itself. */
fun demoFile(name: String): ByteArray = File(System.getProperty("lafamilia.demo")!!).resolveSibling(name).readBytes()
