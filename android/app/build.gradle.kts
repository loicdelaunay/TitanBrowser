import java.util.Properties

plugins {
    alias(libs.plugins.android.application)
    alias(libs.plugins.kotlin.compose)
    alias(libs.plugins.kotlin.serialization)
    alias(libs.plugins.roborazzi)
}

// --- Version : la même que le navigateur pour ordinateur (shell/Cargo.toml) ---
val repoRoot: File = rootProject.projectDir.parentFile
val appVersion: String = Regex("""(?m)^version\s*=\s*"([^"]+)"""")
    .find(repoRoot.resolve("shell/Cargo.toml").readText())!!.groupValues[1]
val appVersionCode: Int = appVersion.split(".").map { it.takeWhile(Char::isDigit).toInt() }
    .let { (major, minor, patch) -> major * 1_000_000 + minor * 1_000 + patch }

// --- Signature : clé fixe fournie par l'environnement (secrets de la CI) ---
// TITANFOX_KEYSTORE (chemin du .jks), TITANFOX_KEYSTORE_PASSWORD,
// TITANFOX_KEY_ALIAS, TITANFOX_KEY_PASSWORD ; ou keystore.properties local.
val signing = Properties().apply {
    rootProject.file("keystore.properties").takeIf { it.exists() }?.inputStream()?.use(::load)
    System.getenv("TITANFOX_KEYSTORE")?.let { setProperty("storeFile", it) }
    System.getenv("TITANFOX_KEYSTORE_PASSWORD")?.let { setProperty("storePassword", it) }
    System.getenv("TITANFOX_KEY_ALIAS")?.let { setProperty("keyAlias", it) }
    System.getenv("TITANFOX_KEY_PASSWORD")?.let { setProperty("keyPassword", it) }
}
val hasSigning = listOf("storeFile", "storePassword", "keyAlias", "keyPassword").all { !signing.getProperty(it).isNullOrBlank() }

// --- Cœur Rust (titanfox-core-ffi) : bibliothèque native et liaisons Kotlin ---
// Version publiée (tâches « …Release ») : arm64 seulement, l'architecture des
// téléphones ; x86_64 (émulateurs, quelques Chromebooks) doublait la taille
// de l'APK. Versions de test : les deux, pour pouvoir lancer un émulateur.
// `-Ptitanfox.abis=…` impose la liste dans tous les cas.
val releaseBuild = gradle.startParameter.taskNames.any { it.substringAfterLast(':').contains("Release") }
val defaultAbis = if (releaseBuild) "arm64-v8a" else "arm64-v8a,x86_64"
val abis: List<String> = (findProperty("titanfox.abis") as String? ?: defaultAbis).split(",").map(String::trim)
val rustLibs = layout.buildDirectory.dir("rust/jniLibs")
val rustBindings = layout.buildDirectory.dir("generated/uniffi/kotlin")

android {
    namespace = "io.github.loicdelaunay.titanfox"
    compileSdk {
        version = release(37) { minorApiLevel = 2 }
    }
    ndkVersion = "29.0.14206865"

    defaultConfig {
        applicationId = "io.github.loicdelaunay.titanfox"
        minSdk = 31
        targetSdk = 36
        versionCode = appVersionCode
        versionName = appVersion
        ndk { abiFilters += abis }
    }

    signingConfigs {
        if (hasSigning) {
            create("release") {
                storeFile = file(signing.getProperty("storeFile"))
                storePassword = signing.getProperty("storePassword")
                keyAlias = signing.getProperty("keyAlias")
                keyPassword = signing.getProperty("keyPassword")
            }
        }
    }

    buildTypes {
        release {
            isMinifyEnabled = true
            isShrinkResources = true
            proguardFiles(getDefaultProguardFile("proguard-android-optimize.txt"), "proguard-rules.pro")
            if (hasSigning) signingConfig = signingConfigs.getByName("release")
        }
        debug {
            applicationIdSuffix = ".debug"
            versionNameSuffix = "-debug"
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

    sourceSets {
        getByName("main") {
            jniLibs.directories += rustLibs.get().asFile.path
            kotlin.directories += rustBindings.get().asFile.path
        }
    }

    testOptions {
        unitTests {
            isIncludeAndroidResources = true
            all {
                // Captures d'écran (Roborazzi) : la palette vient du cœur Rust
                // compilé pour la machine de test.
                it.systemProperty("jna.library.path", repoRoot.resolve("target/debug").path)
                it.maxHeapSize = "2g"
            }
        }
    }

    packaging {
        resources.excludes += setOf("META-INF/AL2.0", "META-INF/LGPL2.1", "META-INF/*.kotlin_module")
    }
}

kotlin {
    compilerOptions {
        optIn.addAll(
            "androidx.compose.material3.ExperimentalMaterial3Api",
            "androidx.compose.foundation.layout.ExperimentalLayoutApi",
        )
    }
}

// Compile la bibliothèque pour chaque ABI (cargo-ndk), puis génère les
// liaisons Kotlin à partir de ses métadonnées (UniFFI).
val buildRust = tasks.register<Exec>("buildRust") {
    group = "titanfox"
    description = "Compile titanfox-core-ffi pour Android (cargo-ndk)."
    workingDir = repoRoot
    val ndk = androidComponents.sdkComponents.ndkDirectory
    doFirst { environment("ANDROID_NDK_HOME", ndk.get().asFile.path) }
    commandLine(
        listOf("cargo", "ndk") + abis.flatMap { listOf("-t", it) } +
            listOf("--platform", "31", "-o", rustLibs.get().asFile.path, "build", "-p", "titanfox-core-ffi", "--profile", "android"),
    )
}

val generateBindings = tasks.register<Exec>("generateBindings") {
    group = "titanfox"
    description = "Génère les liaisons Kotlin du cœur Rust (UniFFI)."
    dependsOn(buildRust)
    workingDir = repoRoot
    val library = rustLibs.map { it.file("${abis.first()}/libtitanfox_core_ffi.so").asFile.path }
    doFirst { delete(rustBindings) }
    commandLine(
        "cargo", "run", "-q", "-p", "titanfox-core-ffi", "--features", "bindgen", "--bin", "uniffi-bindgen", "--",
        "generate", "--library", library.get(), "--language", "kotlin", "--out-dir", rustBindings.get().asFile.path, "--no-format",
    )
}

// Bibliothèque pour la machine de test (captures d'écran).
val buildRustHost = tasks.register<Exec>("buildRustHost") {
    group = "titanfox"
    workingDir = repoRoot
    commandLine("cargo", "build", "-q", "-p", "titanfox-core-ffi")
}

tasks.named("preBuild") { dependsOn(generateBindings) }
tasks.withType<Test>().configureEach { dependsOn(buildRustHost) }

dependencies {
    implementation(libs.androidx.core.ktx)
    implementation(libs.androidx.activity.compose)
    implementation(libs.androidx.lifecycle.runtime.compose)
    implementation(libs.androidx.lifecycle.process)
    implementation(libs.androidx.window)
    implementation(libs.androidx.webkit)
    implementation(platform(libs.compose.bom))
    implementation(libs.compose.ui)
    implementation(libs.compose.foundation)
    implementation(libs.compose.material3)
    implementation(libs.compose.ui.tooling.preview)
    implementation(libs.kotlinx.serialization.json)
    implementation(libs.kotlinx.coroutines.android)
    implementation("${libs.jna.get()}@aar")
    debugImplementation(libs.compose.ui.tooling)

    testImplementation(libs.junit)
    testImplementation(libs.robolectric)
    testImplementation(libs.roborazzi)
    testImplementation(libs.roborazzi.compose)
    testImplementation(libs.roborazzi.junit.rule)
    testImplementation(platform(libs.compose.bom))
    testImplementation(libs.compose.ui.test.junit4)
    testImplementation(libs.jna)
    debugImplementation(libs.compose.ui.test.manifest)
}
