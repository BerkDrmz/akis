# ADR 0001: Tek Rust Çekirdeği (`akis-core`) ve Tauri 2 / React Arayüz Ayrımı

- **Durum:** Kabul edildi
- **Bağlam:** Masaüstü (macOS, Windows, Linux), headless sunucu / Docker, CLI, tarayıcı uzantıları ve mobil istemcilerin tümünde aynı indirme tutarlılığı, düşük bellek kullanımı (çekirdek ≤ 40 MB) ve deterministik test edilebilirlik gereklidir.
- **Karar:**
  - Tüm iş mantığı (planlayıcı, HTTP/FTP/WebDAV/S3/BitTorrent/HLS motoru, SQLite WAL deposu, kural motoru, hız sınırlayıcı, otomasyon API/MCP/aria2 sunucuları) tek bir arayüzsüz `crates/akis-core` kütüphanesinde tutulur.
  - Masaüstü (`apps/desktop`) Tauri 2 + React/Tailwind 4 kullanır; pencere park edildiğinde (5 dk tepside gizli) WebView yok edilerek bellek geri verilir, indirmeler `akis-core` içinde sürer.
  - Ağır görselleştirmeler (3D Sunucu Haritası `ServerMapDialog.tsx`, 700+ paketlik lisans listesi) `React.lazy` ile ayrı parçalara bölünerek ilk açılış bütçesi (≤ 500 ms) korunur.
  - Android (`apps/android`, Jetpack Compose) ve iOS (`apps/ios`, SwiftUI) açık N03 protokolü üzerinden masaüstüyle birebir konuşur.
- **Sonuçlar:** Tek kaynak kod tabanı üzerinde 13+ entegrasyon testi, 61 masaüstü birim testi ve 0 clippy uyarısıyla bakım yükü düşük kalır.
