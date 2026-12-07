// Android host for the Rust/Slint app: a NativeActivity loads
// libpocketdev_mobile.so, which `cargo ndk` places in src/main/jniLibs (see
// platforms/android/README.md). src/main/java holds the small Java bridge
// Rust calls over JNI (permissions, system pages, the foreground service).
plugins {
    id("com.android.application")
}

android {
    namespace = "studio.pocketdev"
    compileSdk = 35

    defaultConfig {
        applicationId = "studio.pocketdev"
        minSdk = 26
        targetSdk = 35
        versionCode = 1
        versionName = "0.1.0"
        ndk {
            // ARM64 is the primary target; x86_64 is for the emulator.
            abiFilters += listOf("arm64-v8a", "x86_64")
        }
    }

    buildTypes {
        release {
            isMinifyEnabled = false
            // Signing config is injected by CI from secrets; never committed.
        }
    }

    packaging {
        jniLibs {
            // Keep native libraries extracted on disk. Stage 4 runs PRoot from
            // nativeLibraryDir, the only executable app location on Android 10+.
            useLegacyPackaging = true
        }
    }
}
