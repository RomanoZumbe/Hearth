plugins {
    id("com.android.application")
    id("org.jetbrains.kotlin.android")
}

// One version for all of Hearth (release plan): read from the workspace Cargo.toml
// ([workspace.package] version, set with tools/bump_version.sh). versionCode must grow with
// every release, release candidates included: (major·10000 + minor·100 + patch)·100, plus the
// candidate's number (0.9.0-rc.1 → 90001) or 99 for the release itself (0.9.0 → 90099).
val hearthVersion: String = run {
    val toml = rootProject.file("../Cargo.toml").readText()
    val section = toml.substringAfter("[workspace.package]", "").substringBefore("\n[")
    Regex("""(?m)^version\s*=\s*"([^"]+)"""").find(section)?.groupValues?.get(1)
        ?: error("no [workspace.package] version in ../Cargo.toml")
}
val hearthVersionCode: Int = run {
    val plain = hearthVersion.substringBefore('+')
    val base = plain.substringBefore('-').split('.').map { it.toInt() }
        .let { (major, minor, patch) -> major * 10000 + minor * 100 + patch }
    val pre = plain.substringAfter('-', "")
    // a release candidate ("rc.2", "beta.1"): its number (1–98); any other pre-release: 0
    val step = if (pre.isEmpty()) 99 else (pre.substringAfterLast('.').toIntOrNull()?.coerceIn(1, 98) ?: 0)
    base * 100 + step
}

// Release signing (CI): a keystore given through the environment (HEARTH_KEYSTORE: its file,
// HEARTH_KEYSTORE_PASSWORD, HEARTH_KEY_ALIAS, HEARTH_KEY_PASSWORD). Without them the release
// build is signed with the debug key, so the APK still installs by sideloading.
val releaseKeystore: String? = System.getenv("HEARTH_KEYSTORE")?.takeIf { it.isNotBlank() && File(it).exists() }

android {
    namespace = "local.hearth.android"
    compileSdk = 35

    defaultConfig {
        applicationId = "local.hearth.android"
        minSdk = 29 // Android 10: needed later for capturing phone audio
        targetSdk = 35
        versionCode = hearthVersionCode
        versionName = hearthVersion
        testInstrumentationRunner = "androidx.test.runner.AndroidJUnitRunner"
    }

    signingConfigs {
        if (releaseKeystore != null) {
            create("release") {
                storeFile = File(releaseKeystore)
                storePassword = System.getenv("HEARTH_KEYSTORE_PASSWORD")
                keyAlias = System.getenv("HEARTH_KEY_ALIAS")
                keyPassword = System.getenv("HEARTH_KEY_PASSWORD")
            }
        }
    }
    buildTypes {
        release {
            isMinifyEnabled = false
            // The release key when CI has one, else the debug key (installs by sideloading).
            signingConfig = signingConfigs.getByName(if (releaseKeystore != null) "release" else "debug")
        }
    }
    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_17
        targetCompatibility = JavaVersion.VERSION_17
    }
    kotlinOptions {
        jvmTarget = "17"
    }
}

dependencies {
    implementation("androidx.core:core-ktx:1.15.0")
    implementation("androidx.activity:activity-ktx:1.9.3")
    implementation("androidx.media3:media3-session:1.5.0")
    // playing on the phone itself (offline plan): the player, its cache, OkHttp underneath
    implementation("androidx.media3:media3-exoplayer:1.5.0")
    implementation("androidx.media3:media3-datasource-okhttp:1.5.0")
    implementation("androidx.media3:media3-database:1.5.0")
    implementation("com.squareup.okhttp3:okhttp:4.12.0")
    // access from away: in-app WireGuard (homenet), the WebView's proxy, QR import without camera permission
    implementation(project(":homenet"))
    implementation("androidx.webkit:webkit:1.12.1")
    implementation("com.google.android.gms:play-services-code-scanner:16.1.0")
    // Play services bring an old Fragment; activity results need 1.3 or newer
    implementation("androidx.fragment:fragment:1.8.5")
    testImplementation("junit:junit:4.13.2")
    testImplementation("org.json:json:20240303")
    testImplementation("org.jetbrains.kotlinx:kotlinx-coroutines-test:1.9.0")
    testImplementation("com.squareup.okhttp3:mockwebserver:4.12.0")
    androidTestImplementation("androidx.test:runner:1.6.2")
    androidTestImplementation("androidx.test.ext:junit:1.2.1")
}
