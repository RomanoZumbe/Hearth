import javax.inject.Inject

plugins {
    id("com.android.library")
}

// AGP 9 brings Kotlin along, AGP 8 (Hearth) needs the plugin of the app's build.
if (com.android.Version.ANDROID_GRADLE_PLUGIN_VERSION.substringBefore('.').toInt() < 9) {
    apply(plugin = "org.jetbrains.kotlin.android")
}
tasks.withType<org.jetbrains.kotlin.gradle.tasks.KotlinJvmCompile>().configureEach {
    compilerOptions.jvmTarget.set(org.jetbrains.kotlin.gradle.dsl.JvmTarget.JVM_17)
}

// In-app WireGuard: wireguard-go on a gVisor userspace network stack, built with gomobile (go/ →
// build/gomobile), reached through an authenticated SOCKS5 proxy on 127.0.0.1. No VpnService.
// Nothing app-specific in here, see README.md.
android {
    namespace = "de.romanozumbe.homenet"
    compileSdk = 35

    defaultConfig {
        minSdk = 26
        consumerProguardFiles("consumer-rules.pro")
        // Emulator test through a local WireGuard peer (go/cmd/testpeer), see TunnelOnDeviceTest.
        testInstrumentationRunner = "androidx.test.runner.AndroidJUnitRunner"
    }

    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_17
        targetCompatibility = JavaVersion.VERSION_17
    }

    lint {
        abortOnError = true
        disable += setOf("NewerVersionAvailable", "AndroidGradlePluginVersion", "GradleDependency")
    }
}

/** Runs build-go.sh (gomobile bind) and unpacks the AAR into a classes jar and jniLibs. */
@CacheableTask
abstract class GoMobileTask : DefaultTask() {
    @get:InputDirectory
    @get:PathSensitive(PathSensitivity.RELATIVE)
    abstract val goDir: DirectoryProperty

    @get:InputFile
    @get:PathSensitive(PathSensitivity.RELATIVE)
    abstract val script: RegularFileProperty

    @get:OutputFile
    abstract val classesJar: RegularFileProperty

    @get:OutputDirectory
    abstract val jniDir: DirectoryProperty

    @get:Inject
    abstract val exec: ExecOperations

    @get:Inject
    abstract val fs: FileSystemOperations

    @get:Inject
    abstract val archives: ArchiveOperations

    @TaskAction
    fun run() {
        val work = temporaryDir
        val aar = File(work, "wgnet.aar")
        exec.exec { commandLine(script.get().asFile.absolutePath, aar.absolutePath) }
        fs.sync {
            from(archives.zipTree(aar)) { include("jni/**"); eachFile { path = path.removePrefix("jni/") } ; includeEmptyDirs = false }
            into(jniDir)
        }
        fs.copy {
            from(archives.zipTree(aar)) { include("classes.jar") }
            into(classesJar.get().asFile.parentFile)
        }
    }
}

val goMobile = tasks.register<GoMobileTask>("goMobile") {
    goDir.set(layout.projectDirectory.dir("go"))
    script.set(layout.projectDirectory.file("build-go.sh"))
    classesJar.set(layout.buildDirectory.file("gomobile/classes.jar"))
    jniDir.set(layout.buildDirectory.dir("gomobile/jni"))
}

androidComponents {
    onVariants { variant ->
        variant.sources.jniLibs?.addGeneratedSourceDirectory(goMobile, GoMobileTask::jniDir)
    }
}

dependencies {
    api(files(layout.buildDirectory.file("gomobile/classes.jar")).builtBy(goMobile))
    // The oldest versions in use; an app with newer ones wins. The tests run against OkHttp 5.
    api("com.squareup.okhttp3:okhttp:4.12.0")
    api("org.jetbrains.kotlinx:kotlinx-coroutines-android:1.9.0")

    testImplementation("junit:junit:4.13.2")
    testImplementation("org.jetbrains.kotlinx:kotlinx-coroutines-test:1.9.0")
    testImplementation("com.squareup.okhttp3:mockwebserver3:5.5.1")
    testImplementation("org.json:json:20250517")

    androidTestImplementation("androidx.test:runner:1.6.2")
    androidTestImplementation("androidx.test.ext:junit:1.2.1")
    androidTestImplementation("org.jetbrains.kotlinx:kotlinx-coroutines-test:1.9.0")
}
