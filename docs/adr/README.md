# Akış Mimari Karar Kayıtları (ADR)

Akış'ın temel mühendislik, güvenlik ve performans kararları aşağıda kayıt altındadır (`docs/MDM-GELISTIRME-PROMPTU.md` §15).

| ADR | Başlık | Durum |
|---|---|---|
| [0001](0001-rust-core-and-tauri-architecture.md) | Tek Rust Çekirdeği (`akis-core`) ve Tauri 2 / React Arayüz Ayrımı | Kabul edildi |
| [0002](0002-zero-overdownload-planner-and-token-bucket.md) | Fazla İndirmesiz Planlayıcı, Canlı Token-Bucket Hız Sınırlayıcı ve DRR | Kabul edildi |
| [0003](0003-zero-secrets-in-sqlite-and-e2e-sync.md) | SQLite'ta Sıfır Sır, Taşınabilir Kasa ve Uçtan Uca Şifreli Eşitleme | Kabul edildi |
| [0004](0004-local-automation-security-and-origin-isolation.md) | Yerel Otomasyon Güvenliği (`Origin` 403, Kapsamlı Jetonlar, RFC 6455 WS, LAN Uzaktan Erişim) | Kabul edildi |
| [0005](0005-helper-tools-and-plugin-sandboxing.md) | Yardımcı Araç İzolasyonu ve Ed25519 İmzalı Yetenek Tabanlı WASM Eklenti Mimarisi | Kabul edildi |
| [0006](0006-reproducible-supply-chain-and-open-benchmarks.md) | CycloneDX 1.5 SBOM, SLSA v1.0 Provenance ve Açık Benchmark Paketi | Kabul edildi |
