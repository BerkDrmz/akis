plugins {
    id("com.android.application")
    id("org.jetbrains.kotlin.android")
    id("org.jetbrains.kotlin.plugin.compose")
}

android {
    namespace = "app.akis.android"
    compileSdk = 35

    defaultConfig {
        applicationId = "app.akis.android"
        minSdk = 26
        targetSdk = 35
        versionCode = 1
        versionName = "0.8.0-dev"
        testInstrumentationRunner = "androidx.test.runner.AndroidJUnitRunner"
    }

    flavorDimensions += "distribution"
    productFlavors {
        // Q03: Mağaza sürümü (mağaza politikasının yasakladığı video kaynaklarını engeller).
        create("playStore") {
            dimension = "distribution"
            applicationIdSuffix = ".store"
            buildConfigField("Boolean", "IS_STORE_FLAVOR", "true")
        }
        // Doğrudan APK / F-Droid dağıtımı (tüm kaynaklar açık).
        create("direct") {
            dimension = "distribution"
            buildConfigField("Boolean", "IS_STORE_FLAVOR", "false")
        }
    }

    buildTypes {
        release {
            isMinifyEnabled = true
            isShrinkResources = true
            proguardFiles(
                getDefaultProguardFile("proguard-android-optimize.txt"),
                "proguard-rules.pro",
            )
        }
    }

    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_17
        targetCompatibility = JavaVersion.VERSION_17
    }

    kotlinOptions {
        jvmTarget = "17"
    }

    buildFeatures {
        compose = true
        buildConfig = true
    }
}

dependencies {
    val composeBom = platform("androidx.compose:compose-bom:2025.02.00")
    implementation(composeBom)
    implementation("androidx.core:core-ktx:1.15.0")
    implementation("androidx.activity:activity-compose:1.10.0")
    implementation("androidx.lifecycle:lifecycle-runtime-ktx:2.8.7")
    implementation("androidx.lifecycle:lifecycle-runtime-compose:2.8.7")
    implementation("androidx.compose.ui:ui")
    implementation("androidx.compose.ui:ui-tooling-preview")
    implementation("androidx.compose.material3:material3")
    implementation("androidx.compose.material:material-icons-extended")
    implementation("androidx.work:work-runtime-ktx:2.10.0")
    implementation("org.jetbrains.kotlinx:kotlinx-coroutines-android:1.10.1")
    implementation("com.squareup.okhttp3:okhttp:4.12.0")
    // Q02: Gizli sekmeler ayrı WebView profilinde (çerez ve site verisi normal sekmeden ayrı).
    implementation("androidx.webkit:webkit:1.12.1")
    // Q03: Eşleştirme QR'ını kamerayla okuma (açık kaynak, Play hizmetleri gerekmez).
    implementation("com.journeyapps:zxing-android-embedded:4.3.0")

    testImplementation("junit:junit:4.13.2")
    // Android'in org.json'u birim testlerde sahte; gerçek uygulaması.
    testImplementation("org.json:json:20250107")
    testImplementation("org.jetbrains.kotlin:kotlin-test:2.1.10")
    testImplementation("org.jetbrains.kotlinx:kotlinx-coroutines-test:1.10.1")
}
