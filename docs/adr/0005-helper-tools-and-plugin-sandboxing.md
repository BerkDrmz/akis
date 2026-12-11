# ADR 0005: Yardımcı Araç İzolasyonu ve Ed25519 İmzalı Yetenek Tabanlı WASM Eklenti Mimarisi

- **Durum:** Kabul edildi
- **Bağlam:** Video/galeri yardımcı araçları (`yt-dlp`, `FFmpeg`, `gallery-dl`), kullanıcı işlem hattı betikleri ve üçüncü taraf eklentiler tedarik zinciri ve yetki yükseltme riski taşır.
- **Karar:**
  - Yardımcı araçlar yalnızca mutlak `PATH` ve bilinen sistem klasörlerinde aranır (göreli `PATH` atlanır), SHA-256 doğrulamalı atomik kurulum ve `.prev` geri alma ile yönetilir ve temizlenmiş ortamla (`env_clear`) çalıştırılır.
  - Kural motoru betikleri (`RunScript`) varsayılan kapalıdır, açık kullanıcı onayı (`approved: true`) ve zaman aşımı ister; kabuk interpolasyonu yapılmaz.
  - WASM eklenti kayıt defteri (`manager/plugins.rs`) WebAssembly Core/Component ikili yapısını ve dışa aktarımlarını doğrular, Ed25519 imzalı katalog (`ring::signature::ED25519`) + SHA-256 eşleşmesi zorunlu kılar, yetenek tabanlı HTTPS host izin listesi (`enforce_http_capability`) + SSRF koruması uygular ve sürüm sabitleme/geri alma sağlar.
- **Sonuçlar:** İmzalanmamış veya yetkisiz eklentiler ve kurcalanmış ikililer çalıştırılmadan reddedilir.
