plugins {
    id("com.android.application")
    // The Flutter Gradle Plugin must be applied after the Android and Kotlin Gradle plugins.
    id("dev.flutter.flutter-gradle-plugin")
}

android {
    namespace = "com.equalfi.pqcwallet"
    compileSdk = flutter.compileSdkVersion
    ndkVersion = flutter.ndkVersion

    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_17
        targetCompatibility = JavaVersion.VERSION_17
        isCoreLibraryDesugaringEnabled = true
    }

    defaultConfig {
        applicationId = "com.equalfi.pqcwallet"
        minSdk = flutter.minSdkVersion
        targetSdk = flutter.targetSdkVersion
        versionCode = flutter.versionCode
        versionName = flutter.versionName
    }

    buildTypes {
        release {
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

dependencies {
    coreLibraryDesugaring("com.android.tools:desugar_jdk_libs:2.0.4")
}

// Build the signer for normal Flutter runs and APK builds as well as device tests.
val ndkDirectory = androidComponents.sdkComponents.ndkDirectory
val signer = tasks.register<Exec>("buildHybridSigner") {
    val repo = rootProject.projectDir.resolve("../..")
    workingDir(repo)
    commandLine(repo.resolve("scripts/mobile-android-signer").absolutePath)
    inputs.files(fileTree(repo.resolve("pq-cli")) {
        include("**/Cargo.toml", "Cargo.lock", "rust-toolchain.toml", "src/**/*.rs", "mobile-ffi/src/**/*.rs")
        exclude("target/**")
    })
    inputs.file(repo.resolve("scripts/mobile-android-signer"))
    outputs.dir(projectDir.resolve("src/main/jniLibs"))
    doFirst { environment("ANDROID_NDK_HOME", ndkDirectory.get().asFile.absolutePath) }
}
tasks.named("preBuild") { dependsOn(signer) }
