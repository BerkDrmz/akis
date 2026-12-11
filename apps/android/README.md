# Akış Android (M7: Q01–Q03)

Jetpack Compose + Material 3 tabanlı Android istemcisi.

## Dağıtım türleri (`productFlavors`)

- **`direct`**: Doğrudan APK / F-Droid dağıtımı (`IS_STORE_FLAVOR = false`), tüm kaynaklar açık.
- **`playStore`**: Google Play Store sürümü (`IS_STORE_FLAVOR = true`), mağaza politikasının yasakladığı kaynaklar (`StorePolicy`) engellenir; kullanıcı masaüstü Akış ile eşleştirerek bitmiş dosyayı N03 protokolü üzerinden telefonuna aktarabilir.

## Derleme ve test

```bash
cd apps/android
gradle testDirectDebugUnitTest testPlayStoreDebugUnitTest
gradle assembleDirectDebug assemblePlayStoreDebug
```
