import java.net.URI
import java.util.Properties

plugins {
    alias(libs.plugins.android.application)
    alias(libs.plugins.kotlin.compose)
    alias(libs.plugins.kotlin.serialization)
}

// Your Navidrome server, from local.properties (never committed), e.g.
//   zotify.server=http://192.168.1.20:4533
// It prefills the login screen, and it's the one address allowed plain HTTP. Without it the
// login starts empty and every server needs HTTPS.
val localProperties = Properties().apply {
    providers.fileContents(rootProject.layout.projectDirectory.file("local.properties"))
        .asText.orNull?.let { load(it.reader()) }
}
val serverUrl = localProperties.getProperty("zotify.server", "").trim().trimEnd('/')
val serverHost = runCatching { URI(serverUrl).host }.getOrNull().orEmpty()

android {
    namespace = "com.madhava.zotify"
    compileSdk {
        version = release(37) {
            minorApiLevel = 2
        }
    }

    defaultConfig {
        applicationId = "com.madhava.zotify"
        minSdk = 31
        targetSdk = 37
        versionCode = 1
        versionName = "0.1.0"
        buildConfigField("String", "DEFAULT_SERVER_URL", "\"${serverUrl.replace("\"", "")}\"")
    }

    buildTypes {
        release {
            isMinifyEnabled = false
            // Signed with the debug key, so it installs over the debug build on the phone
            // (keeping the login and queue) and runs at full speed.
            signingConfig = signingConfigs.getByName("debug")
        }
    }

    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_17
        targetCompatibility = JavaVersion.VERSION_17
    }

    buildFeatures {
        compose = true
        buildConfig = true
    }
}

/** Writes res/xml/network_security_config.xml: plain HTTP only to [host] (if set), HTTPS for everything else. */
abstract class NetworkSecurityConfigTask : DefaultTask() {
    @get:Input abstract val host: Property<String>
    @get:OutputDirectory abstract val outputDir: DirectoryProperty

    @TaskAction
    fun write() {
        val server = host.get()
        val allowServer = if (server.isEmpty()) "" else """
            |    <!-- Plain HTTP only to your server (zotify.server); e.g. Tailscale already encrypts it. -->
            |    <domain-config cleartextTrafficPermitted="true">
            |        <domain includeSubdomains="false">$server</domain>
            |    </domain-config>
            |""".trimMargin()
        val file = outputDir.get().file("xml/network_security_config.xml").asFile
        file.parentFile.mkdirs()
        file.writeText(
            """
            |<?xml version="1.0" encoding="utf-8"?>
            |<network-security-config>
            |    <base-config cleartextTrafficPermitted="false" />
            |$allowServer</network-security-config>
            |""".trimMargin()
        )
    }
}

androidComponents {
    onVariants { variant ->
        val task = tasks.register<NetworkSecurityConfigTask>(
            "generate${variant.name.replaceFirstChar(Char::uppercase)}NetworkSecurityConfig"
        ) { host.set(serverHost) }
        variant.sources.res?.addGeneratedSourceDirectory(task, NetworkSecurityConfigTask::outputDir)
    }
}

dependencies {
    implementation(libs.androidx.core.ktx)
    implementation(libs.androidx.activity.compose)
    implementation(libs.androidx.lifecycle.viewmodel.compose)
    implementation(libs.androidx.lifecycle.runtime.compose)
    implementation(libs.androidx.datastore.preferences)

    implementation(platform(libs.compose.bom))
    implementation(libs.compose.ui)
    implementation(libs.compose.ui.graphics)
    implementation(libs.compose.material3)
    implementation(libs.compose.ui.tooling.preview)
    debugImplementation(libs.compose.ui.tooling)

    implementation(libs.media3.exoplayer)
    implementation(libs.media3.session)
    implementation(libs.media3.datasource.okhttp)

    implementation(libs.retrofit)
    implementation(libs.retrofit.kotlinx.serialization)
    implementation(libs.okhttp)
    implementation(libs.kotlinx.serialization.json)

    implementation(libs.coil.compose)
    implementation(libs.coil.network.okhttp)
}
