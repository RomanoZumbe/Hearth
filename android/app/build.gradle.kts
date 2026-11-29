plugins {
    id("com.android.application")
    id("org.jetbrains.kotlin.android")
}

// One version for all of Hearth (release plan): read from the workspace Cargo.toml
// ([workspace.package] version, set with tools/bump_version.sh). versionCode must grow with
// every release: major·10000 + minor·100 + patch (0.9.0 → 900).
val hearthVersion: String = run {
    val toml = rootProject.file("../Cargo.toml").readText()
    val section = toml.substringAfter("[workspace.package]", "").substringBefore("\n[")
    Regex("""(?m)^version\s*=\s*"([^"]+)"""").find(section)?.groupValues?.get(1)
        ?: error("no [workspace.package] version in ../Cargo.toml")
}
val hearthVersionCode: Int = hearthVersion.substringBefore('-').split('.').map { it.toInt() }
    .let { (major, minor, patch) -> major * 10000 + minor * 100 + patch }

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

    buildTypes {
        release {
            isMinifyEnabled = false
            // Signed with the debug key so the APK installs without extra setup (sideloading).
            signingConfig = signingConfigs.getByName("debug")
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
    implementation("com.squareup.okhttp3:okhttp:4.12.0")
    testImplementation("junit:junit:4.13.2")
    androidTestImplementation("androidx.test:runner:1.6.2")
    androidTestImplementation("androidx.test.ext:junit:1.2.1")
}
