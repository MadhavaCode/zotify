import org.jetbrains.compose.desktop.application.dsl.AotMode
import java.net.URI
import java.util.Properties
import org.jetbrains.compose.desktop.application.dsl.TargetFormat

plugins {
    alias(libs.plugins.kotlin.jvm)
    alias(libs.plugins.kotlin.compose)
    alias(libs.plugins.kotlin.serialization)
    alias(libs.plugins.compose)
}

// Your Navidrome server, from local.properties (never committed), e.g.
//   zotify.server=http://192.168.1.20:4533
// It prefills the login screen. Without it the login starts empty.
val localProperties = Properties().apply {
    providers.fileContents(layout.projectDirectory.file("local.properties"))
        .asText.orNull?.let { load(it.reader()) }
}
val serverUrl = localProperties.getProperty("zotify.server", "").trim().trimEnd('/')
    .takeIf { runCatching { URI(it).host }.getOrNull() != null }.orEmpty()

kotlin {
    jvmToolchain(21)
}

/** Writes BuildConfig.kt: the login prefill, like the Android app's BuildConfig field. */
abstract class BuildConfigTask : DefaultTask() {
    @get:Input abstract val server: Property<String>
    @get:Input abstract val version: Property<String>
    @get:OutputDirectory abstract val outputDir: DirectoryProperty

    @TaskAction
    fun write() {
        val file = outputDir.get().file("com/madhava/zotify/BuildConfig.kt").asFile
        file.parentFile.mkdirs()
        file.writeText(
            """
            |package com.madhava.zotify
            |
            |object BuildConfig {
            |    const val DEFAULT_SERVER_URL = "${server.get().replace("\"", "")}"
            |    const val VERSION = "${version.get()}"
            |}
            |""".trimMargin()
        )
    }
}

val appVersion = "0.1.0"
val generateBuildConfig = tasks.register<BuildConfigTask>("generateBuildConfig") {
    server.set(serverUrl)
    version.set(appVersion)
    outputDir.set(layout.buildDirectory.dir("generated/buildconfig"))
}
sourceSets.main { kotlin.srcDir(generateBuildConfig) }

dependencies {
    implementation(compose.desktop.currentOs)
    implementation(libs.compose.material3)
    implementation(libs.lifecycle.viewmodel.compose)
    implementation(libs.lifecycle.runtime.compose)
    implementation(libs.coroutines.swing)
    implementation(libs.datastore.preferences.core)

    implementation(libs.retrofit)
    implementation(libs.retrofit.kotlinx.serialization)
    implementation(libs.okhttp)
    implementation(libs.kotlinx.serialization.json)

    implementation(libs.coil.compose)
    implementation(libs.coil.network.okhttp)

    implementation(libs.jna)
    implementation(libs.dbus.java.core)
    implementation(libs.dbus.java.transport)
}

compose.desktop {
    application {
        mainClass = "com.madhava.zotify.MainKt"
        // A small, steady footprint: one simple GC that hands memory back when the heap shrinks,
        // and a heap that starts small (the default starts at 1/64 of RAM and keeps it). Covers
        // and the UI live in Skia's native memory, not this heap. The JIT stays the default one:
        // measured 2026-12-06, C1 alone saved 33 MB but drew each frame slower (5.4 % CPU playing
        // with the window open, against 4.6 %).
        jvmArgs += listOf(
            "-XX:+UseSerialGC",
            "-Xms16m",
            "-Xmx384m",
            "-XX:MinHeapFreeRatio=10",
            "-XX:MaxHeapFreeRatio=30",
            "-XX:ReservedCodeCacheSize=64m",
            "-Dfile.encoding=UTF-8",
            // Lets the window carry the class name "zotify" (see useWindowClass in Main.kt).
            "--add-opens=java.desktop/sun.awt.X11=ALL-UNNAMED",
        )
        nativeDistributions {
            targetFormats(TargetFormat.AppImage)
            packageName = "zotify-desktop"
            packageVersion = appVersion
            description = "Zotify music player"
            // jdk.security.auth: D-Bus login. jdk.crypto.ec: TLS for https servers (its own module on JDK 21).
            modules("java.instrument", "java.management", "java.naming", "java.sql", "jdk.unsupported", "jdk.security.auth", "jdk.crypto.ec")
            linux {
                iconFile.set(project.file("src/main/resources/icon.png"))
            }
        }
        // Class data sharing: the classes Zotify uses are archived at build time (a short
        // training run, see trainingRun in Main.kt) and mapped from that file on every start:
        // faster starts, ~50 MB of class data as shareable file memory instead of private
        // memory, and nothing written when Zotify quits. (The "auto" mode wrote the archive at
        // the first quit after an install; once that quit never finished, leaving a stray copy.)
        buildTypes.release.aot {
            mode = AotMode.AppCdsPrebuild
        }
        buildTypes.release.proguard {
            // Shrinking is tried in the optimisation pass, once every screen exists to check.
            isEnabled.set(false)
        }
    }
}

// A development tool (src/test, never in the app): runs the real UI offscreen, driven by a
// file of commands, and saves screenshots. See UiTour.kt.
tasks.register<JavaExec>("uiTour") {
    classpath = sourceSets.test.get().runtimeClasspath
    mainClass.set("com.madhava.zotify.UiTourKt")
    args(
        providers.gradleProperty("tour").getOrElse("tour.txt"),
        providers.gradleProperty("shots").getOrElse(layout.buildDirectory.dir("tour").get().asFile.path),
    )
    environment("ZOTIFY_TEST_VOLUME", "0")
    // Small caps, so a runaway tour fails on its own instead of filling the laptop's memory.
    jvmArgs("-Xmx1g", "-XX:MaxDirectMemorySize=512m")
    javaLauncher.set(javaToolchains.launcherFor { languageVersion.set(JavaLanguageVersion.of(21)) })
}

// Shared playback, end to end against your server (see src/test/.../SyncTest.kt). Close the app first.
tasks.register<JavaExec>("syncTest") {
    classpath = sourceSets.test.get().runtimeClasspath
    mainClass.set("com.madhava.zotify.SyncTestKt")
    jvmArgs("-Xmx512m", "-Djava.awt.headless=true")
    javaLauncher.set(javaToolchains.launcherFor { languageVersion.set(JavaLanguageVersion.of(21)) })
}
