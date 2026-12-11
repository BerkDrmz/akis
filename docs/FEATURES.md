# Akış: MDM'de olmayan yeni özellikler

Kaynak: `MDM-GELISTIRME-PROMPTU.md` §13. Kabul kriterleri orada; her biri bir testle bağlanır.

| # | Öncelik | Özellik | Durum | Test |
|---|---|---|---|---|
| 1 | P0 | HTTP/2 ve HTTP/3 (QUIC) | yok | |
| 2 | P0 | Fazla indirmesiz planlayıcı | var | planner proptest, `tests/engine.rs` (≤ %1) |
| 3 | P0 | Metalink 4 ve RFC 6249 | var | `manager/metalink.rs` + `aria2.rs`: RFC 5854 `.meta4` / v3 XML ayrıştırıcı, RFC 6249 `Link` ayna + `Digest`/`Repr-Digest` keşfi (`discover_rfc6249`) ve parça başına SHA-256/SHA-1 doğrulaması (`tests/p0_metalink_bt.rs`, `tests/m5_aria2.rs`) |
| 4 | P0 | Güvenli silme ve geri alma (masaüstünde; MDM'de yalnızca Android'de var) | var | 10 sn geri alma, sonra sistem çöpü; `tests/queues.rs` delete_undo_and_trash |
| 5 | P0 | macOS yerelliği | kısmi | `UNUserNotificationCenter` bildirimleri (Aç, Klasörde göster, Yeniden dene), `IOPMAssertion`, `SMAppService` ile oturum açılışında gizli başlatma, pencere kapalıyken Dock simgesini gizleme ve küçültünce menü çubuğuna gizleme (isteğe bağlı), menü çubuğu simgesinden canlı indirme paneli, yerelleştirilmiş `NSMenu` (`menu.rs`). Eksik: Developer ID imza ve noter onayı |
| 6 | P0 | Onaylı tarayıcı entegrasyonu | var | Kullanıcı onaylı 16 tarayıcı kurulumu, 4 adımlı teşhis & tek tıkla onarım, en az ayrıcalıklı MV3 uzantı (`browsers.rs`, `BrowsersDialog.tsx`, `extensions/akis-browser/test.mjs` 7/7) |
| 7 | P0 | Güvenli IPC | var | Dosyada token yok; `0700`/`0600` Unix soketi + `getpeereid`/`SO_PEERCRED` UID denetimi, Windows uzak istemcisiz named pipe (`ipc.rs`, `nmhost.rs` birim testleri) |
| 8 | P0 | SQLite durum deposu (WAL) | var | `state.rs` birim, `tests/manager.rs` (çökme, yeniden açılış, sahiplik kilidi) |
| 9 | P0 | Kaynak etiketleri | kısmi | macOS: karantina + `kMDItemWhereFroms` (indirme adresi; `storage.rs` testi plutil ile çözer). Linux: `user.xdg.origin.url`. Eksik: Referer/kaynak sayfa etiketi, Windows Zone.Identifier |
| 10 | P0 | Hata açıklayıcı ve ağ teşhisi | var | Her hatanın kalıcı kodu (31 kod, `explain.rs`), Türkçe neden ve tek tık çözümler; "Neden indiremiyorum?" teşhisi 8 adım (ağ, proxy, DNS + DoH karşılaştırması, bağlantı, TLS, HTTPS incelemesi / antivirüs, saat, sunucu yanıtı). `tests/explain.rs`, `explain.rs` birim, CLI `akis why` / `akis diagnose` |
| 11 | P1 | Kural motoru ve "tamamlanınca" işlem hattı | var | `manager/pipeline.rs` + `pipeline_ui.rs` + `PipelineDialog.tsx`: koşullar (alan adı, uzantı, boyut, kategori, kaynak, regex, saat penceresi), şablonlu taşıma (`{date}`/`{host}`/`{title}`/`{repo}`), arşiv çıkarma, doğrulama, onaylı betik, deneme kipi (dry-run) ve kalıcı eylem günlüğü (`tests/p1_pipeline.rs`) |
| 12 | P1 | Antivirüs taraması | var | `pipeline.rs::scan_file_antivirus` + sağ tık menüsü + `PipelineDialog`: ClamAV (`clamdscan`/`clamscan`), Windows Defender (`MpCmdRun`) ve özel tarayıcı, macOS karantina korunumu (`tests/p1_pipeline.rs` temiz/enfekte tarayıcı) |
| 13 | P1 | Bildirim kanalları | var | `pipeline.rs::send_channel_notification` + `PipelineDialog`: Webhook, ntfy, Telegram, Discord ve SMTP (sırlar `SecretStore`'da; `tests/p1_pipeline.rs`) |
| 14 | P1 | Öncelik sınıfları ve adil paylaşım | var | `manager/priority.rs`: Yüksek/Normal/Arka plan öncelik sınıfları (4:2:1 ağırlık), Shreedhar-Varghese Deficit Round-Robin (`DrrScheduler`) ve saat aralığına göre profil planı (`tests/p1_priority_stream.rs`) |
| 15 | P1 | Ölçülü bağlantı farkındalığı | var | `manager/metered.rs` + `pipeline_ui.rs` + Komut Paleti: macOS/Linux ölçülü/hotspot algılama + elle geçersiz kılma, `AllowAll`/`PauseAll`/`SmallFilesOnly` politikaları ve ölçülü bağlantıda yardımcı araç güncelleme atlama (`tests/p1_metered_importers.rs`) |
| 16 | P1 | Yeni protokoller | var | `manager/protocols.rs`: WebDAV (`dav://`/`davs://`, RFC 4918 `PROPFIND` + `GET`), S3/R2/MinIO tam AWS Signature V4 (HMAC-SHA256) ve presigned URL üretici, seçenek-enjeksiyon korumalı SFTP (`sftp://`) ve SMB (`smb://`) (`tests/p1_protocols.rs`) |
| 17 | P1 | BitTorrent v2 ve hybrid (BEP 52), webseed (BEP 19), NAT-PMP/PCP. | var | `manager/bt_extra.rs`: BEP 52 v2/hybrid `file tree` + 16 KiB SHA-256 Merkle ağacı ve `piece layers` doğrulama/oluşturma, BEP 19 `url-list` HTTP Range WebSeed ve canlı UDP NAT-PMP (RFC 6886) / PCP (RFC 6887) port eşleme (`tests/p0_metalink_bt.rs`) |
| 18 | P1 | İçerik özetiyle kopya tespiti | var | `manager/integrity.rs::index_and_find_content_duplicates` + sağ tık menüsü: tamamlanan dosyaları SHA-256 ile dizinler, farklı/aynı URL ayrımıyla kopyaları tespit eder (`tests/p1_integrity.rs`) |
| 19 | P1 | Yan dosyadan otomatik özet bulma | var | `manager/integrity.rs::discover_sidecar_integrity` + sağ tık menüsü: `.sha256`/`.sha256sum`/`SHA256SUMS(.txt)` (GNU/BSD biçimleri) ve `.minisig`/`.asc`/`.sig` otomatik keşfi ve SHA-256 doğrulama (`tests/p1_integrity.rs`) |
| 20 | P1 | İstatistik paneli | var | `manager/stats.rs` + `StatsDialog.tsx`: son 24 saat / 7 gün / 30 gün / tüm zamanlar toplam veri, ortalama hız, başarı oranı, kategori dağılımı, en hızlı ve en yavaş sunucular (`tests/p1_stats.rs`) |
| 21 | P1 | İndirme başına olay zaman çizelgesi | var | `stats.rs::download_timeline` + `PropertiesDialog.tsx` Geçmiş sekmesi: çekirdek olayları + kural/işlem hattı eylemlerini birleştiren ve adımlar arası süre farkını (`delta_ms`) gösteren zaman çizelgesi (`tests/p1_stats.rs`) |
| 22 | P1 | Komut paleti | var | `CommandPalette.tsx` + `App.tsx` + `ShortcutsDialog.tsx`: `⌘K` / `Ctrl+K` ile tüm pencereler, ayarlar, kuyruklar ve eylemlere klavyeden anında arama (`tsc -b`, Vite) |
| 23 | P1 | HLS/DASH indirilirken önizleme | var | `streams.rs::preview_hls_segments` (kesintisiz inen `.seg` parçalarından canlı `.ts` önizleme) + `video.rs::download_subtitles_only` / `write_subtitles_only_srt` + `VideoDialog` "Yalnızca altyazı" düğmesi (`tests/p1_metered_importers.rs`) |
| 24 | P1 | macOS ekosistemi | yok | |
| 25 | P1 | Windows ekosistemi | yok | |
| 26 | P1 | Linux ekosistemi | yok | |
| 27 | P1 | Zengin MCP ve REST | var | `api.rs` + `mcp.rs` + `docs/automation-api.schema.json`: 16 §9 MCP aracı (`stdio` + Streamable HTTP `/mcp`) ve JSON Şemalı REST API (`tests/m5_api.rs`, `tests/m5_mcp.rs`) |
| 28 | P1 | Tedarik zinciri şeffaflığı | var | `scripts/sbom.py` + `.github/workflows/supply-chain.yml`: `Cargo.lock` + `package-lock.json` tabanlı CycloneDX 1.5 JSON SBOM (`--verify` sürüklenme denetimi), `SOURCE_DATE_EPOCH` + `--remap-path-prefix` tekrarlanabilir derleme, `SHA256SUMS` ve in-toto / SLSA v1.0 provenance beyanı (`attest-build-provenance`) |
| 29 | P2 | WASM eklenti sistemi | yok | |
| 30 | P2 | Başka yöneticilerden içe aktarma | var | `manager/importers.rs` + `pipeline_ui::import_manager_file` + Komut Paleti: aria2 `.session`, JDownloader `.crawljob` (paket/klasör/arşiv parolaları), Motrix JSON ve tarayıcı indirme geçmişi JSON/CSV içe aktarımı (`tests/p1_metered_importers.rs`) |
| 31 | P2 | Torrent akış sunucusu | var | `manager/torrent_stream.rs`: yalnızca `127.0.0.1` üzerinde `Origin` korumalı, RFC 7233 `206 Partial Content` destekli ve torrenti otomatik sıralı kipe alan VLC/mpv HTTP Range akış sunucusu (`tests/p1_priority_stream.rs`) |
| 32 | P2 | Ayarların şifreli eşitlenmesi | var | `manager/sync.rs` + `pipeline_ui.rs` + `SyncDialog.tsx` + Komut Paleti: PBKDF2-HMAC-SHA256 (200k) + AES-256-GCM taşınabilir `.akis-sync` (`0600`), sıfır sır sızıntısı, betik onay sıfırlama ve zaman damgası çakışma koruması (`tests/p2_sync.rs`) |
| 33 | P2 | iOS uygulaması | yok | |
| 34 | P2 | Sunucu haritası görselleştirmesi | yok | |
| 35 | P2 | Topluluk çevirisi | var | `.weblate.ini` + `docs/TRANSLATING.md` + `apps/desktop/src/locales/{catalog,tr,en}.json` + `scripts/i18n_check.py`: Weblate yapılandırması, makine çevirisi / insan gözden geçirme işaretlemesi (`origin`/`reviewed`), RTL yön doğrulaması ve Android `strings.xml` eşlik denetimi |
| 36 | P2 | Açık benchmark paketi | var | `scripts/benchmark.py` + `.github/workflows/benchmark.yml`: yerel HTTP Range laboratuvar sunucusu, `akis`/`curl`/`aria2c`/`wget` karşılaştırması, SHA-256 doğrulama, fazla indirme ≤ %1 bütçesi ve `--baseline` CI gerileme alarmı |
