// Application Android de TitanFox : interface native (Jetpack Compose) et
// moteur WebView d'Android ; le cœur Rust (synchronisation, base locale)
// est partagé avec le navigateur pour ordinateur.
pluginManagement {
    repositories {
        google()
        mavenCentral()
        gradlePluginPortal()
    }
}

dependencyResolutionManagement {
    repositoriesMode.set(RepositoriesMode.FAIL_ON_PROJECT_REPOS)
    repositories {
        google()
        mavenCentral()
    }
}

rootProject.name = "TitanFox"
include(":app")
