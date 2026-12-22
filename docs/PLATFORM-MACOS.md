# Akış macOS platform belgesi

Kapsam: `MDM-GELISTIRME-PROMPTU.md` §5.1. Swift 0.7.0'ın macOS'ta zaten doğru yaptıkları (App Sandbox, karantina, SwiftUI'nin yerel menüleri ve erişilebilirliği) Tauri sürümünde **gerilemeyecek** şekilde yeniden sağlanır.

## Dağıtım

- En düşük sürüm: macOS 13 (Swift sürümü 14 istiyordu; `SMAppService` ve App Intents 13 ile gelir).
- universal2 (arm64 + x86_64): `tauri build --target universal-apple-darwin`.
- Developer ID imzası, hardened runtime, notarization + stapling. İmza kimliği `APPLE_SIGNING_IDENTITY` ortam değişkeniyle verilir (Tauri okur; ad depoya yazılmaz), tanımlı değilse yerel ad-hoc imza kullanılır. Noter onayı henüz kurulmadı: ücretli Apple Developer programı gerekir.
- CI: `codesign -dv --verbose=4`, `spctl -a -vv`, `xcrun stapler validate`.
- Paket kimliği `local.akis.downloads` olarak korunur (mevcut kullanıcı verisiyle sürekliliği için); yayından önce ters alan adlı kalıcı bir kimliğe geçiş kararı verilecek.

## Info.plist

- `CFBundleURLTypes`: `akis-download` (Swift sürümünden), `magnet` (M4'te, isteğe bağlı rol).
- `CFBundleDocumentTypes`: `.torrent`, `.meta4`, `.metalink` (M4).
- `LSApplicationCategoryType = public.app-category.utilities`, `LSFileQuarantineEnabled = true`.

## Sandbox ve yetkiler

Swift sürümü App Sandbox içinde çalışıyordu. Tauri sürümünde:
- `com.apple.security.app-sandbox`, `network.client`, `files.user-selected.read-write`, `files.bookmarks.app-scope`.
- Sandbox, native messaging host'un tarayıcı klasörlerine yazılmasını engeller. Bu yüzden host kaydı, Swift sürümündeki gibi kullanıcının çalıştırdığı kayıt komutuyla veya sandbox dışı imzalı bir yardımcıyla, **yalnızca kullanıcı onayıyla** yapılır (prompt §2 satır 18).
- Mac App Store sürümü ayrı yapılandırmadır; `temporary-exception` yetkisi kullanılmaz.

## Sistem entegrasyonu (M2)

| Gereksinim | Uygulama |
|---|---|
| Yerel menü çubuğu (Uygulama, Dosya, Düzen, Görünüm, Pencere, Yardım), Türkçe | Tauri `Menu` API'si (`NSMenu` üretir) |
| Bildirimler, eylemli | `tauri-plugin-notification`; eylemler için `objc2-user-notifications` köprüsü |
| Oturum açılışında başlatma | `SMAppService` ajanı (`objc2-service-management`, 0.8.0-dev): tanım paketin içinde (`Contents/Library/LaunchAgents/local.akis.downloads.login.plist`, `/startup` ile); `~/Library/LaunchAgents`'a dosya yazılmaz. Durum her seferinde `SMAppService.status`'tan okunur; "izin bekliyor" durumunda Sistem Ayarları → Oturum Açma Öğeleri açılır |
| İndirme sürerken uyku engeli | `IOPMAssertionCreateWithName` (`objc2-io-kit`); `caffeinate` kullanılmaz |
| Simge durumuna küçültünce menü çubuğuna gizleme | Ana pencerenin `miniaturize:` yöntemi çalışma anında değiştirilir (0.8.0-dev, isteğe bağlı); Dock'ta küçük pencere oluşmaz |
| Açılışta pencere durumu | Ana pencerede macOS durum geri yüklemesi kapalı (`setRestorable:NO`; konum ve boyutu `winstate` saklar). Normal açılışta pencere ilk 5 sn içinde `miniaturize:` çağrılmadan simge durumuna düşerse geri getirilir ve günlüğe uyarı yazılır; yalnızca `/startup` (oturum açılışı, tarayıcı uzantısının açtığı Akış) Dock'ta simge durumunda açar, o da günlüğe yazılır |
| Dock simgesini gizleme | `NSApp.setActivationPolicy`: pencere gizliyken `Accessory`, açılınca `Regular` (0.8.0-dev, isteğe bağlı) |
| Genel kısayol | `tauri-plugin-global-shortcut` (Carbon `RegisterEventHotKey`); erişilebilirlik izni gerekmez |
| Menü çubuğu paneli | Tauri tray (`NSStatusItem`) + küçük pencere (0.8.0-dev): sol tık panel, sağ tık menü. Panel başlıklı pencere (yerel köşe yuvarlaması ve gölge), başlık çubuğu içerikle örtüşür, pencere düğmeleri `objc2-app-kit` ile gizlenir; özel API (`macOSPrivateApi`) kullanılmaz |
| Dock ilerlemesi ve rozet | `NSDockTile` özel görünüm |
| Quick Look, Paylaş, Finder etiketleri, Shortcuts | M6 (§13 madde 24) |
| Ölçülü bağlantı | `NWPathMonitor` `isExpensive` / `isConstrained` |

## Erişilebilirlik

WKWebView içeriği VoiceOver'a erişilebilirlik ağacıyla açılır: her kontrol gerçek HTML öğesi (button, table, tree) ve `aria-*` etiketleriyle. CI'da `axe-core`; sürüm öncesi VoiceOver kontrol listesi. Swift sürümündeki `accessibilityLabel`'lar karşılık olarak taşınır.

## Performans bütçesi (macOS ölçümü)

İlk anlamlı çizim ≤ 500 ms; çekirdek süreç ≤ 40 MB, WebView süreçleri dahil ≤ 150 MB; boşta CPU < %0,5.
