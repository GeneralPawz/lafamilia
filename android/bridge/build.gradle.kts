// The Rust core as an Android library: the Kotlin bindings that UniFFI
// writes from the compiled core, and the core itself for each ABI. Both are
// put here by `make android`; nothing in this module is written by hand
// except its tests.
plugins {
    alias(libs.plugins.android.library)
}

android {
    namespace = "io.generalpawz.lafamilia.bridge"
    compileSdk { version = release(37) { minorApiLevel = 1 } }
    defaultConfig {
        minSdk = 28
        consumerProguardFiles("consumer-rules.pro")
    }
    sourceSets["main"].kotlin.directories += "src/generated/kotlin"
    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_17
        targetCompatibility = JavaVersion.VERSION_17
    }
    testOptions {
        unitTests.all {
            // The tests run on this machine's JVM against the core built for
            // this machine (`cargo build -p lafamilia-ffi`).
            it.systemProperty("jna.library.path", rootDir.resolve("../target/debug").canonicalPath)
        }
    }
}

kotlin { compilerOptions { jvmTarget.set(org.jetbrains.kotlin.gradle.dsl.JvmTarget.JVM_17) } }

dependencies {
    api(libs.coroutines.core)
    // As an Android archive, JNA carries its native part for every ABI.
    api(variantOf(libs.jna) { artifactType("aar") })

    testImplementation(libs.junit)
    // The plain jar carries the native part for desktop systems.
    testImplementation(libs.jna)
}

// The bindings and the core are built apart. An app whose core is older than
// its bindings builds, and ends as soon as it starts. This finds a function
// that is missing, not one whose parameters changed: `make android` builds both.
val checkCore = tasks.register("checkCore") {
    val bindings = fileTree("src/generated/kotlin")
    val cores = fileTree("src/main/jniLibs") { include("**/liblafamilia_ffi.so") }
    inputs.files(bindings, cores)
    doLast {
        val name = Regex("uniffi_lafamilia_core_(?:fn|checksum)_\\w+")
        val wanted = bindings.files.flatMap { file -> name.findAll(file.readText()).map { it.value } }.toSet()
        for (core in cores) {
            val missing = wanted - name.findAll(core.readText(Charsets.ISO_8859_1)).map { it.value }.toSet()
            if (missing.isNotEmpty()) throw GradleException("${core.parentFile.name}: the core is older than its bindings (no ${missing.first()}); run `make android`")
        }
    }
}
tasks.matching { it.name.startsWith("merge") && it.name.endsWith("JniLibFolders") }.configureEach { dependsOn(checkCore) }
