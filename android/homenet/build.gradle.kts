import javax.inject.Inject

plugins {
    id("com.android.library")
    id("org.jetbrains.kotlin.android")
}

// In-app WireGuard ("Access from away"): wireguard-go on a gVisor userspace network stack,
// built with gomobile (go/ → build/gomobile), reached through an authenticated SOCKS5 proxy on
// 127.0.0.1. No VpnService. App-neutral (the same module as in Haven's phone app, copied):
// config parsing, encrypted storage, reachability (direct / tunnel / offline), OkHttp
// SocketFactory + Dns routing only the home addresses through the tunnel.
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

    kotlinOptions {
        jvmTarget = "17"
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
    api("com.squareup.okhttp3:okhttp:4.12.0")
    api("org.jetbrains.kotlinx:kotlinx-coroutines-android:1.9.0")

    testImplementation("junit:junit:4.13.2")
    testImplementation("org.jetbrains.kotlinx:kotlinx-coroutines-test:1.9.0")
    testImplementation("com.squareup.okhttp3:mockwebserver:4.12.0")

    androidTestImplementation("androidx.test:runner:1.6.2")
    androidTestImplementation("androidx.test.ext:junit:1.2.1")
    androidTestImplementation("org.jetbrains.kotlinx:kotlinx-coroutines-test:1.9.0")
}
