# ADR 0003: SQLite'ta Sıfır Sır, Taşınabilir Kasa ve Uçtan Uca Şifreli Eşitleme

- **Durum:** Kabul edildi
- **Bağlam:** İndirme yöneticileri site girişleri, Debrid API anahtarları, bildirim kanalı token'ları ve otomasyon jetonları tutar. Bu bilgilerin düz metin SQLite veritabanına, günlüklere veya ayar dışa aktarımlarına sızmaması gerekir.
- **Karar:**
  - Tüm sırlar `SecretStore` soyutlamasıyla işletim sisteminin anahtar deposuna (macOS Keychain, Windows Credential Manager, Linux Secret Service) yazılır; taşınabilir kipte `EncryptedVault` (`0600`, PBKDF2-HMAC-SHA256 200.000 yineleme + AES-256-GCM) kullanılır.
  - Eşleşmiş uzak cihaz ve kapsamlı API jetonlarının SQLite'ta yalnızca SHA-256 özeti saklanır; doğrulama sabit zamanlı (`constant_time_eq`) yapılır.
  - Cihazlar arası eşitleme (`manager/sync.rs`, `.akis-sync`, `0600`) sırları dışarıda bırakan `export_settings()` çıktısını PBKDF2-HMAC-SHA256 (200k) + AES-256-GCM ile şifreler; içe aktarmada güvenlik gereği `watch_clipboard` açılmaz ve `RunScript.approved` bayrakları `false`'a sıfırlanır.
- **Sonuçlar:** Veritabanı yedeği veya bulut eşitleme klasörü ele geçirilse dahi hiçbir kimlik bilgisi açığa çıkmaz ve uzaktan kod yürütme onayı enjekte edilemez.
