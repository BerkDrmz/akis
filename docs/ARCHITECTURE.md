# Akış mimarisi

Akış; Rust çekirdeği, Tauri 2 masaüstü kabuğu ve React arayüzünden oluşan, macOS, Windows ve Linux'ta çalışan bir indirme yöneticisidir. Bu belge, `MDM-GELISTIRME-PROMPTU.md` §3, §4.1 ve §10 gereksinimlerinin Akış'taki karşılığıdır.

## Katmanlar

```
apps/desktop (Tauri 2)
 ├─ web arayüzü: React + TS + Vite, Tailwind, shadcn/ui, motion
 └─ src-tauri: komutlar ve olaylar (yalnızca köprü, iş mantığı yok)
        │  Tauri IPC (invoke / event)
crates/akis-core  ← iş mantığının tamamı, UI'den bağımsız
 ├─ planner     saf segment planlayıcı (I/O yok, proptest ile test)
 ├─ transport   HTTP/1.1 + HTTP/2 (reqwest/hyper, rustls), FTP/FTPS; WebDAV ve S3 (imzalı adres) HTTP üstünden (`manager/cloud.rs`); SFTP sistemin OpenSSH istemcisiyle (`manager/sftp.rs`); HTTP/3 `h3`/`quinn` ile (`manager/http3.rs`, `Alt-Svc` öğrenilen sunucuda, TCP'ye düşerek)
 ├─ storage     .akis.part dosyası, konumlu yazma, önceden ayırma, atomik yayımlama
 ├─ integrity   SHA-256 akışı, beklenen özet, sunucu özetleri
 ├─ state       Fjall (Linux: SQLite) durum deposu ve olay günlüğü
 └─ download    her indirme bir tokio görevi (actor); kanallarla konuşur
crates/akis-cli  ← aynı çekirdek, uygulamadan bağımsız komut satırı
```

## İlkeler

1. **UI hiçbir zaman I/O beklemez.** Tauri komutları çekirdeğe mesaj gönderir ve hemen döner; ilerleme olay akışıyla gelir.
2. **Paylaşılan değiştirilebilir durum yok.** Her indirme kendi görevinde; `Manager` görevi listeyi tutar, diğerleri kanalla konuşur.
3. **Planner saftır.** Ağ ve diskten habersizdir; girdi olarak segment durumu ve ölçümleri alır, eylem listesi döndürür. Bu sayede simülasyonla ve `proptest` ile test edilir.
4. **Dosya başına 1.500 satır sınırı.** UI bileşenleri iş mantığı içermez.
5. **Olay güdümlü çizim.** İlerleme en çok saniyede 4 kez yayımlanır; boşta çizim yoktur (hedef: boşta CPU < %0,5).

## Veri akışı (bir indirme)

1. `add(url, seçenekler)` → `state` kaydı oluşturur → `Manager` yeni actor başlatır.
2. Actor `probe` ile boyut, `ETag`, `Last-Modified`, `Accept-Ranges`, ad ve sunucu özetini öğrenir.
3. `planner` ilk segmentleri verir; her segment **sınırlı** bir `Range` isteğidir.
4. Gelen baytlar `storage` ile kendi konumlarına yazılır, `integrity` sırayla özetler.
5. Biten veya yavaşlayan bağlantı için `planner` iş çalma kararı verir; kesim noktası istek gönderilmeden belirlenir.
6. Tamamlanınca özet doğrulanır, dosya hedefe atomik taşınır, kaynak etiketleri yazılır (karantina / MOTW / xattr).

## Swift 0.7.0'dan taşınan davranışlar

| Swift'teki davranış | Yeni yeri |
|---|---|
| Güçlü ETag ile parçalı indirme, yalnızca eksik parçaları yeniden alma | `planner` + `storage` (genelleştirildi: 1–32 bağlantı) |
| Geçici hatada 2 / 8 / 30 sn geri çekilme, `Retry-After`, 5 dk üstünde durma | `download::retry` |
| Aynalar arasında SHA-256 ile geçiş | `download::mirrors` (M1 sonu) |
| HTTPS dışına yönlendirmeyi reddetme | `transport` politikası; şifresiz HTTP isteğe bağlı ve varsayılan kapalı |
| Yayımlamadan önce SHA-256 ve numaralı ad | `storage::publish` |
| Güvenli arşiv çıkarma (sınır, yol kaçışı, karantina) | `akis-extract` (M4) |
| GitHub release listesi ve özet doğrulama | `sources::github` (M4) |

## Kilometre taşları

`docs/PARITY.md` ve `docs/FEATURES.md` her taşın kapsamını madde madde tutar. Sıra: M0 iskelet → M1 motor + CLI → M2 masaüstü arayüz → M3 tarayıcı → M4 protokoller ve kaynaklar → M5 otomasyon → M6 medya ve uzaktan → M7 mobil.

## Durum deposu (0.8.0-dev)

- `akis-core::state::Store`: macOS ve Windows'ta Fjall (`state/`), Linux'ta SQLite (`state.rs`; WAL, `synchronous=NORMAL`). Fjall'da bütün indirme kayıtları bellektedir, her değişiklik önce günlüğe yazılır; macOS'ta diske inmesi beklenir (`SyncAll`), Windows'ta tek tek değişiklikler işletim sistemine bırakılır, biten indirme arkadan kalıcılaştırılır (`manager/settle.rs`). Günlük 1 MB'ı geçince kayıtlar sıkıştırılmış tabloya iner (`Engine::tidy`, `vendor/fjall/AKIS.md`). Depoyu tek süreç açar; öbürleri Unix soketi ya da Windows'ta adlandırılmış kanal üzerinden ona sorar (`state/ipc*.rs`). Daha yeni şemalı depo açılmaz.
- **Sahip değişimi (`state/ipc.rs`):** depoyu açan süreç kapanınca, ona bağlı süreç kilidi alıp depoyu kendisi açar. Sahibine hiç ulaşmamış istek yeniden gönderilir; ulaşıp yanıtı yiten istek yalnız okuma ise yinelenir, yazma yinelenmez.
- **Fjall ve SQLite** (`state/bench.rs`; Mac, 5.000 kayıt, eşit kalıcılık, ortanca, SQLite / Fjall): ekleme 7,9 / 1,1 ms, ilerleme 4,0 / 1,0, bitirme 7,1 / 3,0, ayar yazma 3,0 / 3,0, 50 kayıtlık liste 3,1 / 0,008, bütün liste 5,1 / 0,7, disk 1,59 / 1,12 MB. Açılışta SQLite önde: 1,0 / 12,5 ms, çünkü Fjall'da bütün liste açılışta belleğe alınır.
- **Windows'ta eski kayıtlar (`state/import.rs`):** `akis.db` varsa ve Fjall deposu yoksa ilk açılışta taşınır. Eski dosyanın kopyası alınır, yeni depo ara klasörde kurulur, yeniden açılıp kayıt kayıt karşılaştırılır, sonra tek adımda yerine konur. Eski dosya silinmez ve değişmez; taşıma tutmazsa uygulama boş profil açmaz, hata verir.
- Tablolar: `downloads` (liste), `events` (olay günlüğü: added, running, paused, done, failed; kayıtla birlikte silinir).
- Konum: macOS `~/Library/Application Support/local.akis.downloads/akis.fjall` (Linux `$XDG_DATA_HOME`, Windows `%APPDATA%\local.akis.downloads\akis.fjall`; Linux'ta dosya `akis.db`); `AKIS_DB` önceliklidir. Uygulama ve CLI aynı depoyu kullanır.
- **Sahiplik kilidi:** `<db>.lock` üzerinde özel kilit tutan süreç sahiptir. Yalnızca sahip açılışta "running" kalan kayıtları "paused" yapar; böylece uygulama açıkken çalışan CLI uygulamanın indirmelerini durdurmuş saymaz. Başka süreçte "running" görünen kayıt silinemez ve sürdürülemez.
- Gerçek devam bilgisi `.akis.part.json` yan dosyasındadır; depodaki `downloaded` saniyede en çok bir kez yazılan yaklaşık değerdir.
- `Manager` her indirmeyi kendi görevinde çalıştırır; sonuç önce depoya yazılır, sonra `Updated` olayı yayımlanır. Arayüz kayıtları olay geldikçe yerine koyar; geride kalırsa (`resync`) listeyi depodan yeniden okur.
- Henüz yok: süreçler arası canlı olay (CLI'nin başlattığı indirme açık uygulamada ancak yeniden açılışta görünür), eşzamanlı indirme sınırı ve kuyruk (M2).

## Ağ (0.8.0-dev)

- `akis-core::net::NetworkConfig` ayar tablosunda `network` anahtarıyla JSON olarak saklanır; uygulama ve CLI paylaşır. Bozuk veya geçersiz kayıt açılışı engellemez, varsayılana düşer.
- Varsayılan: sistem proxy'si (macOS SystemConfiguration, Windows kayıt defteri, `*_PROXY` ortam değişkenleri) ve sistem DNS'i.
- `Network` bir kez kurulur; DoH/DoT çözümleyicisi (hickory) ve bağdaştırıcıya bağlı `BoundRuntimeProvider` tüm istemcilerce paylaşılır. Her işçi yine kendi TCP bağlantısını açar.
- Bağdaştırıcıya bağlama (`IP_BOUND_IF` / `SO_BINDTODEVICE` / Windows TCP+UDP+DNS `IP_UNICAST_IF`): bağdaştırıcı yoksa hem veri hem de sistem/DoH/DoT DNS sorguları hemen reddedilir; trafik başka yoldan sızmaz (`D03`).
- Hata sınıfları: sertifika, proxy, var olmayan ad ve bağdaştırıcı **kalıcı** (`Unreachable`, hemen gösterilir); zaman aşımı, geçici DNS hatası, ağa ulaşılamama **geçici** (2/8/30 sn yeniden deneme).
- Proxy: `None`, `System` (macOS `scutil --proxy` + sistem ayarı), `Pac` (`manager/pac.rs` PAC JS değerlendirici ve dosya/URL önbelleği, `D01`), `Manual` (HTTP/HTTPS/SOCKS4/4a/5/5h + anahtar zinciri destekli kimlik bilgisi).

## Kurallar ve sunucu profili (0.8.0-dev, şema 3)

- Öncelik her ayar için ayrı: indirmenin kendi ayarı (`downloads.settings`) → siteyi tutan ilk kural (`site_rules`) → genel (`preferences`, `network`). Açık bağlantı sayısı verilmemişse öğrenilmiş sunucu sınırı genel varsayılanı kısar.
- Şema 3: `downloads.settings` (JSON), `downloads.needs_link`, `hosts` tablosu (sınır, ilk yanıt süresi, protokol, aralık, geri çekilme). v2 → v3 göçü test edilir.
- Sertifika: özel rustls doğrulayıcı önce webpki + sistem köklerine bakar; yalnızca başarısız olursa ve uç sertifikanın SHA-256'sı o sitenin kuralında onaylıysa kabul eder. Genel "doğrulamayı kapat" yok.
- Masaüstü: `tauri-plugin-single-instance` ikinci başlatmanın argümanlarını çalışan örneğe iletir; anahtarlar `switches.rs`'te çözülür. `--self-check` Tauri başlamadan çalışır.

## Kuyruklar, kategoriler ve güvenli silme (0.8.0-dev, şema 4, M2)

- `queues` tablosu: 1 "Ana kuyruk", 2 "Senkronizasyon" (bitenler listede kalır) ve kullanıcı kuyrukları; her kuyrukta `max_active` (1–32) ve `running`. İndirmede `queue_id`, `queue_pos`, `category`, `note`, `deleting_at`, `delete_file` sütunları. Şema 3'ten gelen sıradaki indirmeler ana kuyruğa girer.
- Kuyruk pompası (`manager/queues.rs`): çalışan kuyrukta `queue_pos` sırasıyla `max_active` sayısına kadar indirme başlatır. Kuyruğa ekleme, başlatma, taşıma, ayar değişikliği ve her indirmenin bitişi pompayı tetikler. İş kalmayınca kuyruk durur ve `QueueDone` olayı gider. Durdurulan kuyruğun etkin indirmeleri duraklatılıp yeniden sıraya döner. Sahip süreç açılışta tüm `running` bayraklarını sıfırlar.
- Kategoriler (`categories.rs`): önce site kalıbı, sonra çok parçalı uzantı (`tar.gz`), yoksa Genel. Ayar açıksa kategorinin klasörü kullanılır; bitince adı değişen Genel indirmeler yeniden sınıflanır.
- Güvenli silme (`manager/trash.rs`): silinen kayıt `deleting_at` ile gizlenir; geri alma süresi (varsayılan 10 sn) içinde geri getirilebilir. Süre dolunca bitmiş dosya sistem çöpüne taşınır, yarım parça kalıcı silinir, kayıt düşer. Bekleyen silmeler sahip açılışında tamamlanır.
- Yinelenen bağlantı: `DuplicatePolicy` (sor / numaralı / yerine / var olanı kullan). "Sor" iken motor `ManagerError::Duplicate` döner; masaüstü seçim penceresi açar.

## Zamanlayıcı, güç ve masaüstü kabuğu (0.8.0-dev, şema 5, M2)

- `schedule.rs`: kuyruk başına `Schedule` (açılışta başlat, başlat/durdur tetikleri, yeniden deneme, uyanık tut, bitince işi). `queues.schedule` sütununda JSON. Zamanlayıcı yalnızca veritabanının sahibi süreçte çalışır, 15 sn'de bir `(önceki, şimdi]` aralığına düşen tetikleri uygular (`Manager::scheduler_tick`).
- `power.rs`: uyanık tutma (`KeepAwake`) ve kuyruk sonrası sistem işleri. Bilgisayarı etkileyen işler çağıranda 60 sn geri sayımla yapılır (masaüstü penceresi, CLI'da Ctrl-C).
- Masaüstü `shell.rs`: menü çubuğu simgesi, bildirim tetikleri, geri sayım. `notify.rs`: macOS'ta `UNUserNotificationCenter` (eylem kategorileri `akis.done`, `akis.failed`; istek kimliği `akis:<tür>:<indirme>:<sıra>`), diğer sistemlerde `tauri-plugin-notification`.
- macOS bildirimleri yalnızca geliştirici sertifikasıyla imzalı pakette çalışır. Ad-hoc imzalı derlemede izin isteği `UNErrorCodeNotificationsNotAllowed` döner; Genel penceresi bunu "imzalı değil" diye gösterir.

## Ekleme penceresi (0.8.0-dev, M2)

- `links.rs`: metinden bağlantı ayıklama, `thunder://` / `flashget://` / `qqdl://` çözümü, toplu şablon (`[1-10]`, `[001-120]`, `[a-z]`, `*`; en çok 10.000).
- `ef2.rs`: IDM `.ef2` ve metin listesi okuma/yazma; UTF-16 BOM; parola ve POST verisi alınmaz.
- `download::inspect`: tek `Range: bytes=0-0` isteğiyle ad, boyut, tür, sürdürülebilirlik (20 sn sınır, yeniden deneme yok).
- `manager/adding.rs`: `inspect` (401 → `LoginRequired`), `check_target` (boş alan `statvfs` / `GetDiskFreeSpaceExW`, aynı ad, yol uzunluğu), son 20 adres/klasör (`recent` ayarı), site girişleri, `add_many`, `export_list`, pano süzgeci.
- `secrets.rs`: parolalar `keyring` ile işletim sisteminin deposunda (hizmet adı "Akış", hesap = köken `https://site[:port]`); veritabanında yalnızca köken + kullanıcı adı (`logins`). Bellekteki veritabanı (testler) bellekteki depoyu kullanır. `Authorization: Basic` yalnızca HTTPS ve aynı kökene eklenir; reqwest başka ana bilgisayara yönlendirmede düşürür, aynalara gitmez.
- `browser.rs`: varsayılan tarayıcının UA'sı (süreçte bir kez bulunur). Tercih `user_agent` (browser / akis / custom); site kuralı ve indirmenin kendi UA'sı önce gelir.
- Masaüstü: `components/add/` (ekleme penceresi, dosya bilgisi penceresi, ortak parçalar), `src-tauri/src/adding.rs` (köprü, sistem klasör/dosya seçicisi `tauri-plugin-dialog`, pano `arboard`). Pano yalnızca kullanıcı ekleme penceresini açınca ya da "Panoyu izle" açıkken okunur.
- `AKIS_DOWNLOADS`: masaüstünde varsayılan indirme klasörünü değiştirir (testler için, `AKIS_DB` gibi).

## Sağ tık ve özellikler (0.8.0-dev, M2)

- `checksum.rs`: MD5, SHA-1, SHA-256, SHA-512, CRC32 tek okumada (SHA ailesi `ring` ile, işlemcinin SHA komutlarıyla; okuma ayrı iş parçacığında); yapıştırılan değerin algoritması uzunluktan. Sunucu özetleri ilk yanıtın başlıklarından (`Repr-Digest`, `Digest`, `x-goog-hash`; `Content-MD5` / `Content-Digest` yalnızca 200 yanıtta). İndirme bitince SHA-256 ile birlikte hesaplanır, sonuç kaydın `checks` sütununa (JSON) yazılır.
- `manager/files.rs`: `relocate` (bitmiş dosya ya da yarım parça + `.part.json` birlikte; başka diske kopyala-sil; sürerken ad `pending_name` olarak bekler, klasör değişmez), `redownload` (eski yol `replaces` sütununda; bitince eski çöpe, yeni onun adına), `checksums`, `verify`, `history`. `after_finish` indirme bitince bu ikisini uygular.
- Şema 6: `checks`, `pending_name`, `replaces`.
- Masaüstü: `components/ContextMenu.tsx` (genel menü: ok tuşları, alt menü, pencereye sığdırma), `components/PropertiesDialog.tsx` (Genel / Bağlantı / Sağlama / Geçmiş), `src-tauri/src/files.rs` (köprü; uzun işler `spawn_blocking`). Dock / görev çubuğu ilerlemesi `shell.rs`'de saniyede bir `set_progress_bar`.
- Tarayıcının kendi sağ tık menüsü yalnızca metin alanlarında ve seçili metinde açılır.

## Önizleme ve sürükleme (0.8.0-dev, M2)

- Sıralı kip (`PlanConfig.sequential`, indirme ayarında `sequential`): planlayıcı paylaştırma ve iş çalma yerine ilk boş aralığın başından 4 MiB'lık ardışık parçalar verir; böylece yarım dosyanın başı kesintisiz büyür. Bağlantı sayısı değişmez.
- `manager/preview.rs`: `set_sequential` ayarı yazar; indirme sürüyorsa `relaunch` kümesine alıp durdurur, görev "duraklatıldı" yayımlandıktan sonra aynı ayarla yeniden başlatılır (devam bilgisi korunur). `preview` bitmişse dosyanın kendisini, değilse `.part.json`'daki 0'dan başlayan ilk tamam aralığı (`download::saved_prefix`) kadarını `preview_dir`'e kopyalar.
- Masaüstü `src-tauri/src/preview.rs`: `file_view` (diskte mi, değişiklik zamanı, küçük resim `data:` adresi; macOS'ta `qlmanage -t`, uygulama önbelleğinde yol+boyut+zaman anahtarıyla, üretilemeyen için `.none` işareti), `preview_download`, `set_sequential`, `drag_out` (`drag` crate; ana iş parçacığında, fare basılıyken), `title_bar_height`.
- Kendi penceresine bırakılan dış sürükleme `onDragDropEvent` ile gelir; `lib/drag.ts` sürüklenen kimlikleri tutar ki ekleme sanılmasın. macOS'ta wry'nin bildirdiği konum başlık çubuğunu da sayar; Tauri'nin iç/dış boyutu bunu göstermediği için yükseklik NSWindow'dan (`frame` − `contentLayoutRect`) okunur.

## Sütunlar ve süzgeçler (0.8.0-dev, M2)

- Şema 7: `downloads.started_at` (son denemenin başladığı an, ms) ve `active_ms` (yalnızca "running" durumunda geçen toplam süre). İkisini `downloads_attempt` / `downloads_attempt_new` tetikleyicileri durum değişiminde yazar; motor kodu bunlarla uğraşmaz. Yeniden indirme `active_ms`'i sıfırlar.
- Tercihlerde `columns: [{id, visible, width}]`; sıra listenin sırasıdır. Çekirdek yalnızca ayıklar (boş/uzun kimlik, yinelenen, en çok 64, genişlik 40–2000); bilinmeyen kimlikleri arayüz yok sayar, yeni sütunlar gizli olarak eklenir.
- Masaüstü: `lib/columns.ts` (sütun tanımları, hücre metni, sıralama anahtarı, düzen çözümü), `lib/filters.ts` (süzgeç türleri, eşleşme, çip metni), `components/FilterPopover.tsx`, `components/ColumnsDialog.tsx`. Tablo başlığı ve gövdesi aynı grid şablonunu kullanır; yatay kaydırmada başlık gövdeyle birlikte kayar.
- Başlıkta taşıma ve boyutlandırma işaretçi olaylarıyla yapılır; başlık satırında yerel `dragstart` engellenir (WebKit aksi hâlde sürüklemeyi devralır ve `pointerup` gelmez). İçeriğe sığdırma metnin tam genişliğini `Range` ile ölçer, hücredeki boşluğu saymaz.

## Hata açıklayıcı ve ağ teşhisi (0.8.0-dev, şema 8, M2)

- `explain.rs` tek kaynaktır: kararlı `Code` (snake_case, veritabanında `downloads.error_code`), her kodun başlığı, nedeni ve sıralı çözümleri (`Fix`). Masaüstü, CLI (`akis why ID`) ve ileride MCP aynı metni kullanır; arayüz yalnızca `Fix` türünü bir eyleme bağlar.
- Kod hatanın doğduğu yerde konur: `DownloadError::Unreachable(Code, …)` / `Network(Code, …)`, `classify` reqwest hatasını (sertifika, sertifika tarihi, proxy, proxy girişi, DNS, bağlantı reddi/sıfırlama, zaman aşımı) ayırır, HTTP durumları `Code::from_status`, disk hataları `Code::from_io` ile. `set_failure` hata metniyle kodu birlikte yazar; bitiş ve yeniden indirme kodu siler.
- `manager/diagnose.rs`: `Manager::diagnose(url, on)` indirmenin kendi ayarlarıyla (site kuralı, UA, proxy, DNS, bağdaştırıcı, güvenilen sertifikalar) sırayla ağ yolu, proxy, DNS, TCP, TLS, HTTPS incelemesi, saat ve sunucu yanıtı adımlarını çalıştırır; her adım `Step` olarak akar. İlk kesin hatadan sonra kalan adımlar "denenmedi" olur. HTTPS incelemesi yalnızca uç sertifikanın DER baytlarında bilinen antivirüs / ağ geçidi adlarını arar (`net::Seen`).
- Masaüstü `src-tauri/src/explain.rs`: `explanations`, `diagnose` (adımlar `ipc::Channel` ile canlı gelir), `open_clock_settings`. Arayüzde `ErrorCard` (Özellikler panelinde), `DiagnoseDialog`, `SignInDialog`; durum sütunu hata başlığını gösterir.

## Oturum açılışında başlatma (0.8.0-dev, M2)

- Masaüstü `src-tauri/src/login.rs`: `login_item`, `set_login_item`, `open_login_items_settings`. Durum veritabanında tutulmaz; her okumada işletim sisteminden gelir (`on`, `off`, `needs_approval`, `unavailable`). Kullanıcı öğeyi sistem ayarlarından kapatırsa Genel penceresi odağa dönünce bunu gösterir.
- macOS: `SMAppService.agentServiceWithPlistName`; plist `tauri.conf.json` → `bundle.macOS.files` ile pakete girer ve Akış'ı `/startup` ile başlatır. Paket dışında (geliştirme kipi) "kullanılamaz" döner. Kayıt anında `RunAtLoad` ikinci bir süreç başlatır; tek örnek eklentisi bunu çalışan Akış'a devreder, ikinci süreç veritabanını açmadan çıkar.
- Kapanırken yeniden açılma: veritabanı kilidi hâlâ eski süreçteyse yeni süreç onun yanıt vermesini ya da kapanmasını 1 sn'ye dek bekler ve her 20 ms'de kilidi yeniden dener (`Store::open`). 0.8.9'dan önce kilit yalnız bir kez deneniyordu; eski süreç bu arada kapanınca açılış "dosya yok" hatasıyla bitiyordu.
- Ana pencere gizli yaratılır (`visible: false`); `setup` onu `/startup` ve `/exit` dışında gösterir. `/startup` ilk açılışta pencereyi göstermez; menü çubuğunda sürme kapalıysa simge durumuna küçültür.

## Dock ve genel kısayol (0.8.0-dev, M2)

- Çekirdek `Preferences`: `hide_dock` (varsayılan kapalı), `toggle_shortcut` (`Option<String>`, ör. `Alt+Shift+KeyD`; boş ya da 64 karakterden uzunsa yok sayılır). `set_preferences` kısayolu değiştiremez; yalnızca `set_toggle_shortcut` komutu değiştirir.
- Masaüstü `src-tauri/src/hotkey.rs`: `tauri-plugin-global-shortcut`. Yeni kısayol önce sistemde kaydedilir, ancak başarılıysa saklanır; başarısızsa eskisi geri kaydedilir ve Türkçe hata döner. Açılışta kaydedilemezse Genel penceresi `toggle_shortcut_active` ile uyarı gösterir.
- `shell.rs`: `show_main` macOS'ta etkinleştirme ilkesini `Regular` yapar; `hide_main` pencereyi gizler, `hide_dock` açıksa `Accessory` yapar; `toggle_main` öndeyse gizler, değilse gösterir. Dock simgesi yalnızca pencere gizliyken kalkar, çünkü `Accessory` uygulamanın menü çubuğu olmaz ve Düzen kısayolları çalışmaz.
- Simge durumuna küçültünce gizleme (`minimize_to_tray`, varsayılan kapalı): macOS'ta ana pencerenin `miniaturize:` yöntemi çalışma anında değiştirilir (`shell.rs`, `mac_minimize`); sarı düğme, ⌘M ve başlık çubuğuna çift tıklama buraya varır. Tercih açıksa pencere gizlenir, değilse asıl yöntem çalışır. Küçültüldükten sonra gizlemek işe yaramaz: `orderOut` Dock'taki küçük pencereyi kaldırmaz. Diğer sistemlerde ana pencere odağı kaybedince 1,5 sn boyunca küçültülmüş mü diye bakılır.
- Arayüz: `lib/shortcut.ts` (`KeyboardEvent.code` → kısayol dizesi, platforma göre gösterim), `components/ShortcutField.tsx` (tuşa basarak kayıt, Esc vazgeçer).

## Menü çubuğu paneli (0.8.0-dev, M2)

- Çekirdek: `Store::active(limit)` süren ve sıradakileri (sürenler önce, kuyruk sırasıyla) ve toplam sayıyı, `Store::settled(limit)` en son biten / başarısız / duraklatılanları döndürür; `Manager::panel` ikisini `Panel` olarak verir. Büyük listede tümü okunmaz.
- Masaüstü `src-tauri/src/panel.rs`: `panel` etiketli pencere ilk sol tıklamada `panel.html` ile yaratılır, simgenin altına (görev çubuğu alttaysa üstüne) yerleşir. Odak kaybında gizlenir; odak kaybından hemen sonra gelen simge tıklaması paneli yeniden açmaz. 2 dakika gizli kalan panel kapatılır. Komutlar: `panel_snapshot`, `panel_hide`, `panel_open_main`, `panel_open_file` ve `panel_reveal` (indirme kimliği alır, yol almaz).
- Arayüz: ayrı Vite girişi `panel.html` → `src/panel/Panel.tsx`. Olaylardan canlı ilerleme alır; durum değişince 250 ms içinde tek okumayla yeniler; gizliyken çizmez, gösterilince (`akis://panel-shown`) yeniden okur.
- Menü çubuğunda sürme kapalıyken ana pencere kapanırsa uygulama çıkar; gizli panel uygulamayı açık tutmaz.
- macOS 14'ten beri simge tıklaması uygulamayı her zaman öne geçiremez: panel ilk tıklamayı doğrudan kabul eder (`accept_first_mouse`), panel açıkken başka uygulamaya yapılan fare tıklaması (`NSEvent` genel gözlemcisi; tuş vuruşu dinlenmez, izin gerekmez) ve ana pencerenin öne gelmesi paneli gizler.

## Tepside bellek (0.8.0-dev, M2)

- Masaüstü `src-tauri/src/park.rs`: `hide_main` park sayacını başlatır, `show_main` iptal eder. Ana pencere 5 dakika (`AKIS_PARK_SECS` ile test için kısaltılır) gizli kalırsa konumu, boyutu ve büyütülmüş durumu saklanıp `destroy` edilir; WebContent süreci kapanır. İndirmeler, kuyruklar, zamanlayıcı ve olaylar çekirdekte sürer.
- `show_main` (panel, menü, Dock / Reopen, genel kısayol, ikinci örnekten gelen komut, kuyruk sonu geri sayımı) pencere yoksa `WebviewWindowBuilder::from_config` ile yeniden kurar, saklanan geometriyi uygular. Arayüz açılışta durumu baştan okur; kaçırılan olay önemli değildir, bekleyen ön doldurma `Pending`'de durur.
- Park edilen pencerenin `Destroyed` olayı uygulamayı kapatmaz; son pencere olduğunda gelen `ExitRequested { code: None }` engellenir.
- Kaybolmaması gereken girdi varken park edilmez: arayüz `lib/busy.ts` (`useUiBusy`) ile açık diyalogları (`Dialog`, Ağ ayarları) ve bağlantı kutusundaki yazıyı sayar, değişince `set_ui_busy` gönderir; meşgulse sayaç yeniden kurulur.
- macOS küçültme kancası yeni pencerenin adresini öğrenir (`mac_minimize::MAIN` artık `AtomicUsize`; yöntem bir kez değiştirilir). Dock ilerleme çubuğu pencere kuşağı değişince yeniden yazılır.

## Silme onayı (0.8.0-dev, M2)

- Çekirdek `Preferences::confirm_delete` (`ConfirmDelete`: `files` varsayılan, `always`, `never`); eski tercih kaydında alan yoksa varsayılan gelir.
- Arayüz: bütün silme yolları (araç çubuğu, sağ tık, Delete / ⇧⌫, yan panel) `App.tsx` `remove`'dan geçer. Tercih o an taze okunur; sorulacaksa `DeleteDialog` (`ListDialogs.tsx`) açılır, onaylanınca `removeNow` çalışır. "Bir daha sorma" tercihi `never` yapar. Geri alma (10 sn) her durumda sürer.

## Günlük ve sorun raporları (0.8.0-dev, M2)

- Günlük (`akis-core/src/logs.rs`): `log` cephesi, veri klasöründe `günlük/akis.log` (klasör `0700`, dosya `0600`), 1 MB'ta `akis.log.1…4`'e kayar. Akış'ın hedefleri (`akis…`) bilgi, diğer kitaplıklar uyarı düzeyinden yazılır. Her satır `redact`'tan geçer: adreslerden yalnızca şema, sunucu ve kapı kalır; `Bearer` / `Basic` değerleri ve ev klasörü gizlenir. İndirmeler numara, durum ve hata koduyla anılır (adres ve dosya adı yazılmaz). Hata ayıklama derlemesinde satırlar stderr'e de düşer.
- Çökme izleyicisi (`src-tauri/src/crash.rs`): ilk örneğin `setup`'ında aynı program `--crash-monitor <soket> <veri klasörü>` ile ayrı süreç olarak açılır (Tauri'ye girmeden döner, ~9 MB). Bağlantı `minidumper` Unix soketiyle arka planda kurulur, ardından `crash-handler` (macOS Mach istisnaları ve SIGABRT, Linux işaretleri, Windows istisnaları) kurulur. Çökmede döküm izleyicide yazılır, yakalayıcı "işlenmedi" döner ve süreç sistemin olağan yoluyla sonlanır.
- Çözümleme: `minidump-processor` (sembol dosyası olmadan; çerçeve işaretçisi ve yığın taraması), Akış'ın kendi çerçeveleri izleyicide aynı programın sembolleriyle (`backtrace::resolve`, göreli adres + kendi yükleme adresi) adlandırılır. Program diskte değiştiyse (güncelleme) çözülmez. macOS'ta ASCII dışı yoldaki ana programın adı dökümde boş geldiği için boş ad ana program sayılır.
- Panik: kanca iletiyi, konumu ve (kancanın kendi çerçeveleri atılmış) yığını en çok 7 KB olarak izleyiciye yollar. `ping` kullanılmaz: macOS'ta yanıtı kaybolup çağıranı kilitliyordu. Ana iş parçacığındaki panikten sonra olay döngüsü durduğu için süreç `abort` edilir; izleyici 10 sn içindeki dökümü aynı rapora ekler.
- Donma: bekçi iş parçacığı saniyede bir `run_on_main_thread` ile damga koyar; damga 8 sn eskirse izleyiciye haber verir. Bekçinin kendi uykusu 3 sn'yi aştıysa (sistem uykusu) ya da panik kancası çalışıyorsa o tur sayılmaz. Bekçi ana iş parçacığının yığınını süreç içinden okur (macOS: `thread_suspend` + yazmaçlar + çerçeve işaretçisi zinciri, adlar `dladdr` ile; Windows x64 / ARM64: açılışta çoğaltılmış gerçek iş parçacığı tutamacı, `SuspendThread` + `GetThreadContext` + `RtlLookupFunctionEntry` / `RtlVirtualUnwind`, adlar `backtrace` ile, PDB yanındaysa dosya:satır; askıdayken bellek ayrılmaz) ve izleyiciye yollar. `sample` gibi başka sürece erişen araçlar kullanılmaz: yetki istemi açıp bekleyebiliyorlar. Toparlanınca süre eklenir. Oturum başına 10 dakikada en çok bir donma raporu.
- Raporlar `raporlar/<YYYYMMDD-HHMMSS>-<cokme|panik|donma>.txt` (+ `.dmp`), en yeni 10'u tutulur. Komutlar dosya yolu değil rapor kimliği alır (`valid_id`). Açılışta yeni rapor varsa `CrashReportsDialog` gösterilir; Genel → "Günlük ve sorun raporları" günlüğü ve raporları açar. Gönderim yalnızca derlemeye `AKIS_REPORT_URL` gömülüyse ve kullanıcı basarsa (JSON; bellek dökümü ayrıca işaretlenirse base64), Akış'ın proxy ayarıyla.

## Yazılımsal çizime düşme (0.8.0-dev, M2)

- `src-tauri/src/render.rs`, `main` başında (başka iş parçacığı yokken, WebView kurulmadan) çizim yolunu seçer. Durum veri klasöründe `cizim.json`'dadır (`off`, `fallback`, `pending`); makineye özgü olduğu için ayar aktarımına girmez.
- Linux (WebKitGTK): `/dev/dri` altında `renderD*` / `card*` yoksa ya da yazılımsal kipte `WEBKIT_DISABLE_COMPOSITING_MODE`, `WEBKIT_DISABLE_DMABUF_RENDERER`, `LIBGL_ALWAYS_SOFTWARE` tanımlanır. NVIDIA'nın kendi sürücüsü + Wayland'de yalnızca DMA-BUF kapatılır (boş pencere sorunu). Kullanıcının tanımladığı değişkenlere dokunulmaz.
- Windows (WebView2): yazılımsal kipte `--disable-gpu --disable-gpu-compositing`, wry'nin varsayılan `--disable-features=…` bayraklarıyla birlikte; yapılandırmadan kurulan pencerelere `generate_context!` sonrası, panele kurulurken. WebView2 aynı veri klasöründeki pencerelerde aynı bayrakları ister. Grafik kartı olmayan makinede WebView2 kendisi WARP / SwiftShader'a düşer.
- macOS: WKWebView'in çizimini sistem yönetir; ayar yalnızca efektleri azaltır ve hemen geçerli olur.
- Yedek: `render::plugin` (tek örnek eklentisinden sonra, pencereler kurulmadan) açılış sayacını artırır; arayüzün ilk commit'i (`render_ready`) ya da normal çıkış (`RunEvent::Exit`) sıfırlar. Art arda iki açılış çizilmeden biterse üçüncüsü yazılımsal kipe geçer ve kullanıcı açana dek öyle kalır. Akış açıkken başlatılan ikinci süreç sayılmaz.
- Arayüz (`src/lib/render.ts`): macOS dışında 2 sn sonra WebGL çizici adı okunur (`WEBGL_debug_renderer_info`); SwiftShader, llvmpipe, "Microsoft Basic Render Driver" ya da WebGL yoksa yazılımsal sayılır ve günlüğe yazılır. Yazılımsal çizimde `html[data-hafif]`: `backdrop-filter` kapalı, CSS canlandırmaları tek kare, Motion `reducedMotion="always"` (ana pencere ve panel). Genel → "Çizim": "Grafik hızlandırmayı kullan", bu açılışın durumu, gerekirse "Yeniden başlat" (`update::restart`).

## Uykudan uyandırma: yönetici onayı (0.8.0-dev, M2, E04)

- `src-tauri/src/wake.rs`; kuyruk penceresinde "Uykudan uyandır → Ayarla… / Kaldır". Kuyruk başlamadan 1 dakika önce uyandırır.
- macOS: `pmset schedule wakeorpoweron '<MM/dd/yy HH:mm:ss>' Akis` yönetici ister. Akış komutu `osascript … with administrator privileges` ile çalıştırır; parola sistemin kendi penceresine girilir, Akış görmez. Betiğe yalnızca sabit metin ve rakam/`/`/`:`/boşluktan oluştuğu denetlenen zaman girer.
- Uyandırmalar "Akis" sahibiyle kurulur; `pmset -g sched` çıktısından yalnızca onlar okunur. Yenisi kurulurken eskileri aynı onayda iptal edilir; sistemin ve başka uygulamaların uyandırmalarına dokunulmaz.
- Linux: `pkexec rtcwake --mode no --time <unix>` (kaldırma `--mode disable`); RTC'de tek alarm vardır. Windows: `SetWaitableTimer` (`fResume`, mutlak FILETIME) yönetici istemez, ama zamanlayıcı süreçle yaşar; Akış açıkken (tepside de) uyandırır. Kurulan zaman `windows_wake_at` ayarına yazılır, açılışta `wake::restore` ileride olanı yeniden kurar, geçmişi siler. Güç seçeneklerinde uyandırma zamanlayıcıları kapalıysa sistem uyanmaz.
- Tek seferliktir: `pmset repeat` sistemde tek kayıt tutar ve başka uygulamaların yinelenen olayını ezerdi.

## Tam ekranda açılır pencereleri erteleme (0.8.0-dev, M2)

- `src-tauri/src/fullscreen.rs`. Başka bir uygulama tam ekrandayken (oyun, sunum, film) Akış'ın kendiliğinden açtığı pencereler bekler; tam ekran bitince açılır. Kontrol 3 saniyede bir yinelenir.
- macOS: öndeki uygulamanın (Akış değilse) normal katmandaki ya da ekranı ele geçiren kalkan katmanındaki bir penceresi bir ekranı tümden kaplıyor mu (`CGWindowListCopyWindowInfo`; pencere adı okunmaz, ekran kaydı izni gerekmez). Tam ekran pencere ekranı çentiğin altından en alta dek kaplar; büyütülmüş pencere menü çubuğunun ve Dock'un (gizli Dock'un kenarda bıraktığı payın) içinde kalır. `NSApplication.currentSystemPresentationOptions` denendi: başka bir uygulama tam ekrandayken 0 döndüğü için kullanılmadı.
- Windows: `SHQueryUserNotificationState` (tam ekran Direct3D, sunum kipi, tam ekran meşgul uygulama). Linux'ta ortak bir ölçüt yok; ertelenmez.
- "İndirme tamamlandı" penceresi süresiz bekler; bekleme sırasında bitenler aynı pencerede toplanır. Kuyruk bitince geri sayımı en çok 1 saat bekler; bu sürede ne pencere öne gelir ne de uyku / kapatma işi yapılır. Sistem bildirimleri işletim sisteminin odak kiplerine bırakılır.
- Bekleme ve ardından pencereyi kurma `after_free` ile ayrı bir iş parçacığında yapılır (bekleme gerekmese de). Pencere eşzamansız bir görevin içinden kurulunca macOS'ta sessizce görünmüyordu.

## İndirme tamamlandı penceresi (0.8.0-dev, M2)

- `src-tauri/src/done.rs`, arayüz `src/done/` (ayrı giriş noktası `done.html`). İndirme bitince ekranın sağ altında (ana pencerenin ekranı, iş alanı içinde) küçük bir pencere açılır; odağı çalmaz, her zaman üstte, görev çubuğunda yok. Kapatılınca yok edilir.
- Tek indirme: Aç, Birlikte aç, Klasörde göster ve dışarı sürükleme kutusu (B08'in `drag_out` komutu çağıran pencereden sürükler). Birden çok: liste, toplam boyut, hepsini sürükleme.
- Birlikte eklenenler: çekirdek grup tutmaz; eklenme anları zincirleme 2 saniyeden yakın indirmeler bir grup sayılır. Grupta süren indirme varken biten bekletilir; son biten (ya da sürenin başarısız olması / durdurulması) özeti açar. Pencere açıkken biten başka indirmeler aynı pencereye eklenir (en çok 50).
- Pencere gösterildiyse ya da grup bekleniyorsa "İndirme bitti" sistem bildirimi gitmez. Susturma (30 dakika, 1 saat, 8 saat, Akış yeniden açılana kadar) bellekte tutulur ve bu bildirimi de susturur.
- Ayar (varsayılan açık) veri klasöründe `tamamlandi.json`; Genel ayarlar → Bildirimler.

## İlerleme penceresi (0.8.0-dev, M2)

- Çekirdek: `Planner::segments` etkin segmentlerin `[start, pos, end)` görünümünü verir; `download::{LiveConn, LiveDetail}` HTTP (çok bağlantı ve tek akış) ve FTP/FTPS ilerleme raporlarında saniyede en çok 4 kez `Event::Progress.detail` ile yayımlanır ve `Manager::live` önbelleğinde tutulur. `Manager::live_detail(id)` duraklatılmış indirmelerde `.akis.part.json`'daki kayıtlı aralıkları (`download::saved_ranges`) okuyarak harita çubuğunu sürdürür.
- Masaüstü: `src-tauri/src/progress.rs`, ayrı giriş noktası `progress.html?id=<id>` → `src/progress/Progress.tsx` ve `components/SegmentMap.tsx` (`capabilities/default.json` içinde `progress-*`). Ayar veri klasöründe `ilerleme.json` (`0600`, varsayılan `show_on_start: true`, `start_minimized: false`, `show_tabs: true`).
- Sekmeler (C04): "Bağlantılar" ve "Bitince" (dosyayı aç, klasörde göster, Akış'tan çık, uyut, hazırda beklet, kapat; pencere gizlense de indirme bitince uygulanır, sistem eylemleri `shell::start_countdown` ile 60 sn geri sayımlı ve O08 tam ekran ertelemelidir); "Sekmeleri gizle / göster" pencereyi `460 ↔ 258` mantıksal piksel arasında daraltır.
- Kendiliğinden açılma en çok 4 açık pencereyle sınırlıdır ve başka uygulama tam ekrandayken açılmaz (O08). Pencere her indirme için kendi başlık yüzdesini ve görev çubuğu ilerlemesini (B15) günceller; indirme bitince kapanır (C05 devralır); kapatıldığında ya da "Tepsiye gizle" seçildiğinde WebView yok edilir, indirme arka planda sürer.

## Sesler (0.8.0-dev, M2)

- `src-tauri/src/sounds.rs`, ayar veri klasöründe `sesler.json` (`0600`, varsayılan kapalı; dosya yolları makineye özgü olduğu için ayar aktarımına girmez).
- Dört olay: `done` (indirme bitti), `failed` (başarısız), `queue_started` (kuyruk başladı), `queue_stopped` (kuyruk durdu ya da bitti). `sounds::restore` başlangıçta kuyrukların ilk durumunu kaydeder; `Event::Queues` yalnızca bilinen kuyrukların durum değişimini (`false → true` / `true → false`) seslendirir. Aynı olay 1,5 saniyeden sık çalmaz.
- Çalma Akış'ı bekletmez: macOS'ta `/usr/bin/afplay` (ayrı iş parçacığında beklenir, zombi kalmaz), Windows'ta `PlaySoundW` (`SND_ASYNC`), Linux'ta `canberra-gtk-play` / `paplay`.
- Arayüz: `components/SoundsSection.tsx` (Genel → Bildirimler altında, iki dilli); olay başına anahtar, dosya seçici (`sounds_pick`), "Dinle" (`sounds_preview`) ve sistem sesine sıfırlama.

## Görünüm (0.8.0-dev, M2)

- `src-tauri/src/appearance.rs`, veri klasöründe `gorunum.json` (ekrana ve kişiye özgü; ayar aktarımına girmez). Renk kipi (sisteme uy, açık, koyu) uygulamanın teması olarak verilir: pencere çerçevesi ve web görünümünün `prefers-color-scheme` değeri ondan gelir, CSS tek bir `@media` kuralıyla iki kipi çizer. Açılışta pencere görünmeden uygulanır; yanlış renkte kare görünmez. Menü çubuğu paneli de aynı kipte.
- Arayüz boyutu %100–200 ana pencerenin web görünümü yakınlaştırmasıdır; park edilip yeniden kurulan pencereye de uygulanır. ⌘+ / ⌘− / ⌘0 (Ctrl ile) arayüzde, macOS'ta Görünüm menüsünde de; olay arayüzde tüketildiği için iki kez işlemez.
- Yazı tipi, yazı boyutu, kenar yumuşatma ve hareket CSS'te (`src/lib/appearance.ts`): `--font-sans`, `--yazi` (tüm `text-*` boyutları onunla çarpılır; sabit piksel boyutlar da `text-13` gibi tema boyutlarıdır), `html[data-sistem-yumusatma]`, `html[data-az-hareket]`. Liste satır yüksekliği yazıyla büyür. Kullanıcının yazdığı yazı tipi adı Rust'ta süzülür (tırnak, ters bölü, noktalı virgül, ayraç, denetim karakteri yok; 64 karakter).
- İlk çizim kayıtlı görünümü en çok 800 ms bekler; okunamazsa varsayılanla açılır.

## Yardım menüsü (0.8.0-dev, M2)

- macOS menü çubuğu `src-tauri/src/menu.rs`: Tauri'nin İngilizce hazır menüsü yerine Türkçe Akış, Düzen, Görünüm, Pencere, Yardım. Hazır öğeler (kes, kopyala, gizle, çık) sistemin; Akış'a özgü öğeler `akis:<eylem>` kimliğiyle ana pencereyi öne getirip `akis://menu` olayını yollar. Pencere ve Yardım menüleri Tauri'nin kimlikleriyle kurulur (macOS pencere listesi ve yardım araması). Windows ve Linux'ta menü çubuğu yok; aynı öğeler araç çubuğundaki Yardım düğmesinde.
- Kullanım kılavuzu `src/help/kilavuz.md`, sorun giderme rehberiyle aynı okuyucu ve pencere (`HelpDialog doc`). `akis:help-<konu>` kılavuzdan rehberin konusuna geçer.
- Klavye kısayolları (`ShortcutsDialog`): tablo koddaki tuşlardan elle tutulur; tuş adları platforma göre (⌘ ⌥ ⇧ / Ctrl Alt Shift). Pencereyi göster / gizle kısayolu tercihten okunur.
- Sorun bildir (`ReportDialog`, `crash::problem_report`): kullanıcının yazdığı açıklama, sürüm, işletim sistemi, mimari, taşınabilir kip ve `logs::redact`'tan geçmiş son 200 günlük satırı. Gönderilmez, kopyalanır; çökme raporlarına bağlantı verir.
- Hakkında (`AboutDialog`): sürüm, güncelleme denetimi (`UpdateSection`), gizlilik (`src/help/gizlilik.md`), üçüncü taraf lisansları. Liste `scripts/licenses.py` ile üretilir (`src/help/lisanslar.json`: akis-desktop'un normal Rust bağımlılıkları, tüm platformlar, ve masaüstü arayüzünün npm çalışma bağımlılıkları); ayrı parça olarak yalnızca açılınca yüklenir. Bağımlılık değişince betik yeniden çalıştırılır.

## Pencere durumu (0.8.0-dev, M2)

- `src-tauri/src/winstate.rs`, veri klasöründe `pencere.json`: ana pencerenin dış konumu ve iç boyutu (mantıksal piksel), büyütülmüş mü, arayüzün durumu (`ui`). Ekrana özgü olduğu için ayar aktarımına girmez.
- Açılışta pencere gösterilmeden yerine konur. Başlık çubuğundan en az 120×32 piksellik bir şerit bugünkü ekranlardan birinin iş alanında görünmüyorsa (ekran çıkarıldı, çözünürlük değişti) pencere ana ekranın ortasına, ekrana sığan boyutla açılır.
- Taşıma ve boyutlandırma 400 ms durulunca, kapatırken ve çıkarken kaydedilir. Büyütülmüşken normal boyut ezilmez; simge durumundaki, gizli ya da tam ekran pencere kaydedilmez. Park edilen pencere (P01) bellekteki konumla yeniden kurulur.
- Arayüz (`lib/uistate.ts`): kenar çubuğu genişliği (168–360 px, sürükle, ok tuşları, çift tıkla varsayılan) ve görünürlüğü (araç çubuğundaki düğme, ⌥⌘S / Ctrl+Alt+S), seçili görünüm, sıralama. Okunurken doğrulanır; artık olmayan kuyruk ya da kategori Tümü'ne döner. Sütunlar tercihlerde kalır (B02).

## İlk açılış penceresi (0.8.0-dev, M2)

- Tek pencere (`SetupDialog`), ilk açılışta bir kez; Genel ayarlardan yeniden açılır. Durum veri klasöründe `kurulum.json` (`src-tauri/src/setup.rs`): görüldü mü, izin verilen araçlar, uzantısı önerilecek tarayıcılar. Makineye özgü olduğu için ayar aktarımına girmez.
- Dil: `LanguagePicker` ile Türkçe / İngilizce seçimi (`Preferences.language`, varsayılan sistem diline göre).
- Video yardımcı araçları (yt-dlp, FFmpeg, gallery-dl, JavaScript çalışma zamanı: deno, node, bun, qjs): `PATH` ve paket yöneticilerinin bilinen klasörlerinde (Homebrew, MacPorts, `~/.local/bin`, `~/.deno/bin`, `~/.bun/bin`, `~/.volta/bin`, nvm'nin Node sürümleri yeniden eskiye, Scoop, WinGet, snap) aranır; göreli `PATH` girdileri atlanır. Hiçbiri çalıştırılmaz ya da indirilmez; her biri ayrı onay kutusudur, video indirme (M6) yalnızca izin verilenleri kullanacak.
- Tarayıcılar bilinen kurulum yollarından bulunur (macOS `/Applications` ve `~/Applications`, Windows Program Files ve `%LOCALAPPDATA%`, Linux program adları). Uzantı (M3) gelene kadar her tarayıcı için "hazır olunca öner" saklanır; şimdilik pano izleme (isteğe bağlı) önerilir.
- "Başla" seçimleri kaydeder; pencereyi kapatmak yalnızca görüldü sayar, izin vermez.

## Sorun giderme rehberi (0.8.0-dev, M2)

- Metin tek kaynakta: `apps/desktop/src/help/sorun-giderme.md` (depoda belge olarak da okunur). Konular `## Başlık {#kimlik}`; `[etiket](akis:eylem)` uygulamada düğme, `[etiket](#kimlik)` başka konuya geçiş. Eylemler: `diagnose`, `logs`, `connections`, `network`, `general`, `clock`.
- `src/lib/guide.ts` küçük bir Markdown alt kümesini (başlık, paragraf, liste, kalın, kod, bağlantı) bloklara ayırır; HTML yorumlanmaz, metin React'le metin olarak çizilir. Rehber ilk açılışta ayrıştırılır (`?raw` ile pakete girer, ~10 KB).
- `HelpDialog`: solda arama (Türkçe küçük harfle, her sözcük geçmeli) ve konular, sağda konu. İçerik geçişi çıkış canlandırmasını beklemez: pencere arkadayken WebKit kare üretmez ve `AnimatePresence mode="wait"` geçişi takılıyordu.
- Açılış: araç çubuğunda "Sorun giderme" ve hata kartındaki "Sorun giderme" bağlantısı (`lib/help.ts`: `openHelp`, hata kodundan konu `topicFor`). Saat ve günlük eylemleri rehberi kapatmaz; diğerleri kapatıp ilgili pencereyi açar.

## Güncelleme (0.8.0-dev, M2)

- `tauri-plugin-updater` (Ed25519 / minisign). Anahtar ve adres `plugins.updater` ayarındadır; depoda ikisi de boştur, yayın derlemesinde `--config` ile verilir ve ikiliye gömülür (çalışırken değiştirilemez). Boşken `update_status` "Bu derlemede güncelleme…" der ve ağa çıkılmaz. `requireSignedVersion: true`: imzanın güvenilir yorumundaki sürüm duyurulanla eşleşmezse kurulmaz (eski imzalı paketi yeni sürüm diye sunma saldırısı).
- Masaüstü `src-tauri/src/update.rs`: `Updates` durumu (`Status`: unavailable, idle, checking, current, available, downloading, restarting, failed) her değişimde `akis://event` `{kind: "update"}` olarak yayımlanır. `spawn` açılıştan 20 sn sonra ve saatte bir bakar, son denetim 24 saatten eskiyse ve `Preferences::check_updates` açıksa denetler. İstek Akış'ın elle girilmiş proxy'sinden geçer ("Proxy yok" seçiliyse doğrudan). `install_update` indirir, `Update::install` imzayı doğrulayıp yerinde değiştirir; macOS'ta eski süreç çıkınca küçük bir kabuk komutu yeni sürümü `open -n` ile önde açar (Tauri'nin `open -g` yeniden başlatması pencereyi başka pencerelerin altında bırakır, WebKit örtülü pencereyi çizmez), diğerlerinde `request_restart`.
- Kurulum yöntemi (`decide`, saf): taşınabilir kip, macOS'ta salt okunur / geçici yol (DMG, App Translocation), Windows'ta NSIS kaldırıcısı olmayan kopya (zip), Linux'ta Flatpak (`/.flatpak-info`), Snap (`SNAP`), `dpkg-query -S` / `rpm -qf` sahibi olan dosya ve `tar.gz` için `Install::Manual` ve ne yapılacağı; AppImage (`APPIMAGE`), yazılabilir macOS `.app` ve NSIS kurulumu kendiliğinden.
- Arayüz `components/UpdateControls.tsx`: `UpdateBanner` ana pencerede (yeni sürüm, indirme çubuğu, hata), `UpdateSection` Genel → "Güncellemeler" (tercih, durum, notlar, "Şimdi denetle", "Şimdi güncelle").
- Yayın: `createUpdaterArtifacts` ve `TAURI_SIGNING_PRIVATE_KEY` ile Tauri `.app.tar.gz` / NSIS / AppImage için `.sig` üretir (CLI imzalarken ayardaki açık anahtarla doğrular, bu yüzden aynı `--config` gerekir); `scripts/package.py latest --url-base …` bunlardan `latest.json` yazar. CI anahtar ve adresi depo sırrı / değişkeninden alır.

## Dağıtım paketleri (0.8.0-dev, M2)

- `tauri.conf.json` `bundle.targets`: `app`, `dmg` (macOS), `nsis` (Windows), `deb`, `rpm`, `appimage` (Linux); Tauri her platformda yalnızca kendi biçimlerini üretir. Windows kurulumu `installMode: both` ile kullanıcıya "yalnızca ben / bu bilgisayardaki herkes" seçimini sorar (tüm makine yönetici ister), dili sistemden seçer (Türkçe, İngilizce), WebView2 yoksa önyükleyiciyle sessiz kurar.
- `scripts/package.py` (yalnızca standart kitaplık): `paketle --target <üçlü>` Tauri çıktılarını `target/paketler/Akis-<sürüm>-<os>-<mimari>.*` adıyla toplar; Windows'ta `Akis.exe` (+ `akis-cli.exe`) zip'i ve `akis-data/` klasörlü taşınabilir zip'i, Linux'ta `akis-desktop`, `akis-cli`, `.desktop` ve simgeli `tar.gz`'yi üretir; klasördeki her dosya için `SHA256SUMS.txt` yazar. CLI arşivde `akis-cli` adını alır: Windows'ta `Akis.exe` ile `akis.exe` büyük/küçük harf duyarsız dosya sisteminde çakışır. `winget --url-base … --license …` aynı klasördeki kurulumlardan WinGet 1.9 bildirimlerini (`tr-TR` varsayılan dil, `nullsoft`) yazar.
- `.github/workflows/paketler.yml`: `v*` etiketi ya da elle; matris macOS `universal-apple-darwin` (`app,dmg`), Windows `x86_64` / `i686` / `aarch64` (`nsis` + CLI), Linux `x86_64` / `aarch64` (`deb,rpm,appimage` + CLI; `libwebkit2gtk-4.1`, `libayatana-appindicator3`, `librsvg2`, `libdbus-1` gerekir). Çıktılar iş eseri olarak bırakılır. İmzalama, noter onayı ve sürüm yayımlama henüz yoktur.
- Taşınabilir kip AppImage'da `APPIMAGE` ortam değişkenindeki asıl dosyanın yanına bakar (AppImage geçici bağlama noktasından çalışır).

## Taşınabilir kip (0.8.0-dev, M2)

- Çekirdek `state.rs`: `portable_dir()` çalışan programın yanındaki `akis-data` (`PORTABLE_DIR`) klasörünü arar; macOS'ta `X.app/Contents/MacOS/…` için `X.app`'in yanına bakar. `default_db_path` önce `AKIS_DB`'ye, sonra bu klasöre bakar; `AKIS_DB` verilmişse (testler) taşınabilir kip kapalıdır. Klasör kullanıcı tarafından oluşturulur; Akış kendiliğinden kipe geçmez.
- Masaüstü `src-tauri/src/portable.rs`: klasör bir kez bulunur (`OnceLock`). `prepare()` `main`'in başında Windows'ta `WEBVIEW2_USER_DATA_FOLDER`'ı ayarlar. Varsayılan indirme klasörü `akis-data/İndirilenler`, küçük resim önbelleği `akis-data/önbellek`. Kipte `Manager` `MemoryStore` ile çalışır (parola anahtar deposuna yazılmaz). `login.rs` kipte oturum açılışı öğesini `Unavailable` gösterir ve açmayı reddeder (açık kalmışsa kapatılabilir). `portable_info` komutu klasörü ve macOS App Translocation durumunu arayüze verir.

## Ayarları taşıma (0.8.0-dev, M2)

- Çekirdek `manager/transfer.rs`: `export_settings` → (JSON metni, `SettingsSummary`); `inspect_settings` denetler ve özet verir; `import_settings` önce her bölümü denetler, sonra ağ, kurallar, kategoriler, tercihler sırasıyla uygular. Biçim `SettingsFile` (`akis_settings` sürümü, yoksa ya da daha yeniyse reddedilir; en çok 1 MB). Olmayan bölüm değişmez.
- Sırlar: dışa aktarmada proxy adresindeki kimlik bilgisi silinir (şemasız `kullanıcı:parola@sunucu` dahil), adı `auth` / `token` / `secret` / `session` / `api-key` / `cookie` içeren başlıklar ve `trusted_certs` yazılmaz, kısayol boş yazılır. İçe aktarmada dosyadaki `trusted_certs` atılır, yereldeki aynı sitenin onayları, gizli başlıkları ve proxy parolası (adres aynıysa) korunur; kısayol yerel kalır; `watch_clipboard` içe aktarmayla açılmaz.
- Masaüstü `src-tauri/src/transfer.rs`: `export_settings_file` (kaydetme penceresi), `copy_settings` (`arboard`), `pick_settings_file`, `paste_settings` (yalnızca okur ve denetler), `import_settings`. Arayüz `components/SettingsTransfer.tsx` Genel penceresinin sonunda; uygulandıktan sonra sayfa yeniden yüklenir.

## Performans ölçümü (0.8.0-dev, M2)

- Bütçeler, yöntem ve son sonuçlar `docs/PERF.md`'de; ölçüm `scripts/perf.py`, sahte veritabanı `crates/akis-core/examples/seed.rs`.
- `AKIS_PERF` tanımlıyken masaüstü işaretleri stderr'e yazar (`src-tauri/src/perf.rs`, `src/lib/perf.ts`); tanımsızken ölçüm kodu çalışmaz.
- Liste arayüze 1.000'erlik sayfalarla gelir: `list_downloads { after: [created_at, id], limit }` → `Manager::list_page` → `Store::list_page` (`ORDER BY created_at DESC, id DESC`, satır değeri karşılaştırmasıyla). `limit` verilmezse eski tek parça yanıt.

## Arayüz dili (0.8.0-dev, O05)

- Kullanıcı kararıyla şimdilik yalnızca Türkçe ve İngilizce desteklenir. Çekirdek `Preferences::language` (`Language`: `system`, `tr`, `en`; varsayılan `system`) ayar tablosunda saklanır; sistem dili `tr*` ise Türkçe, değilse İngilizce seçilir.
- Arayüz (`src/lib/i18n.ts`): metinler yerinde `t(tr, en)` ile çift yazılır; modül yüklenirken dilin bilinmesi için son seçim `localStorage` (`akis-dil`) içinde önbelleklenir, açılışta tercih okununca fark varsa yeniden yüklenir. Dil değişince `akis://language` olayı ana pencere, menü çubuğu paneli ve "İndirme tamamlandı" penceresini aynı dile geçirir.
- Yerleşik kuyruk ve kategori adları veritabanında Türkçe kalır; arayüzde görünen ad `src/lib/names.ts` ile çevrilir. Yardım ve gizlilik belgelerinin İngilizcesi `src/help/en/` altındadır.
- Rust tarafı (`src-tauri/src/lang.rs`): `NSLocale::preferredLanguages` (macOS), `GetUserDefaultUILanguage` (Windows) veya `LC_*`/`LANG` (Linux) üzerinden sistem dilini çözüp `Preferences::language` ile birleştirir. Dil değişince (`set_preferences` ya da `import_settings`) `lang::apply` macOS menü çubuğunu (`menu::build`), tepsi menüsünü (`shell::refresh_language`), macOS bildirim düğmelerini (`notify::set_language`) ve açıksa tamamlandı penceresinin başlığını anında yeniler. Hata açıklamaları (`explain::explain_in`) ve ağ teşhisi (`Manager::diagnose_in`) çekirdekte iki dillidir.

## Tema sistemi (0.8.0-dev, O02)

- Masaüstü `src-tauri/src/theme.rs`: 6 özgün hazır tema (`akis`, `murekkep`, `kagit`, `cam`, `mercan`, `kontrast`), hepsi açık/koyu çift paletli ve WCAG 2.2 kontrast eşiklerini karşılar. Başka ürünlerin ya da işletim sistemlerinin temaları taklit edilmez.
- Kullanıcı tema dosyaları veri klasöründe `temalar/<kimlik>.json` (`0600`, en çok 256 KB, `akis_theme: 1`). Desteklenen alanlar: `inherits` (en çok 8 derinlik, döngüde `"akis"`e düşer), `seeds` (`background`/`foreground`/`accent`/`destructive`/`success` tohumlarından otomatik 14 rollü palet), 14 `ColorRoles` (`#RGB`/`#RRGGBB`/`#RRGGBBAA` sıkı doğrulama; ham CSS dizgeleri atılır), `metrics` (`radius`, `density`, `border_width`), `controls` (`style`, `focus_ring`), `icons` (`outline`/`bold`/`minimal`) ve `high_contrast`.
- İçe aktarma (`parse_import`): Akış JSON, Base16 YAML/JSON ve pywal `colors.json` otomatik tanınır. Komutlar: `themes_list`, `theme_active`, `theme_import_file`, `theme_import_clipboard`, `theme_export_file`, `theme_copy`, `theme_delete`.
- `appearance.rs` içindeki `Appearance.theme` seçili temayı `gorunum.json` içinde saklar; değişimde `akis://theme` olayı yayımlanır. Arayüz `src/lib/appearance.ts` tüm pencerelerde (`main`, `panel`, `done`, `progress`) `prefers-color-scheme` + `Appearance.scheme` birleşimine göre 14 `--color-*` değişkenini, `--theme-radius`/`--theme-border-w`/`--theme-ring-w` değerlerini ve `data-icons`/`data-controls`/`data-density`/`data-high-contrast` özniteliklerini anında uygular. Seçici ve paylaşma araçları `components/ThemeSection.tsx` (Genel → Görünüm).

## Klavye ve metin bağlam menüsü (0.8.0-dev, O03)

- `components/TextContextMenu.tsx`: dört pencere köküne de (`main`, `panel`, `done`, `progress`) bağlanır. Metin girdilerinde sağ tık, `ContextMenu` ve `Shift+F10` ile Kes / Kopyala / Yapıştır / Sil / Tümünü seç menüsünü kısayol ipuçlarıyla açar (`adding::clipboard_read` / `adding::clipboard_write`); React kontrollü değerleri yerel setter + `input` olayıyla günceller.
- `components/ui/dialog.tsx`: küresel diyalog yığını (yalnızca en üstteki pencere `Esc` ile kapanır), `Tab`/`Shift+Tab` odak tuzağı, kapanışta önceki odağa dönüş, `Ctrl+Tab` ile `[role="tablist"]` sekmelerinde gezinme ve `tablist` ok tuşları.
- Ana pencere ve liste: `⌘B`/`Ctrl+B`, `F1`, `F3`, `F10`, araç çubuğunda ok tuşları ve `F4`/`Alt+↓`, kenar çubuğunda ok tuşları, indirme tablosunda `Ctrl+Ok` (odak) + `Ctrl+Space` (seçimi çevir) + `Ctrl+M` / `⇧⌘M` (taşı).

## Ekran okuyucu erişilebilirliği (0.8.0-dev, O04)

- Sade görünüm (varsayılan, `Preferences.show_advanced` kapalı): `components/SimpleList.tsx` her satırda durum cümlesi ve o an yapılacak tek düğmeyi gösterir, `components/Welcome.tsx` boş listede indirmenin üç yolunu anlatır. Kenar çubuğu, kuyruklar, sütunlu tablo ve ayrıntı paneli gelişmiş görünümdedir; sütun süzgeci ve sıralaması sade listede uygulanmaz.
- Sanallaştırılmış tablo (`components/DownloadTable.tsx`): `role="grid"` üstünde `aria-activedescendant`, `role="rowgroup"`, hücrelerde `aria-colindex`, satırlarda `aria-rowindex` ve eksiksiz `aria-label`. Görünür aralığın dışına atlanan odaklı satır (`PageDown`, `End`, yazarak atlama) DOM'da tutularak `aria-activedescendant` kopması engellenir ve `useLayoutEffect` aynı karede kaydırır; kibar canlı bölge (`aria-live="polite"`) satır geçişlerini duyurur.
- `components/ContextMenu.tsx`: `aria-activedescendant` ile klavyeyle gezilen menü öğesi ekran okuyucuya bildirilir.
- Tüm pencerelerde (`App`, `Panel`, `Done`, `Progress`) açılış içeriğini ilk okumada duyuran kibar canlı özetler, anlamlı `header`/`main`/`footer` bölgeleri ve ana pencerede indirme listesine atlama bağlantısı.

## Simgeler, boş durumlar ve tarayıcı logoları (0.8.0-dev, O06)

- `components/BrowserLogo.tsx`: dış görsel gerektirmeyen vektör tarayıcı logoları (Chrome, Chromium, Safari, Firefox, Edge, Brave, Opera, Vivaldi, Arc); `SetupDialog`'da bulunan tarayıcıların yanında gösterilir.
- `components/ui/icon-select.tsx`: `ContextMenu` tabanlı, klavyeyle (`F4` / `Alt+↓` / oklar) yönetilen ikonlu açılır liste; ana pencere üst çubuğunda başlatma / kuyruk seçicisi olarak kullanılır. `FilterPopover` seçenekleri de durum, kategori, kuyruk, site, klasör ve tarih ikonlarıyla gösterilir.
- 12 yerleşik kategorinin tümü `components/add/parts.tsx` `ICONS` haritasıyla kenar çubuğunda (`Sidebar.tsx`) ve süzgeçlerde kendi simgesini taşır. Ana liste, süzgeç, arama, görünüm/kuyruk/kategori boş durumları ile site kuralları ve geçmiş boş durumları simge ve açıklama sunar.

## Yüzen bırakma hedefi penceresi (0.8.0-dev, A10)

- Masaüstü `src-tauri/src/drop_target.rs`: `drop-target` etiketiyle ayrı, her zaman üstte, görev çubuğuna girmeyen küçük WebView penceresi (`drop.html` → `src/drop/DropTarget.tsx`, `capabilities/default.json` içinde yetkili). Açık/kapalı durumu ve son konumu `birakma.json` (`0600`) içinde tutulur; kayıtlı konum artık hiçbir ekranın iş alanında değilse sağ üst köşeye yerleştirilir.
- Pencere üstüne tarayıcıdan sürüklenen metin / `text/uri-list` bağlantıları ya da `.ef2`/`.txt`/`.lst` liste dosyaları bırakılınca `drop_target_submit` yükü `DropTargetState.pending` içine yazar, ana pencereyi öne getirir (`shell::show_main`) ve `akis://drop` olayı yollar (`drop_target_take` park edilmiş pencere açılışında da veriyi kaçırmaz).
- Açma/kapatma: ana pencere üst çubuğu düğmesi, macOS `Görünüm → Bırakma Hedefi Penceresi` (`menu.rs`) ve `⌥⌘D` / `Ctrl+Alt+D` kısayolu.

## Mini pencere (0.8.0-dev, P01)

- `src-tauri/src/mini.rs` + `mini.html` → `src/mini/Mini.tsx`: `mini` etiketli, her zaman üstte, görev çubuğuna girmeyen pencere. İndirmeler `akis://event` olaylarıyla, torrentler olay yollamadığı için `mini_snapshot` ile okunur (inen varken 1 sn, yokken 4 sn); `Manager::unfinished_torrents` parça haritasını taşımaz.
- Arayüz içeriğinin yüksekliğini `mini_fit` ile bildirir (64–360 nokta). Ekranın alt yarısındaki pencerenin alt kenarı, üst yarıdakinin üst kenarı sabit kalır. Yer, yükseklik ve açık durumu `mini.json` (`0600`).
- `core:window:allow-start-dragging` izni: `data-tauri-drag-region` bu izin olmadan yalnızca macOS'un başlık şeridinde sürükler.

## İzlenen torrent klasörü (0.8.0-dev, K01)

- `manager/torrent_watch.rs`: `TorrentSettings.watch_dir` doluysa `run_torrent_watch` klasöre 3 sn'de bir bakar (yeni bağımlılık yok, dosya olayı dinlenmez). Boyutu ve zamanı iki bakışta aynı kalan dosya eklenir. Görülenler `torrent_watch_seen` ayarında (ad → boyut, zaman); klasörden kalkan ad unutulur, klasör okunamazsa hiçbiri unutulmaz.

## Kuyruk ve araç çubuğu menüleri (0.8.0-dev, E02, B17)

- macOS menü çubuğu (`src-tauri/src/menu.rs`): `Kuyruklar / Queues` alt menüsü tüm kuyrukları canlı durumlarına göre (`Başlat / Durdur`) listeler ve `Event::Queues` (`shell.rs`) ya da dil değişimi (`lang.rs`) geldiğinde `menu::refresh` ile anında yenilenir. Tepsi sağ tık menüsü (`shell.rs`) aynı kuyruk listesiyle birlikte bırakma hedefi aç/kapa öğesini sunar.
- Ana pencere (`App.tsx`): araç çubuğunda her görünümde erişilebilen bölünmüş Kuyruğu başlat/durdur düğmesi ve tüm kuyruklar + Zamanlayıcı alt menüsü açan ok düğmesi; üst çubukta Genel, Bağlantılar, Ağ, Kategoriler, Sütunlar, Zamanlayıcı ve Bırakma hedefini tek yerde toplayan Ayarlar menüsü.

## Gizli pencere indirmeleri ve kategori klasörü (0.8.0-dev, B16, F02)

- **B16**: `rules::DownloadSettings::private` (`#[serde(default)]`) gizli pencereden gelen indirmeyi işaretler. `Manager::add` ve `Manager::update_settings` bu kayıtlardaki `Cookie`/`Set-Cookie` başlıklarını diske yazmadan önce söker (`strip_cookies`) ve yalnızca aktarım süresince bellekteki `Manager.private_headers` haritasında saklar; indirme bitince, silinince ya da süreç kapanınca silinir. `DownloadTable` satırında `HatGlasses` simgesi, `Inspector`'da bilgi rozeti görünür.
- **F02**: `Preferences::remember_category_folder` (`CategoriesDialog`, CLI `--remember-category-folder`) açıkken bir kategori için açıkça seçilen yeni klasör o kategorinin klasörü olarak kaydedilir ve sonraki indirmelerde kendiliğinden kullanılır.
- **E01**: Senkronizasyon kuyruğu (`QueueKind::Sync`) başlatılınca bitmiş kayıtların sunucu damgaları (`download::SyncStamp`, ayar tablosunda `sync_stamps`) üzerinden `download::check_remote_change` (`HEAD` + `If-None-Match` / `If-Modified-Since`, 405/501'de yoklama, FTP'de boyut) çalıştırılır; değişmeyenler atlanır, değişen ya da diskte olmayanlar `prepare_redownload` ile güvenle yeniden indirilir.

## Tarayıcı entegrasyonu ve güvenli IPC (0.8.0-dev, M3)

- **Güvenli yerel IPC (`src-tauri/src/ipc.rs`)**: Token dosyası kullanılmaz (§10). macOS ve Linux'ta `0700` klasör altında `0600` izinli Unix soketi + eş UID doğrulaması (`getpeereid` / `SO_PEERCRED`); Windows'ta uzak istemcileri reddeden named pipe. 4 bayt LE uzunluk önekli JSON çerçeveleme (üst sınır 1,5 MiB) ve 1 MiB parçalı toplu liste birleştirici (`BatchBuffer`). Tarayıcıdan gelen indirmeler `Manager::add` üzerinden geçerek site kurallarını (C08), gizli pencere çerez koruması bayrağını (B16) ve isteğe bağlı tarayıcı proxy'sini (D02) uygular.
- **Native Messaging köprüsü (`src-tauri/src/nmhost.rs`)**: `akis-desktop --native-host` kipi Tauri / WebView kurulmadan çalışır. Çağıran uzantının kökenini izinli listeyle doğrular (§10); Akış kapalıyken indirme veya açma isteği gelirse `akis-desktop /startup` başlatıp en çok 20 sn bekler, ulaşılamazsa `fallback: true` dönerek indirmeyi tarayıcıda bırakır (L11).
- **Kullanıcı onaylı kurulum ve teşhis (`src-tauri/src/browsers.rs`, `extension.rs`, `BrowsersDialog.tsx`)**: Açılışta hiçbir tarayıcıya sessizce yazılmaz (§2.18). "Bağla" seçilen tarayıcının Native Messaging manifestini ve `0700` başlatıcıyı (`<data_dir>/akis-nmhost`) yazar, ikiliye gömülü uzantıyı `<data_dir>/uzanti/<aile>` klasörüne açar ve üç adımı gösterir. Uzantı ilk kez ses verince (`Hello`) `bagli.json`'a yazılır, satır "Bağlı" olur. Uzantının kimliği `manifests/chromium.json` içindeki `key` ile sabittir (`extension::CHROMIUM_ID`; özel anahtar saklanmaz, mağaza yayını kapsam dışı). Akış güncellenince klasör yenilenir, uzantı sürüm farkını `get_config` yanıtında görüp kendini bir kez yeniden yükler: **uzantı dosyaları değişince `manifests/*.json` sürümü de artırılmalıdır**, yoksa tarayıcı eski arka plan betiğini kullanır. Linux Snap/Flatpak açıklaması (L13), uçtan uca teşhis ve onarım (L12) aynı penceredendir.
- **En az ayrıcalıklı MV3 uzantı (`extensions/akis-browser/`)**: Zorunlu izinler `activeTab`, `scripting`, `downloads`, `nativeMessaging`, `storage`, `contextMenus`; hiçbiri sayfa okumaz (`activeTab` yalnızca panel ya da sağ tıkla o sekmeye izin verir). Bütün siteler, `cookies`, `webRequest` (Firefox'ta `proxy`) paneldeki anahtarlarla sorulur.
- **Yakalama ve güvenli devir (`background.js`)**: Chromium'da `downloads.onDeterminingFilename` (gerçek ad ve boy bilinir, tarayıcı beklerken dosyayı kaydetmez), Firefox'ta `onCreated`. Akış'a eklenen indirme `download_state` ile en çok ~6 sn izlenir (`handoffVerdict`): başarısız olursa ya da boyu tarayıcınınkinden farklıysa kayıt `discard` ile atılır ve tarayıcı sürdürür; bu sürede bildirim, bitiş penceresi ve bitiş işleri susar (`ipc::rejected_trial`). Aynı bağlantı yeniden istenirse yarım kalan sürdürülür, bitmişse numaralı adla iner (`add_from_browser`). POST ile istenen dosya (webRequest izni varsa bilinir) hiç denenmez.
- **Safari (`extensions/akis-browser/safari/`)**: Uzantı `Akış.app/Contents/PlugIns/AkisSafari.appex` içinde gelir; `tauri.conf.json`'daki `beforeBundleCommand` (`safari/build.mjs`) derleyip imzalar. Korumalı alandaki `SafariWebExtensionHandler`, `sendNativeMessage` iletilerini `ipc.sock`'a aktarır (yalnızca Akış'ın veri klasörüne ve `ipc.sock`'a erişir; `network.client` Unix soketini kapsamadığından soket izni `Akis.entitlements`'ta `sbpl` kuralıyla verilir, internet izni yoktur); Akış kapalıysa sessiz açılış işareti bırakıp uygulamayı açar. Safari'de `downloads` ve `webRequest` yoktur: dosya bağlantısına tıklama `content.js`'te yakalanır (`click_download`), Akış alamazsa tıklama tarayıcıda yinelenir.
- **Sayfa yerine dosya denetimi (`ipc::page_instead_of_file`)**: Uzantısı dosya olan bağlantıdan HTML gelirse (oturum sayfası) devir geri alınır ve indirme tarayıcıda sürer.
- **Video düğmesi (`content.js`)**: `scripting.registerContentScripts` ile yalnızca izinli sitelerde; kayıt kaybolursa betik her uyandığında onarılır. YouTube'da beğen düğmesinin yanına, Shorts'ta altına yerleşir (`likeSpot`; bulunamazsa videonun üstünde kalır). Menü `popover` ile üst katmanda açılır. `videoTarget` sırası: video sayfasının adresi, doğrudan dosya, sekmede görülen HLS/DASH, sayfa adresi. Kaliteler `video_info`, indirme `add_video` işiyle gelir.

## Bağlantı toplayıcı ve paketler (0.8.0-dev, M4: G01–G08)

- **Çekirdek (`crates/akis-core/src/manager/grabber.rs` + `ftp::list_dir_raw`)**: Tek URL ya da çoklu metin bloğundan paketler çıkarır: web sayfaları (`href`/`src`/`data-src`), HTTP/HTTPS "Index of" ve FTP/FTPS/FTPES (`MLSD` + Unix/DOS `LIST`) klasör taraması (derinlik 0–10, varsayılan 3, döngü korumalı, uzantı filtresi), Hugging Face model/veri seti/alt klasörleri (sabit commit SHA sabitleme, LFS SHA-256, isteğe bağlı token, 429 `Retry-After`), GitHub Release (`latest` + etiket + `digest` SHA-256), Google Drive paylaşılan klasörleri (Docs/Sheets/Slides/Drawings dönüşümü ve 50 öğe sınırı uyarısı). Çok parçalı arşivler (`.partN.rar`, `.7z.001`, `.zip.001`, `.tar.gz.001`, `.r00`) tek arşiv paketinde, diğerleri kaynak/sayfa veya "Çeşitli dosyalar" paketinde gruplanır. `check_grab_links` eşzamanlı HEAD yoklamalarıyla durum ve `text/html` bilgisini döner.
- **Masaüstü (`adding.rs`, `LinkGrabberDialog.tsx`, `App.tsx`)**: `grab_links`, `check_grab_links`, `grab_add_packages` komutları. Paket kutuları ad, klasör (karışık türlerde kategori klasörleri), yalnızca bellekte tutulan arşiv parolası (`ARCHIVE_HINTS`, diske yazılmaz), bitince aç/çöpe at seçenekleri, 404 işareti kaldırma, web sayfalarını gizleme, büyütülebilir pencere ve Başlat / Kuyruğa ekle / İptal eylemlerini sunar (`⇧⌘G` / `Ctrl+Shift+G` ve araç çubuğu düğmesi).
- **Click'n'Load (G09, `crates/akis-core/src/manager/cnl.rs`, `src-tauri/src/cnl.rs`)**: Varsayılan kapalı, yalnızca `127.0.0.1:9666` üzerinde dinler (`cnl.json` `0600`). `/jdcheck.js`, `/flash/add` ve `/flash/addcrypted2` uçlarını destekler; `jk` anahtarı JS çalıştırmadan ayıklanıp yerleşik FIPS-197 AES-128-CBC ile çözülür. Site başına 10/dk hız sınırı, 500 bağlantı ve 256 KB gövde sınırı uygular; döngüsel/özel/link-local/CGNAT SSRF adreslerini atar; bilinmeyen siteler `CnlApprovalDialog` ile (İzin ver / Engelle / Şimdilik değil) onaylanır ve bağlantılar kendiliğinden denetlenmeden Bağlantı Toplayıcı'da açılır.
- **Güvenli arşiv çıkarma, test ve ZIP onarma (G10, `crates/akis-core/src/manager/extract.rs`, `src-tauri/src/extract_ui.rs`, `ArchiveSection.tsx`)**: Yerleşik ZIP (Store/Deflate + CRC-32), TAR (USTAR/PAX/GNU), `.tar.gz`/`.tgz`, tek `.gz`; `.xz`/`.tar.xz`, `.7z`, `.rar` ve şifreli arşivler için güvenli mutlak yoldan otomatik bulunan ya da kullanıcıca seçilen `7-Zip`/`xz` (`env_clear()`, kabuksuz çalıştırma). Tüm girişler `safe_entry_path` ile path traversal, mutlak yol, sürücü harfi, sembolik bağ ve Windows aygıt adlarına karşı reddedilir ve izole hazırlık klasöründen hedefe taşınır. Bölünmüş arşivlerde tüm kardeş parçalar bitmeden açılmaz (`collect_split_parts`); 4 GB'a kadar otomatik bütünlük testi, tutan parolayı listenin başına taşıyan parola yöneticisi, yerinde açma/çöpe atma ve `Manager::repair_damaged_zip` (bozuk ZIP girişlerini yalnızca ilgili HTTP `Range` kadar yeniden indirip CRC-32 doğrulamasıyla yerinde yamalama) desteklenir.

## Site modülleri, Debrid ve yol kapsamlı girişler (0.8.0-dev, M4: H01–H03)

- **Site modülleri (H01, `crates/akis-core/src/manager/hosts.rs`)**: Google Drive (büyük dosya virüs uyarısı `confirm`/`uuid`, kota aşımı açıklaması, tarayıcı çereziyle özel dosya), MediaFire, Rapidgator (Debrid yönlendirme), LuluStream (`Referer` ile akış), Gofile (konuk jetonu + içerik çözümü) ve `archive.org` (metadata → orijinal dosya).
- **Debrid hesapları (H02, `hosts.rs`, `AccountsDialog.tsx`, `FileInfoDialog.tsx`)**: Real-Debrid, AllDebrid, Premiumize, TorBox ve Mega-Debrid. Hesap üst verisi SQLite'ta (`debrid_accounts`), sırlar yalnızca `SecretStore`'da tutulur. Kodla oturum açmada `validate_official_auth_url` yalnızca servisin resmi HTTPS alan adının açılmasına izin verir. Dosya bilgisi penceresinde etkin hesap rozeti ve "doğrudan indir (Debrid atla)" anahtarı görünür; magnet gönderimi ve servis bakımında 1 saate kadar artan bekleme takvimi desteklenir.
- **Yol kapsamlı girişler ve taşınabilir kasa (H03, `manager/adding.rs`, `secrets.rs::EncryptedVault`)**: `Login.path_prefix` HTTP/HTTPS ve FTP/FTPS adreslerinde en uzun segment uyumlu önek eşleşmesi yapar; parolalar arayüzde gizlenir. Taşınabilir kipte sırlar `<akis-data>/kasa.enc` (`0600`) dosyasında PBKDF2-HMAC-SHA256 (200.000 yineleme) + AES-256-GCM ile şifreli saklanır.

## BitTorrent ve RSS otomasyonu (0.8.0-dev, M4: K01–K08)

- **Bencode, SHA-1, `.torrent` oluşturucu, Magnet ve IP engel listesi (`crates/akis-core/src/manager/bencode.rs`)**: Dış bağımlılık eklemeden derinlik (64) ve boyut (10 MB, K06) korumalı Bencode kodlayıcı/çözücü, FIPS 180-4 SHA-1 (`btih`) ve SHA-256 (`btmh` v2) özetleme, `create_torrent` (K07, `akis torrent-create` + `akis torrent-info`), P2P aralık + CIDR destekli `IpBlocklist`, SSRF koruyucu (`is_allowed_peer`, `is_allowed_tracker_url`) ve yalnızca ana sürüm gösteren `CLIENT_USER_AGENT` (`Akis/0`).
- **Oturum yönetimi ve K08 dosya güvenliği (`crates/akis-core/src/manager/torrent.rs`)**: Çakışan kullanıcı dosyalarının üzerine asla yazmaz (`non_colliding_name` + `owned_by_akis`), silerken yalnızca Akış'ın oluşturduğu dosyaları siler, `OpenFilePool` ile açık dosya bütçesini sınırlar, duraklatılmış torrentlerin bitmiş parça bit haritasını kalıcı saklar. Gerçek SHA-1 `recheck_torrent`, ilk ve son parçayı öne alan `next_sequential_pieces`, BEP-3 HTTP `reannounce_torrent` ve sonradan dosya seçimi / ad-uzantı ayrı yeniden adlandırma desteklenir.
- **RSS otomasyonu (`crates/akis-core/src/manager/torrent_rss.rs`, K04)**: RSS 2.0/Atom besleme ayrıştırıcısı, joker ve regex içermeli/içermemeli kurallar, `1x5-8` / `S01E05` / `S01E05-E12` bölüm aralığı süzgeci, bölüm tekilleştirme (`seen_keys`), kural klasörü ve başlatmadan ekleme.
- **Masaüstü (`torrent_ui.rs`, `TorrentDialog.tsx`, `App.tsx`)**: Üst çubukta BitTorrent düğmesi ve doğrudan `magnet:?` algılama; 5 sekmeli torrent inceleme (Dosyalar, Eşler, Tracker'lar, Parçalar haritası, Genel), RSS kuralları ve Ayarlar/Güvenlik ekranı.

## Otomasyon, aria2 JSON-RPC ve MCP (0.8.0-dev, M5: M02–M05)

- **Yerel otomasyon HTTP API'si (M03, `crates/akis-core/src/manager/api.rs`, `docs/automation-api.schema.json`)**: Varsayılan kapalı; yalnızca `127.0.0.1:17420` üzerinde dinler. `SecretStore`'da saklanan Bearer jetonu zorunludur (`constant_time_eq`); `Origin` başlığı taşıyan tarayıcı istekleri 403 ile reddedilir. İndirme listesi (`file_exists`, `private`, durum/kategori/arama), parçalı toplu ekleme (`/downloads/batch`), eylemler, kuyruklar, istatistikler, Link Grabber (`/grab`), site/Debrid çözümü (`/resolve`), torrentler ve yayımlanan JSON Şeması (`/api/v1/schema`) uçlarını sunar.
- **aria2 JSON-RPC 2.0 + Metalink (M04, `crates/akis-core/src/manager/aria2.rs`)**: Varsayılan kapalı; `127.0.0.1:6800` (isteğe bağlı LAN). `token:<secret>` zorunludur, web sayfaları (`Origin`) 403 ile reddedilir, `on-download-*`/`on-bt-*` gibi kabuk komutu seçenekleri sessizce yok sayılır. `addUri`, `addTorrent`, `addMetalink` (RFC 5854/v3 XML ayrıştırıcı — ayna ve SHA-256 desteği), `pause`/`unpause`/`remove`, `tell*`, `getFiles`/`getUris`/`getServers`/`getPeers`/`getGlobalStat`, seçenek okuma/değiştirme, `purge`/`removeDownloadResult` ve `system.multicall`/`listMethods`/`listNotifications` desteklenir.
- **MCP sunucusu (M05, `crates/akis-core/src/manager/mcp.rs`, `akis mcp`, `POST /mcp`)**: JSON-RPC 2.0 stdio ve Streamable HTTP üzerinden 21 araç sunar: §9 şemasının 16'sı (`search_downloads`, `get_download`, `add_download`, `add_torrent`, `pause`, `resume`, `retry`, `move`, `remove` [`destructiveHint: true`], `queue_*`, `get_stats`, `explain_failure`, `list_rules`, `dry_run_rule`) ve `get_quota`, `get_throttle`, `set_throttle`, `list_plugins`, `list_protocols`.
- **Masaüstü ve CLI (`automation.rs`, `AutomationDialog.tsx`, `crates/akis-cli/`)**: Ayarlar → Otomasyon, aria2 ve MCP ekranında sunucular açılıp kapatılır, jeton/gizli anahtar kopyalanıp yenilenir ve MCP yapılandırma bloğu tek tıkla kopyalanır. CLI `add --private`, `status`, `pause`, `start`, `remove`, `delete`, `torrent-info`/`get`/`create`, `api`, `aria2` ve `mcp` komutlarını sunar.

## Video, ses, canlı akış ve yardımcı araçlar (0.8.0-dev, M6: I01–I14)

- **Yardımcı araç yöneticisi (I11, `crates/akis-core/src/manager/tools.rs`)**: `yt-dlp`, `FFmpeg`, `FFprobe`, `gallery-dl` ve JS çalışma zamanları (`deno`/`node`/`bun`/`qjs`) yalnızca mutlak yollar ve bilinen sistem klasörlerinde aranır (göreli `PATH` atlanır, §10). SHA-256 doğrulamalı atomik ikili kurulumu (`install_verified_binary`), kullanımdayken değiştirme kilidi (`ToolUseGuard`), `.prev` geri alma (`rollback_binary`), özel ikili / `yt-dlp` yapılandırma yolu, ölçülü bağlantıda güncelleme atlama ve temizlenmiş ortamlı süreç başlatma (`safe_tool_command`) desteklenir. Güncelleme (`update_tool`, CLI `update-helpers yt-dlp|deno|all`, Yardımcı Araçlar sekmesindeki Kur/Güncelle): `official_source` yt-dlp'yi ve Deno'yu GitHub "son sürüm" dosyalarından alır; önce aynı sürümün SHA-256 listesi (`SHA2-256SUMS`, `.sha256sum`, PowerShell biçimi dahil, `parse_sums`) indirilir, liste tutmazsa diske bir şey yazılmaz. Deno ZIP'i bellekte açılır (`zip_member`, CRC-32 denetimli). Yalnızca `https` (düz `http` yalnızca 127.0.0.1); özet listesi 256 KB, dosya 512 MB ile sınırlı. Kopya veri klasöründe `araclar/` altına (`akis.db`'nin yanı) kurulur; `<ad>.sha256` damgası kaynak ve ikili özetini tutar, değişmeyen kaynak yeniden indirilmez, elle değiştirilen kopya güncel sayılmaz. Yeni kopya `--version`'a yanıt vermezse önceki kopyaya dönülür. Kendiliğinden güncelleme isteğe bağlıdır (varsayılan kapalı): açılıştan bir dakika sonra, günde en çok bir kez, yalnızca Akış'ın kurduğu araçlar; ölçülü bağlantıda atlanabilir. Hazır resmî dosyası olmayan sistemlerde paket yöneticisi komutu önerilir (`install_hint`).
- **Video, ses, altyazı, bölüm ve kesim çekirdeği (I01–I08, I12–I14, `crates/akis-core/src/manager/video.rs`)**: `looks_like_video_url` video sayfalarını algılar; `parse_ytdlp_json` çözünürlük/kap/kodek/fps/HDR/tam-veya-tahmini boyut/"En uyumlu (H.264 + AAC)"/ses dilleri/altyazı (>20 uyarısı + `vtt_to_srt`)/bölümler ve `drm_protected` ("Korumalı") alanlarını çıkarır. Kısmi indirme (`estimate_clip_size`, `clip_filename_suffix`, hızlı/tam kesim), 50'şerli oynatma listesi (`probe_playlist`), tarayıcı/profil çerezi ve 403'te çerezsiz yeniden deneme (I12), alan adı başına güncel UA metni hatırlama (I13, TLS taklidi yok) ve yol sınırı kısaltması (`shorten_title_for_path`, I14) çekirdektedir.
- **Video indirme işi (`crates/akis-core/src/manager/video_run.rs`)**: Video, `settings.video` (`VideoSpec`) taşıyan sıradan bir kayıttır; `Manager::launch` HTTP motoru yerine `run_video`'yu çağırır, böylece ilerleme, duraklatma, kuyruk, bildirim ve hata açıklaması öbür indirmelerle aynıdır. yt-dlp kendi süreç grubunda çalışır, satır satır şablonla (`AKISDL`/`AKISPP`/`AKISFILE`) izlenir, iptalde grubu (FFmpeg dahil) durdurulur, 120 sn susarsa zaman aşımı verir. Ara dosyalar `<klasör>/.akis-video-<no>` içindedir; sürdürme oradan yapılır, bitince ve kayıt silinince kalkar. Çözümleme yanıtı 20 dakika bellekte tutulup `--load-info-json` ile verilir (site ikinci kez sorulmaz); çerezli yanıt saklanmaz. Varsayılan sıralama `res:<yükseklik>,fps,vext,proto,vcodec:h264,channels:2,acodec:m4a` (aynı çözünürlükte MP4 yeğlenir; VP9/MKV'yi QuickTime açamaz); FFprobe yoksa kapak eklenmeden iner; FFmpeg yoksa tek parça sürüm iner. `classify` İngilizce yt-dlp hatasını `video_*` kodlarına çevirir. `Manager::add` tek video sayfasını ve `.m3u8`/`.mpd` adresini kendiliğinden video yapar (`is_video_page`).
- **Araç kaynakları**: macOS'ta yt-dlp'nin klasör sürümü (`yt-dlp_macos.zip`) `<araç>-<özet>` klasörüne açılır ve `<araç>` ona bağlantıdır (tek dosyalık sürüm her açılışta ~5 sn harcıyordu, bu ~0,2 sn). FFmpeg ve FFprobe `ffmpeg.martin-riedl.de`'den: "son sürüm" yönlendirmesi önce çözülür, özet aynı adresin `.sha256`'ından okunur. Dosyalar 2 MiB'lık parçalarla 6 bağlantıdan iner (kopan ya da 10 sn susan parça başka bağlantıdan yinelenir; olmazsa tek bağlantı). Aynı araç aynı anda bir kez kurulur (`install_lock`), süren kurulumlar `tool_installs` ile arayüze yüzde olarak gösterilir. ZIP'ten çıkan yollar ve bağlantılar klasör dışını gösteremez. gallery-dl kendi ekibinin derleme deposundan (`gdl-org/builds`) alınır; yanında özet dosyası olmadığından SHA-256 GitHub'ın sürüm bilgisindeki `digest` alanından okunur (`parse_sums`).
- **Paralel HLS/DASH motoru ve canlı yayın kaydı (I09–I10, `crates/akis-core/src/manager/streams.rs`)**: M3U8 ayrıştırıcı (`parse_hls_playlist`), DASH MPD ayrıştırıcı (`parse_dash_mpd`), YouTube ≤ 10 MiB aralık planlayıcı (`plan_youtube_chunks`), FIPS-197 AES-128-CBC parça çözme (`decrypt_hls_segment`) ve kaldığı yerden süren paralel HLS indirici (`download_hls_stream`). Canlı yayın kaydı (`record_live_hls`, `merge_live_parts`) `.ts` olarak kaydeder; durdurulunca FFmpeg ile MP4'e paketleyip FFprobe ile süre denetler, başarısız olursa `.ts` dosyasını korur.
- **Masaüstü (`src-tauri/src/video_ui.rs`, `components/VideoDialog.tsx`, `lib/mediaTypes.ts`, `App.tsx`)**: Üst çubukta Video düğmesi ve adres çubuğunda video sayfası otomatik algılama; Video, 50'şerli Oynatma listesi, Resim galerisi ve Araçlar sekmeleri (`components/video/`); eksik araçlar tek düğmeyle kurulur (`SetupCard`), kalite düğmeleri `lib/video.ts`, `LiveRecorders` ile eşzamanlı canlı kayıt yönetimi ("Durdur ve kaydet").
- **Resim galerileri (J01–J02, `crates/akis-core/src/manager/gallery.rs` ve `gallery_run.rs`, `components/GalleryTab.tsx`)**: Galeri, `settings.gallery` (`GallerySpec`) taşıyan sıradan bir kayıttır; video gibi `Manager::launch` içinden `run_gallery_record` ile yürür, ilerleme (`LiveDetail.items`: "37 / 120 resim"), duraklatma, kuyruk ve hata açıklaması öbür indirmelerle aynıdır. gallery-dl yalnızca listeler (`--resolve-json`, satır satır JSON; iç içe albümler çözülür), resimler Akış'ın kendi HTTP motoruyla 4'er 4'er iner ve listeleme bitmeden başlar. Resmin istediği başlıklar (Referer) kullanılır; galeri sayfasının çerezi başka sunucuya gönderilmez. Her galeri kendi klasörüne iner. Alınan resimler `gallery:<özet>` ayarında adrese göre tutulur: aynı adres yeniden verilince ya da kayıt listeden silinip eklenince yalnızca yeniler gelir, kullanıcının sildiği resim geri gelmez, klasör silinmişse hepsi yeniden iner; gizli indirmede saklanmaz. gallery-dl hata olsa da 0 ile çıktığı için çıktıdaki hata satırları okunur (`gallery_*` kodları). 404 veren resim atlanıp geçmişe yazılır, öbür hatalar işi "eksik" bitirir ve yeniden denenince yalnızca eksikler istenir. Site 429/503 verirse (Wikimedia özgün boy resimlerde verir) iş durmaz: `Retry-After` kadar, yoksa 30 sn'den katlanarak beklenir (`Stage::Waiting`, "Site dinleniyor"), kalan resimler tek tek alınır; 30 dakikadan uzun ya da arada resim inmeden üçten çok beklemede hata verilir. gallery-dl'in önbelleği araç klasöründedir (`--cache-file`); ağ hatasından sonra kendi içinde çökerse asıl neden uyarı satırından okunur (`real_cause`). Bitmiş galerinin yolu klasördür; açma, taşıma ve yeniden adlandırma klasörle çalışır. CLI: `gallery-get`.

## Uzaktan kontrol, headless sunucu ve Cihaza Gönder (0.8.0-dev, M6: N01–N04)

- **Uzaktan kontrol sunucusu (N01, `crates/akis-core/src/manager/remote.rs`, `src-tauri/src/remote_ui.rs`, `RemoteDialog.tsx`)**: Varsayılan kapalıdır; açıldığında yalnızca LAN IP'lerini (`is_lan_ip`) kabul eder (varsayılan port `8463`), çapraz kökenli web sayfalarını `403` ile engeller. 6 haneli tek kullanımlık eşleştirme kodu + `akis://pair?...` QR URI ve SHA-256 cihaz parmak izi üretir; eşleşen cihazların yalnızca jeton SHA-256 özeti saklanır. Kaldırıldığında veya telefondan `"Bu cihazı unut"` (`/api/forget-self`) çağrıldığında bir sonraki istekten itibaren anında `401` ile reddedilir. Yerleşik mobil web arayüzü (`GET /`) URL, magnet, `.torrent`, indirme listesi ve kuyruk denetimi sunar.
- **Cihaza Gönder açık protokolü (N03, `remote.rs`)**: `_akis._tcp.local.` her açılışta değişen geçici kimlikle yalnızca gönderme penceresi açıkken ve kapanışından 60 sn sonrasına kadar etkinleşir. `/api/about`, `/api/add` ve `/api/file` uçları üzerinden bitmemiş indirmeler adresle, magnet'ler magnet olarak, bitmiş dosyalar ise 4 MiB'lık kaldığı yerden devam eden parçalar + tam dosya SHA-256 doğrulamasıyla (uyuşmazlıkta `422`) aktarılır. Alıcı `store_restricted` bildiriyorsa kısıtlı video kaynakları önce göndericide indirilip dosya olarak aktarılır.
- **Headless sunucu ve dağıtım (N02, `crates/akis-cli/src/extra.rs`, `deploy/Dockerfile`, `deploy/unraid-akis.xml`)**: `akis serve` tüm bayrakları ve `AKIS_DATA`, `AKIS_DOWNLOADS`, `AKIS_LISTEN`, `AKIS_PORT`, `AKIS_HOSTS`, `AKIS_CATEGORIES`, `AKIS_ARIA2*` ortam değişkenlerini okur; Docker imajı köksüz `USER 1000:1000` ile `/config` ve `/downloads` bağlar. CLI ayrıca `pair`, `devices`, `pair-with`, `send`, `unpair` komutlarını sunar (`M02` tam).
- **Uzantı uzak sunucu hedefi (N04, `extensions/akis-browser/`)**: Uzantının Ayarlar panelinde 6 haneli kodla uzak Akış sunucusu eşleştirilir; etkinleştirildiğinde yakalanan indirmeler ve açılır paneldeki indirme listesi doğrudan eşleşmiş uzak sunucuya bağlanır.

## Akış fark özellikleri (0.8.0-dev, §6 & §13 P1/P2)

- **Bildirime dayalı kural motoru, bildirim kanalları ve antivirüs (`manager/pipeline.rs`, `pipeline_ui.rs`, `PipelineDialog.tsx`)**: Alan adı, uzantı, boyut, kategori, kaynak, regex ve saat penceresi koşulları; SHA-256 doğrulama, antivirüs taraması (`clamdscan`/`clamscan`/`MpCmdRun`/özel, macOS karantinası korunur), arşiv çıkarma, şablonlu taşıma (`{date}`/`{host}`/`{title}`/`{ext}`/`{category}`/`{repo}`), onaylı betik (`approved: true`, `env_clear()`, zaman aşımı) ve 5 bildirim kanalı (Webhook, ntfy, Telegram, Discord, SMTP — sırlar `SecretStore`'da). Deneme kipi (`dry-run`) ve 200 satırlık kalıcı eylem günlüğü desteklenir; `shell.rs` `Status::Done` anında kuralları çalıştırır.
- **SHA-256 içerik kopya tespiti ve yan dosya özet/imza keşfi (`manager/integrity.rs`)**: Tamamlanan dosyaların SHA-256 dizini farklı URL/addan inen özdeş dosyaları ayırır (`same_url`); `discover_sidecar_integrity` `.sha256`/`.sha256sum`/`SHA256SUMS(.txt)` (GNU/BSD) ve `.minisig`/`.asc`/`.sig` yan dosyalarını otomatik bulup doğrular.
- **İstatistik paneli, birleşik zaman çizelgesi ve `⌘K` Komut Paleti (`manager/stats.rs`, `StatsDialog.tsx`, `PropertiesDialog.tsx`, `CommandPalette.tsx`)**: Son 24 saat / 7 gün / 30 gün / tüm zamanlar toplam hacim, ortalama hız, başarı oranı, kategori dağılımı ve en hızlı/en yavaş sunucular; çekirdek olayları + kural eylemlerini adım süre farklarıyla (`delta_ms`) birleştiren zaman çizelgesi; `⌘K`/`Ctrl+K` küresel arama paleti.
- **Ölçülü bağlantı, HLS önizleme / yalnız altyazı ve başka yöneticilerden içe aktarma (`manager/metered.rs`, `streams.rs`, `video.rs`, `manager/importers.rs`)**: Hotspot/ölçülü ağ politikaları (`AllowAll`/`PauseAll`/`SmallFilesOnly` + yardımcı güncelleme atlama); inen ardışık HLS parçalarından `.ts` önizleme + yalnız SRT altyazı indirme; aria2 `.session`, JDownloader `.crawljob`, Motrix JSON ve tarayıcı geçmişi JSON/CSV içe aktarımı.
- **DRR öncelik sınıfları ve yerel torrent akış sunucusu (`manager/priority.rs`, `manager/torrent_stream.rs`)**: Yüksek/Normal/Arka plan (4:2:1 ağırlık) Shreedhar-Varghese Deficit Round-Robin (`DrrScheduler`) ve saat aralığına göre profil planı; yalnızca `127.0.0.1` üzerinde `Origin` korumalı, RFC 7233 `206 Partial Content` destekli ve torrenti otomatik sıralı kipe alan HTTP Range akış sunucusu. **İzle** düğmesi `torrent_watch_target` ile karar verir (dosya tamsa dosya, değilse akış); oynatıcıyı masaüstündeki `player.rs` seçer. Özel torrente (BEP 27) genel ve kullanıcı listesindeki tracker'lar eklenmez; eski kayıtlardakileri motor başlarken çıkarır.
- **Uçtan uca şifreli ayar eşitlemesi ve açık benchmark paketi (`manager/sync.rs`, `SyncDialog.tsx`, `scripts/benchmark.py`, `.github/workflows/benchmark.yml`)**: Sıfır sır sızıntısıyla PBKDF2-HMAC-SHA256 (200.000 yineleme) + AES-256-GCM `.akis-sync` (`0600`) dışa/içe aktarımı (betik onay sıfırlama ve zaman damgası çakışma koruması); yerel HTTP Range laboratuvar sunucusu üzerinde `akis`/`curl`/`aria2c`/`wget` hız + fazla indirme (≤ %1) + SHA-256 karşılaştırması ve CI gerileme alarmı.
- **Metalink 4 / RFC 6249, BEP 52 / WebSeed / NAT-PMP-PCP ve Yeni Protokoller (`manager/metalink.rs`, `manager/bt_extra.rs`, `manager/protocols.rs`)**: `.meta4` XML + RFC 6249 `Link`/`Digest`/`Repr-Digest` keşfi ve parça doğrulama; BEP 52 v2/hybrid 16 KiB SHA-256 Merkle ağacı & `piece layers`, BEP 19 HTTP Range WebSeed (v1 ve v2; dolgu dosyaları istenmez) ve canlı UDP NAT-PMP (RFC 6886) / PCP (RFC 6887) port eşleme; WebDAV `PROPFIND`/`GET`, AWS S3 SigV4 / presigned URL, seçenek-enjeksiyon korumalı SFTP ve SMB.
- **BitTorrent v2 magnet'leri (`manager/bt_v2.rs`, `bt_wire.rs`, `bt_engine.rs`)**: `btmh` magnet'inde üst veri tam SHA-256 ile doğrulanır; saf v2'de üst veride bulunmayan parça katmanları `LayerFetch` ile eşlerden istenir (BEP 52 ileti 21–23, en çok 512 özetlik parçalar) ve her yanıt dosyanın `pieces root`'una kadar kanıtlanır. Bozuk özet gönderen eş engellenir, reddeden ya da susan eşe 30 sn sorulmaz. Akış da paylaşırken aynı istekleri yanıtlar (`LayerTree`; yalnızca parça katmanı, parçadan küçük yaprak istekleri reddedilir; BEP 52 en az iki özet dese de libtorrent sondaki tek parçayı tek başına istediği için tek özet de yanıtlanır). Melez torrent yalnızca `btmh` ile eklenmişse üst veriden sonra oturum v1 özetiyle yeniden kurulur, bilinen eşler taşınır. Üretilen magnet saf v2'de `btmh`, melezde `btih` + `btmh` taşır.
- **Tedarik zinciri, Weblate i18n, 3D sunucu haritası, OS ekosistemleri, protokol önbelleği ve WASM eklenti sanal alanı (`scripts/sbom.py`, `scripts/i18n_check.py`, `ServerMapDialog.tsx`, `manager/ecosystem.rs`, `manager/protocol_cache.rs`, `manager/plugins.rs`, `manager/wasm_vm.rs`)**: CycloneDX 1.5 SBOM + SLSA v1.0 provenance CI; Weblate insan gözden geçirme ve RTL doğrulaması; `React.lazy` 3D ortografik sunucu haritası; macOS Finder etiket xattr / `kMDItemWhereFroms` + `Referer` / Quick Look / App Intents, Windows `Zone.Identifier` ADS / PowerShell / Jump List ve Linux `xdg.origin` + `xdg.referrer` / Flatpak / D-Bus; indirme sırasında otomatik `Alt-Svc` protokol öğrenme; Ed25519 imzalı yetenek tabanlı WASM eklentileri için yakıt sayaçlı (`OutOfFuel`) ve 4 MiB bellek sınırlı saf-Rust bayt kodu yürütücüsü (`WasmSandbox`).
- **Canlı hız sınırlayıcı, dönen kota, AppImage zsync delta, uykudan uyandırma, kapsamlı WebSocket/OpenAPI 3.1 API, iOS ve açılış kod bölme (`manager/throttle.rs`, `manager/zsync.rs`, `power.rs`, `manager/api.rs`, `manager/mcp.rs`, `docs/openapi-3.1.json`, `apps/ios/`, `App.tsx`)**: HTTP motoruna doğrudan bağlı `TokenBucket` ve dönen N-saatlik kota defteri (`C11`/`C12`); `update.rs` içinde Ed25519 imza doğrulamalı 64 KiB blok farkı AppImage güncelleyici (`P06`); Windows `CreateWaitableTimerW`, macOS `pmset` ve Linux `rtcwake` uykudan uyandırma zamanlayıcısı (`E04`); `Read`/`Write`/`Admin` kapsamlı Bearer jetonları + RFC 6455 `/api/v1/ws` canlı olay akışı + OpenAPI 3.1.0 + 21 araçlı MCP sunucusu; Swift 6 `apps/ios` (`AkisRootView`, `RemoteClient`, N03 4 MiB + SHA-256); 34 diyalogun `React.lazy` ile ayrılmasıyla `main.js` %82 küçültüldü (`566 kB → 102 kB`, `docs/PERF.md`, `docs/BENCHMARKS.md`, `docs/adr/0001–0006`).










