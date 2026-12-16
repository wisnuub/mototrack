import java.io.StringReader
import java.util.Properties

plugins {
    id("com.android.application")
    id("org.jetbrains.kotlin.android")
}

val repo = rootProject.layout.projectDirectory.dir("..")
fun text(path: String) = providers.fileContents(repo.file(path)).asText.orNull

// One version for server, web and app: the workspace Cargo.toml.
val appVersion = Regex("""(?m)^version = "(\d+)\.(\d+)\.(\d+)"""").find(text("Cargo.toml")!!)!!.destructured.toList()
val local = Properties().apply { text("android/local.properties")?.let { load(StringReader(it)) } }
// -Pserver=http://10.0.2.2:4100 points a debug build at a development server.
val server = providers.gradleProperty("server").getOrElse("https://ride.fortunamj.com")

android {
    namespace = "id.mototrack.app"
    compileSdk = 35
    ndkVersion = "28.2.13676358"

    defaultConfig {
        applicationId = "id.mototrack.app"
        minSdk = 28
        targetSdk = 35
        versionCode = appVersion.fold(0) { code, part -> code * 100 + part.toInt() }
        versionName = appVersion.joinToString(".")
        buildConfigField("String", "SERVER", "\"$server\"")
    }

    // The server only trusts phones running a build signed with this key, and
    // updates need it too. Losing it means every rider reinstalls.
    val store = local.getProperty("RELEASE_STORE_FILE")?.let { rootProject.file(it) }?.takeIf { it.exists() }
    signingConfigs {
        if (store != null) create("release") {
            storeFile = store
            storePassword = local.getProperty("RELEASE_STORE_PASSWORD")
            keyAlias = local.getProperty("RELEASE_KEY_ALIAS")
            keyPassword = local.getProperty("RELEASE_STORE_PASSWORD")
        }
    }
    buildTypes {
        release { signingConfig = signingConfigs.findByName("release") ?: signingConfigs.getByName("debug") }
    }

    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_17
        targetCompatibility = JavaVersion.VERSION_17
    }
    kotlinOptions { jvmTarget = "17" }
    buildFeatures { buildConfig = true }
    dependenciesInfo { includeInApk = false }
    // Compressed libraries: the APK is downloaded over mobile data.
    packaging { jniLibs { useLegacyPackaging = true } }
}

// The UI is the same bundle the website serves. Build it first with
// `trunk build --release` in crates/web.
val bundleWeb by tasks.registering(Sync::class) {
    from(repo.dir("dist"))
    exclude("*.apk", "app.json", ".well-known")
    into(layout.projectDirectory.dir("src/main/assets/www"))
    doFirst { check(repo.file("dist/index.html").asFile.exists()) { "Run `trunk build --release` in crates/web first" } }
}

// Rust core. Needs `cargo install cargo-ndk` and the rustup Android targets.
// -Pabis=x86_64 builds for the emulator only.
val buildRust by tasks.registering(Exec::class) {
    val abis = providers.gradleProperty("abis").getOrElse("arm64-v8a,armeabi-v7a").split(",")
    workingDir = repo.asFile
    environment("ANDROID_NDK_HOME", android.ndkDirectory.path)
    commandLine(
        listOf("cargo", "ndk") + abis.flatMap { listOf("-t", it) } +
            listOf("--platform", "28", "-o", "android/app/src/main/jniLibs", "build", "--release", "-p", "moto-device"),
    )
    doFirst { file("src/main/jniLibs").deleteRecursively() }
}

tasks.named("preBuild") { dependsOn(bundleWeb, buildRust) }
