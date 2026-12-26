plugins {
    id("com.android.application")
    // The Flutter Gradle Plugin must be applied after the Android and Kotlin Gradle plugins.
    id("dev.flutter.flutter-gradle-plugin")
}

android {
    namespace = "io.github.majvax.hawk"
    compileSdk = flutter.compileSdkVersion
    ndkVersion = flutter.ndkVersion

    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_17
        targetCompatibility = JavaVersion.VERSION_17
    }

    defaultConfig {
        applicationId = "io.github.majvax.hawk"
        // Android 8, for its audio API (app/rust/src/sound/android.rs).
        minSdk = maxOf(26, flutter.minSdkVersion)
        targetSdk = flutter.targetSdkVersion
        // Uses the version code from pubspec.yaml. When using split APKs, 1000 * ABI_VERSION
        // is added automatically by Flutter. (https://developer.android.com/studio/build/configure-apk-splits#configure-APK-versions)
        // You can force using the value of versionCode by specifying the `-P force-version-code-ignoring-abi=true`
        // flag during build.
        versionCode = flutter.versionCode
        versionName = flutter.versionName
    }

    buildTypes {
        release {
            // The debug keys, while this is a prototype.
            signingConfig = signingConfigs.getByName("debug")
        }
    }
}

kotlin {
    compilerOptions {
        jvmTarget = org.jetbrains.kotlin.gradle.dsl.JvmTarget.JVM_17
    }
}

flutter {
    source = "../.."
}

// --- The Rust side (app/rust), one library per kind of processor -------------

// 32-bit phones aren't built for: pass Flutter --target-platform to match.
val rustTargets =
    mapOf(
        "android-arm64" to ("arm64-v8a" to "aarch64-linux-android"),
        "android-x64" to ("x86_64" to "x86_64-linux-android"),
    )
val rustWanted =
    (findProperty("target-platform") as String?)?.split(",")?.mapNotNull { rustTargets[it] }
        ?: rustTargets.values.toList()
val rustLibraries = layout.buildDirectory.dir("rustLibraries")

android.sourceSets["main"].jniLibs.directories.add(rustLibraries.get().asFile.path)

val buildRust by
    tasks.registering {
        group = "build"
        val wanted = rustWanted.map { (abi, _) -> abi }
        val libraries = rustLibraries.get().asFile
        // Those an earlier build left for other processors.
        doLast { libraries.listFiles()?.filter { it.name !in wanted }?.forEach { it.deleteRecursively() } }
    }

for ((abi, target) in rustWanted) {
    val build =
        tasks.register<Exec>("buildRust-$abi") {
            val windows = System.getProperty("os.name").startsWith("Windows")
            val host = if (windows) "windows" else if (System.getProperty("os.name").startsWith("Mac")) "darwin" else "linux"
            val tools = android.ndkDirectory.resolve("toolchains/llvm/prebuilt/$host-x86_64/bin")
            val clang = tools.resolve("$target${android.defaultConfig.minSdk}-clang" + if (windows) ".cmd" else "")
            val targetDir = rootProject.projectDir.resolve("../build/rust")
            workingDir = rootProject.projectDir.resolve("../rust")
            // Cargo itself knows whether anything changed. Always optimised:
            // the delay is what this prototype is for.
            commandLine("cargo", "build", "--locked", "--release", "--lib", "--target", target)
            environment("CARGO_TARGET_DIR", targetDir.path)
            environment("CARGO_TARGET_${target.uppercase().replace('-', '_')}_LINKER", clang.path)
            environment("CC_${target.replace('-', '_')}", clang.path)
            // For the Opus library, which CMake builds.
            environment("ANDROID_NDK_HOME", android.ndkDirectory.path)
            environment("ANDROID_PLATFORM", "android-${android.defaultConfig.minSdk}")
            environment("AR_${target.replace('-', '_')}", tools.resolve("llvm-ar").path)
            val library = targetDir.resolve("$target/release/libhawk_bridge.so")
            val destination = rustLibraries.get().asFile.resolve("$abi/libhawk_bridge.so")
            doLast { library.copyTo(destination, overwrite = true) }
        }
    buildRust { dependsOn(build) }
}

tasks.named("preBuild") { dependsOn(buildRust) }
