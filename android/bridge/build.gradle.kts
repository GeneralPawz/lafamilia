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
