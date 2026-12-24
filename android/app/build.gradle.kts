plugins {
    alias(libs.plugins.android.application)
    alias(libs.plugins.kotlin.compose)
}

android {
    namespace = "io.generalpawz.lafamilia"
    compileSdk { version = release(37) { minorApiLevel = 1 } }
    defaultConfig {
        applicationId = "io.generalpawz.lafamilia"
        minSdk = 28
        // From 37 on, Android asks the person before an app may reach the local
        // network, where the family's server often is; without asking,
        // connections there time out. That question comes first (#25).
        targetSdk = 36
        versionCode = 1
        versionName = "0.1.0"
        // Phones are arm64; the emulator of the CI is x86_64.
        ndk { abiFilters += listOf("arm64-v8a", "x86_64") }
    }
    buildTypes {
        debug {
            // Its own id, so a development build never replaces the family's
            // real app or touches its data.
            applicationIdSuffix = ".dev"
        }
    }
    buildFeatures {
        compose = true
        buildConfig = true
    }
    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_17
        targetCompatibility = JavaVersion.VERSION_17
    }
    // The colours and measures that `cargo xtask design` writes.
    sourceSets["main"].kotlin.directories += "src/generated/kotlin"
    testOptions {
        unitTests {
            isIncludeAndroidResources = true
            // The screens run on this machine's JVM with the core built for
            // this machine, and show the demo family.
            all {
                it.systemProperty("jna.library.path", rootDir.resolve("../target/debug").canonicalPath)
                it.systemProperty("lafamilia.demo", rootDir.resolve("../demo/family.json").canonicalPath)
                it.systemProperty("user.timezone", "Europe/Berlin")
                it.systemProperty("lafamilia.shots", layout.buildDirectory.dir("shots").get().asFile.path)
                it.systemProperty("robolectric.pixelCopyRenderMode", "hardware")
                it.systemProperty("roborazzi.test.record", "true")
                // Which screens to draw: a part of their names.
                it.systemProperty("lafamilia.only", providers.gradleProperty("shots").getOrElse(""))
                it.inputs.file(rootDir.resolve("../demo/family.json"))
                it.maxHeapSize = "3g"
            }
        }
    }
}

kotlin { compilerOptions { jvmTarget.set(org.jetbrains.kotlin.gradle.dsl.JvmTarget.JVM_17) } }

dependencies {
    implementation(project(":bridge"))
    implementation(platform(libs.compose.bom))
    implementation(libs.compose.material3)
    implementation(libs.compose.ui)
    implementation(libs.compose.icons)
    implementation(libs.activity.compose)
    implementation(libs.lifecycle.viewmodel.compose)
    implementation(libs.lifecycle.runtime.compose)
    implementation(libs.coroutines.android)
    implementation(libs.browser)
    implementation(libs.okhttp)
    implementation(libs.work.runtime)
    implementation(libs.zxing.embedded)
    implementation(libs.glance)
    implementation(libs.filament)
    implementation(libs.filament.gltfio)

    testImplementation(libs.junit)
    // The plain jar carries JNA's native part for desktop systems.
    testImplementation(libs.jna)
    testImplementation(libs.robolectric)
    testImplementation(libs.roborazzi)
    testImplementation(libs.roborazzi.compose)
    testImplementation(platform(libs.compose.bom))
    testImplementation(libs.compose.ui.test)
    debugImplementation(libs.compose.ui.test.manifest)
}
