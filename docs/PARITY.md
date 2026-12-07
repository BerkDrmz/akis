# Akış: MDM ile özellik eşdeğerliği durumu

Kaynak: `MDM-GELISTIRME-PROMPTU.md` §12 (142 madde). Her satır yeni (Rust + Tauri) Akış içindir.

- **Durum:** `yok` / `kısmi` / `tam` / `bilinçli fark`.
- **Swift 0.7.0:** eski Swift sürümünde bu maddenin bir kısmı varsa ne olduğu. Bu davranışlar yeni sürüme taşınacak ve testleri yeniden yazılacak.
- **Fark:** prompt'ta "(fark)" diye işaretli; MDM'deki gibi değil, prompt'ta yazan biçimde yapılır.
- Bağımlı maddeler altyapısının geldiği taşta kapanır.

## Ürün kararları (2026-12-05)

| Karar | Seçim |
|---|---|
| Teknoloji | Rust çekirdek + Tauri 2 masaüstü; macOS, Windows, Linux |
| Gizlilik | HTTP (şifresiz), FTP, tarayıcı çerezi aktarımı, otomatik yakalama ve pano izleme **isteğe bağlı ve varsayılan kapalı**; açarken kullanıcıya ne verdiği gösterilir |
| Kapsam | §12'nin tamamı ve §13'ün tamamı, kilometre taşı sırasıyla |
| Swift sürümü | `main` dalında ve `swift-0.7.0` etiketinde; bu dalda `legacy/swift/` altında referans |

## Nezaket (§4.2)

- `Retry-After` (saniye veya HTTP tarihi) uyulur; 300 sn'den uzunsa beklemeden hata verir. Bekleme duraklatmaya hemen yanıt verir.
- Site başına üstel geri çekilme: 30 sn × 2^düzey, en çok 30 dk, en az `Retry-After`. Bu sürede o sitenin indirmeleri "Sırada — site dinleniyor" olur, başka siteler etkilenmez.
- Test: `tests/sites.rs` retry_after_is_honoured, too_long_retry_after_stops_at_once, refusing_site_is_rested.

## Tablo

Durum değerleri: `yok`, `kısmi`, `var`, `ertelendi` (kullanıcı kararıyla sonraya bırakıldı).

| Kimlik | Madde | Durum | Taş | Swift 0.7.0 | Fark | Test |
|---|---|---|---|---|---|---|
| A01 | Bağlantı ekleme penceresi: panodaki adresle önceden dolsun, son 20 adres, kimlik doğrulama (kullanıcı adı/paro… | var | M2 | çok satırlı ekleme | Ekleme penceresi (⌘N): çok satırlı alan, açılınca panodaki bağlantılarla dolar (yalnızca kullanıcı açınca okunur), son 20 adres. 401 dönen sitede kullanıcı adı/parola sorulur; parola Anahtar Zinciri / Credential Manager / Secret Service'te, yalnızca o köke HTTPS ile gider, başka siteye yönlendirmede düşer | `tests/adding.rs` login_is_asked_saved_and_sent_only_to_its_site, recent_lists_keep_twenty_newest_first |
| A02 | Şemalar: http, https, ftp, ftps, ftpes, magnet; thunder://, flashget://, qqdl:// çözümlemesi. | kısmi | M2 |  | http/https indirilir; `thunder://`, `flashget://`, `qqdl://` çözülür; ftp/ftps/ftpes ve magnet tanınır, nedeniyle "eklenemez" listesinde gösterilir. Eksik: FTP (A14) | `links.rs` decodes_download_manager_schemes, ftp_and_magnet_are_listed_with_a_reason |
| A03 | Adres bir video sayfasıysa video penceresi, galeri sayfasıysa galeri penceresi, sıradan web sayfasıysa bağlant… | yok | M4/M6 |  |  | |
| A04 | Dosya bilgisi penceresi: ad, boyut, tür, kategori (yeni kategori oluşturma dahil), "Farklı kaydet" (son 20 kla… | var | M2 |  | Dosya bilgisi penceresi: tek küçük istekle (Range 0-0) ad (Content-Disposition, ham UTF-8 dahil), boyut, tür, sürdürülebilirlik; kategori (yeni kategori oluşturma), klasör (son 20 klasör + sistem seçicisi), boş alan çizgisi (128 MB pay), aynı ad / uzun yol uyarısı, yok olan klasör için onay, not; Başlat / Sonra <kuyruk> / Vazgeç (⌘↵) | `tests/adding.rs` inspect_reports_name_size_type_and_folder |
| A05 | Dosya bilgisi penceresi kapatılabilsin (kapalıysa indirme doğrudan başlar veya kuyruğa girer). Pencere açıkken… | var | M2 |  | Genel → "Eklerken dosya bilgisi penceresini göster" ya da pencerede "Bir daha gösterme"; kapalıysa doğrudan başlar/kuyruğa girer. Dış programdan gelen bağlantı da bu pencerede onaylanır |  |
| A06 | ZIP önizleme: arşivin içinden yalnızca seçilen dosyaları indir, CRC ile doğrula. | yok | M2 |  |  | |
| A07 | "Sonra indir" ve kuyruk seçme paneli. | var | M2 | tarihli başlatma | Ekleme alanında ve dosya bilgisi penceresinde "Hemen başlat" / "Sonra: <kuyruk>"; tarihli başlatma kuyruğun zamanlamasıyla (E03); CLI `get --queue [ID]` | `tests/queues.rs` queue_runs_in_order_with_a_limit |
| A08 | Pano izleme (dosya türü listesine uyan bağlantılar). | var | M2 |  | Genel → "Panoyu izle" (varsayılan kapalı): türü bir kategoriye uyan (Genel hariç) bağlantı kopyalanınca üstte "Ekle / Yok say" önerisi; kapalıyken pano hiç okunmaz, açılışta var olan içerik yeni sayılmaz | `tests/adding.rs` clipboard_keeps_only_file_links |
| A09 | Panodan toplu ekleme: düz liste, forum metni, Markdown ve <…> içindeki http/ftp/magnet bağlantıları; kaydetme … | var | M2 |  | Ekleme penceresi düz liste, forum BBCode `[url=…]`, Markdown, `<…>` ve HTML `href` içinden adresleri ayıklar; sondaki noktalama ve eşsiz ayraç atılır, tekrarlar birleşir; tek tek seçilir, ortak klasör ve kuyruk; listede olanlar atlanır ya da istenirse numaralı adla eklenir | `links.rs` finds_links_in_mixed_text |
| A10 | Bırakma hedefi (drop target) penceresi; ana listeye bağlantı ve dosya bırakma. | kısmi | M2 | pencereye bırakma | Ana pencereye bağlantı (metin / uri-list) ya da `.ef2` / `.txt` liste dosyası bırakılır; ekleme penceresi açılır. Eksik: ayrı yüzen bırakma hedefi penceresi |  |
| A11 | Toplu indirme şablonu:  joker, sayı ve harf aralığı, sayı genişliği (sıfır dolgusu), kimlik doğrulama. | var | M2 |  | Şablon: `[1-10]`, sıfır dolgulu `[001-120]`, `[a-z]`, azalan aralık, `*` için başlangıç/bitiş/basamak; kartezyen çarpım, en çok 10.000 adres, canlı sayı ve önizleme; IPv6 `[::1]` gibi aralık olmayan köşeli ayraçlar korunur. Kimlik doğrulama: pencerede site girişi kaydedilir | `links.rs` template_ranges_and_padding, template_wildcard_and_limits |
| A12 | İçe aktarma: metin dosyası (UTF-8/UTF-16, 64 MB'a kadar), IDM .ef2 (referrer, çerez ve dosya adlarıyla). Dışa … | var | M2 | TXT/M3U içe aktarma | İçe aktarma: `.ef2` (referer, User-Agent, çerez, dosya adı; parola ve POST verisi alınmaz) ve metin (UTF-8 / UTF-16 BOM, 64 MB). Dışa aktarma: seçilenler `.ef2` (çerezler yalnızca istenirse) ya da metin | `ef2.rs`, `tests/adding.rs` list_import_export_and_bulk_add |
| A13 | Yinelenen bağlantı politikası: sor / numaralı adla ekle / üzerine yaz / bitmişi aç veya yarım kalanı sürdür. | var | M2 |  | Politika: sor / numaralı adla / eskisinin yerine (eski dosya çöpe) / var olanı aç veya yarım kalanı sürdür. "Sor" iken masaüstünde seçim penceresi ve "bir daha sorma"; CLI `--dup`, sorulacaksa çıkış kodu 2 | `tests/queues.rs` duplicate_policies |
| A14 | FTP/FTPS: site girişleri, %2F ile kök dizin, PASV açık/kapalı, SOCKS üzerinden FTP, devam ederken boyut ve mti… | yok | M2 |  |  | |
| A15 | Elle eklenen indirmelerde varsayılan tarayıcının güncel User-Agent'ı (otomatik) ya da kullanıcı tanımlı UA. | var | M2 |  | Genel → "Sitelere kendini nasıl tanıtsın": varsayılan tarayıcı gibi (macOS'ta Launch Services'teki https işleyicisi ve sürümü: Safari, Chrome, Edge, Brave, Firefox…; bulunamazsa güncel Chrome), Akış olarak ya da kendi yazdığın. Site kuralının ve indirmenin kendi UA'sı önce gelir | `browser.rs`, `tests/adding.rs` user_agent_follows_the_preference |
| B01 | Sütunlar: kaynak simgesi, dosya adı (sistem dosya ikonu), kuyruk, boyut, durum (simgeli), kalan süre, indirme … | kısmi | M2 |  | 13 sütun: ad (dosya türü simgesi), boyut, durum (simgeli; hata, diskte yok), kalan süre, hız, kuyruk, kategori, kaynak site, eklenme, son deneme, indirme süresi (yalnızca iniyorken geçen süre), açıklama, klasör. Son deneme ve süre veritabanında durum değişiminde tetikleyiciyle tutulur. Dar pencerede yatay kaydırma. Eksik: sistemin kendi dosya ikonu (kategori simgesi kullanılıyor), yükleme hızı / eş / oran (M5) | `state.rs` attempts_and_active_time_follow_status_changes |
| B02 | Üç durumlu sıralama; sütun taşıma, boyutlandırma, otomatik sığdırma; sütun seçici ve klavyeyle kullanılabilen … | var | M2 |  | Üç durumlu sıralama; başlığı sürükleyerek taşıma, kenardan boyutlandırma, çift tıklayınca içeriğe sığdırma, "Tüm sütunları sığdır"; başlıkta sağ tık sütun seçici; "Sütunlar" penceresi (onay kutusu, px genişlik, ⌥↑/⌥↓ ile taşıma, oklarla gezinme, varsayılana dön). Düzen tercihlerde saklanır | `tests/adding.rs` column_layout_is_sanitized_and_persisted |
| B03 | Sütun başına filtre (huni), tüm filtreleri temizleme. | var | M2 |  | Başlıktaki huni: metin (ad, açıklama), değer listesi sayılarıyla (durum, kuyruk, kategori, site, klasör), boyut aralığı (hazır aralıklar ya da MB), tarih (bugün / 7 gün / 30 gün / daha eski / hiç). Etkin süzgeçler tablonun üstünde çip olarak; tek tek ya da "Tümünü temizle". Süzgeçler oturumluktur | |
| B04 | Kategori ağacı: Tümü / Bitmemiş / Bitmiş / Kuyruklar ve altlarında kategoriler, her düğümde indirme sayısı; ka… | var | M2 |  | Tümü / Bitmemiş / Bitmiş, kuyruklar ve kategoriler; her düğümde sayı; satırları kuyruğa sürükleyip bırakma | |
| B05 | Önizleme paneli: küçük resim, dosyanın diskte durup durmadığı. | var | M2 |  | Ayrıntı panelinin başında önizleme kartı: macOS'ta Quick Look küçük resmi (her tür; bozuk dosyada 8 sn sınır, önbellekli), Windows ve Linux'ta resimler (8 MB'a kadar). Tıklayınca Hızlı Bakış / aç, sürükleyince dışarı. Dosya diskte yoksa "Dosya diskte yok" ve "Yeniden indir"; seçilince liste de güncellenir | `src-tauri/src/preview.rs` |
| B06 | Çift tıklama davranışı ayarı; Enter ile aç, Alt+Enter ile özellikler. | var | M2 |  | Tercih "Listede çift tıklayınca": bitmiş dosyayı aç / klasöründe göster / özellikleri aç (bitmemişte sürdürür ya da özellikleri açar). Enter açar, ⌥Enter özellikler, F2 yeniden adlandırır, menü tuşu / ⇧F10 sağ tık menüsü |  |
| B07 | İndirilirken önizleme: sıralı indirme ve oynatıcıya verilebilen geçici kopya. | var | M2 |  | İndirme başına "Sırayla indir" (panelde anahtar, sağ tık menüsünde, `akis set --sequential`); sürerken açılınca indirme kaldığı yerden yeni kipte yeniden başlar. "İndirilirken önizle" yarım dosyanın kesintisiz başını (en az 512 KB) geçici klasöre kopyalayıp varsayılan oynatıcıda açar; yarım dosyaya dokunmaz, kopyalar açılışta silinir | `planner.rs` sequential_hands_out_ordered_chunks, `tests/preview.rs` |
| B08 | Listeden dışarı sürükleme. | var | M2 |  | evet | Bitmiş, diskte duran dosyalar (çoklu seçim dahil) sistemin sürüklemesiyle Finder'a / Gezgin'e / masaüstüne / e-postaya kopyalanır (macOS, Windows, Linux GTK). İmleçte küçük resim. Pencerenin kendi kuyruklarına bırakılınca kuyruğa taşınır; kuyruk sıralamasında ve yarım dosyalarda pencere içi sürükleme sürer | `src-tauri/src/preview.rs` drag_out |
| B09 | Sağ tık menüsü: Aç, Birlikte aç, Önizle, Klasörü aç, Taşı/Yeniden adlandır (duraklatılmış indirme dahil), Yeni… | var | M2 |  | Sağ tık menüsü (fare, menü tuşu, ⇧F10; ok tuşları, alt menü): Aç, Birlikte aç (macOS uygulama seçici, Windows sistem penceresi), Önizle (macOS Quick Look), Klasörde göster, Sürdür/Durdur, Yeniden indir (eski dosya yenisi bitene kadar korunur) / Baştan indir, İndirme adresini yenile, Yeniden adlandır (sürerken bitince), Taşı (yarım parça ve devam bilgisiyle; başka diske kopyala-sil), Sağlamayı doğrula, Kuyruğa ekle, Adresi kopyala, Özellikler, Kaldır, Dosyayla çöpe at. Çoklu seçimde uygun olanlar | `tests/files.rs` |
| B10 | Özellikler penceresi: taşı, adres, bağlantı ayarları (UA, başlıklar, proxy, bağlantı sayısı, aynalar), son den… | var | M2 |  | Özellikler penceresi: Genel (ad, klasör, adres ve yenileme, son deneme ve sonucu), Bağlantı (UA, başlıklar, proxy, bağlantı sayısı, aynalar), Sağlama, Geçmiş (olay günlüğü) | `tests/files.rs` done_file_moves_and_renames_without_overwriting, paused_partial_moves_and_resumes_intact |
| B11 | Checksum: MD5, SHA-1, SHA-256, SHA-512, CRC32; sunucu özetlerini kendiliğinden kullan (Content-MD5, Digest, Re… | var | M2 | yalnızca SHA-256 | MD5, SHA-1, SHA-256, SHA-512, CRC32 tek okumada. Sunucu özetleri kendiliğinden: `Repr-Digest`, `Digest`, `x-goog-hash` (MD5) her zaman; `Content-MD5` ve `Content-Digest` yalnızca tam (200) yanıtta. Uyuşmazlık indirmeyi düşürmez: satırda ve özelliklerde uyarı, günlükte kayıt. Yayımlanan özet yapıştırılınca algoritma uzunluktan anlaşılır | `checksum.rs`, `tests/files.rs` server_digests_are_checked_and_mismatch_warns, pasted_checksum_is_verified |
| B12 | Çoklu seçim; Bul (Ctrl+F / F3): ad, açıklama, site, bağlantı, kaynak sayfa ve referrer içinde; yazarak hızlı a… | var | M2 | ad/sunucu/klasör araması | Çoklu seçim (tık, ⌘-tık, Shift-tık, ⌘A, ok tuşları), ⌘F araması: ad, açıklama, site, bağlantı, referrer; yazarak hızlı atlama | |
| B13 | Silme: listeden kaldır / dosyayla birlikte sil, Shift+Delete, "Tamamlananları sil", "bir daha sorma" seçeneği. | var | M2 |  | Listeden kaldır / dosyayla çöpe at (Shift+Delete); 10 sn "Geri al"; sonra bitmiş dosya sistem çöpüne gider, yarım parça silinir; "diskte olmayanları temizle". Sürmekte olan önce durdurulur | `tests/queues.rs` delete_undo_and_trash, deleting_a_running_download |
| B14 | Ertelenmiş yeniden adlandırma: indirme sürerken yeni ad kaydedilir, bitince uygulanır. | var | M2 |  | Sürerken verilen ad kaydedilir (satırda "→ yeni ad"), indirme bitince uygulanır; aynı adda dosya varsa numaralı ad. Sürerken klasör değişmez | `tests/files.rs` name_given_while_running_is_applied_at_the_end |
| B15 | Görev çubuğu / Dock / Linux dock ilerlemesi (Windows'ta her ilerleme penceresinin kendi görev çubuğu düğmesind… | var | M2 |  | Dock (macOS), görev çubuğu (Windows), libunity (Linux) ilerlemesi: sürenlerin boyuta göre ağırlıklı toplamı, boyut bilinmiyorsa belirsiz çubuk; saniyede en çok bir güncelleme | `shell.rs` overall_progress_weighs_by_size |
| B16 | Gizli pencereden gelen indirmeler listede kalsın ama çerezleri kaydedilmesin; satırda gizli simgesi olsun. | yok | M2 |  |  | |
| B17 | Araç çubuğu: Bağlantı ekle, Torrent ekle (ok menüsüyle), Sürdür, Durdur, Tümünü durdur, Sil, Tamamlananları si… | kısmi | M2 |  | Araç çubuğu: Sürdür, Durdur, Tümünü durdur, Sil, Bitenleri seç; kuyruk görünümünde başlat/durdur ve sıra okları. Eksik: torrent, ayarlar menüsü | |
| B18 | Listenin altında durum şeridi: gösterilen ve seçili indirme sayısı; boş liste nedenini söylesin ("filtreyi tem… | var | M2 |  | Durum şeridi: gösterilen ve seçili sayı, toplam hız, kuyruk bitti bildirimi; boş liste nedenini söyler (arama, görünüm, hiç yok) | |
| C01 | İlerleme penceresi: durum, devam edilebilirlik, sunucu, bağlantı haritası çubuğu ve bağlantı tablosu, Duraklat… | yok | M2 |  |  | |
| C02 | Sonu olmayan akışlar için "Durdur ve sakla". | yok | M2 |  |  | |
| C03 | Sunucu konumu: yerel GeoIP tablosu, ülke adı ve bayrağı, RTT (yakın/orta/uzak), proxy/CDN/LAN algılama. | yok | M2 |  |  | |
| C04 | İlerleme penceresinde hız sınırlayıcı ve "bitince" sekmeleri; sekmeleri gizleme. | yok | M2 |  |  | |
| C05 | "İndirme tamamlandı" penceresi (ayarla kapatılabilir): Aç, Birlikte aç, Klasör, sürükleme kutusu; birlikte ekl… | yok | M2 |  |  | |
| C06 | Bağlantı sayısı: varsayılan 8, 1–32, kilit açılınca 128; sunucu başına joker karakterli istisnalar; sunucu sın… | var | M1 | en çok 4 parça | Bağlantı sayısı: indirmenin kendi ayarı → site kuralı (`*.ornek.com`, `files*.ornek.net`, port) → genel. Sunucu fazla bağlantıyı 429/503 ile reddedince canlı akış sayısı sınır olarak `hosts` tablosuna yazılır; sonraki indirmede genel varsayılanı kısar, "Unut" ile silinir | `tests/sites.rs` server_limit_is_learned…, `rules.rs` birim |
| C07 | Dinamik bölme, yavaş bağlantıyı bırakma, sona yakın durgun bağlantının işini devralma (fazla indirme ≤ %1 şart… | var | M1 |  | Diğerleri akarken 2 sn sessiz kalan bağlantı ve en az 3 sn sonra diğerlerinin ortancasından 8 kat yavaş bağlantı yeniden açılır (hata sayılmaz); işi kalan kısım üzerinden sürer, fazla indirme ≤ %1 korunur | `tests/sites.rs` quiet_connection…, far_slower_connection… |
| C08 | Site kuralları: UA, istek başlıkları, bağlantı sayısı, site başına proxy (veya proxy'siz), sitenin kendi serti… | kısmi | M1 |  | Kurallar: UA, başlıklar, bağlantı, site başına proxy veya proxy'siz, onaylı sertifika parmak izi (yalnızca o site, kullanıcı onayıyla; doğrulama genel olarak kapanmaz; TLS taklidi yok). Eksik: tarayıcıdan gelen indirmeye kural uygulama (M3) | `tests/sites.rs` site_rule…, rule_proxy_direct…, self_signed_certificate… |
| C09 | İndirme başına ayarlar ve aynalar: eşitlik denetimi, aynaya çerez gönderilmemesi, kötü aynayı düşürme, CLI'da … | var | M1 | aynalar (SHA-256 zorunlu) | İndirme başına UA/başlık/proxy/bağlantı/aynalar (durmuş indirmede değiştirilebilir). Ayna: aynı boyut + baştaki/ortadaki/sondaki 16 KiB örnek eşitliği; aynaya çerez, başlık, Referer gitmez; yanlış durum/HTML/200 → hemen, 3 ardışık hata → bırakılır. CLI `--mirror` | `tests/sites.rs` good_mirror…, same_size_mirror…, breaking_mirror…, stopped_download… |
| C10 | Devam etme: yeniden deneme, sunucudaki dosyanın değiştiğini algılama, "mtime değişimini yok say" ayarı, süresi… | var | M1 | bağlantı yenileme | Sunucuda değişen dosya sürdürmeyi durdurur, yarım dosyaya dokunmaz ("baştan başla" ayrı). "mtime'ı yok say" ayarı (ETag yoksa tarih farkını kabul eder). Süresi dolan bağlantı (ilerlemeden sonra 401/403/404/410) "yeni bağlantı bekliyor" olur; yeni adres boyut/ETag/aralık ile doğrulanıp kalan yerden sürer | `tests/sites.rs` expired_link…, changed_file… |
| C11 | Hız sınırlayıcı: dosya başına, genel, indirme başına (hatırlanan), torrent ve web arasında paylaşım, "yalnızca… | ertelendi | M1 | genel hız sınırı (sıralı) | Kullanıcı kararı (2026-12-05): şimdilik yapılmayacak | — |
| C12 | İndirme miktarı sınırı: "her N saatte en fazla X". | ertelendi | M1 |  | Kullanıcı kararı (2026-12-05): şimdilik yapılmayacak | — |
| D01 | Proxy: yok / sistem / PAC (adres veya dosya) / elle HTTP, HTTPS, SOCKS4, SOCKS5; "Sistemden al"; "Test" düğmes… | kısmi | M1 |  | yok / sistem / elle (HTTP, HTTPS, SOCKS4, SOCKS4a, SOCKS5, SOCKS5h), proxy'siz liste, Test düğmesi; PAC ve proxy kimlik doğrulaması yok | tests/network.rs, elle (Cloudflare trace) |
| D02 | Tarayıcının isteğindeki proxy'yi kullan (uzantıdan gelen indirmelerde; VPN uzantıları dahil). Firefox'ta açık … | yok | M1 |  | tarayıcı uzantısı gelince (M3) |  |
| D03 | Ağ bağdaştırıcısına bağlama ve kill switch (bağdaştırıcı düşerse hiçbir bağlantı açılmasın); video ve galeri i… | kısmi | M1 |  | bağdaştırıcıya bağlama = kill switch (macOS, Linux); Windows yok; DNS sorguları bağdaştırıcıya bağlanmıyor | interface_binding_acts_as_kill_switch |
| D04 | DNS seçimi: sistem, DoH, DoT; uygulamanın kendi indirmeleri (yardımcı araçlar, güncellemeler) ve FTP dahil. | kısmi | M1 |  | sistem / DoH / DoT (Cloudflare, Google, Quad9); özel sunucu yalnızca JSON'da; FTP yok | doh_and_dot_resolve_real_names (ağ), elle |
| D05 | CA sertifikası olmayan Linux sistemlerinde açıklayıcı hata; sertifika hataları için yönlendirme. | var | M1 |  | webpki + sistem kök sertifikaları birlikte; sertifika, proxy, DNS, bağdaştırıcı hataları açıklayıcı ve yeniden denenmeden | dead_proxy…, socks5h… |
| E01 | Ana kuyruk, Senkronizasyon kuyruğu (bitenler içinde kalır), kullanıcı kuyrukları; yerleşik ikisi silinemez. | kısmi | M2 |  | Ana kuyruk, Senkronizasyon (bitenler listede kalır), kullanıcı kuyrukları; yerleşikler silinemez, silinen kuyruğun indirmeleri ana kuyruğun sonuna geçer. Eksik: senkronizasyonda sunucudaki değişikliği yeniden denetleme | `tests/queues.rs` user_queues_can_be_created_moved_and_deleted |
| E02 | Araç çubuğundan ve menüden kuyruk başlat/durdur; ok menüsünde tüm kuyruklar. | kısmi | M2 |  | Kenar çubuğunda ve araç çubuğunda kuyruk başlat/durdur; CLI `start-queue`, `stop-queue`. Eksik: menü çubuğu ve tepsi menüsü | `tests/queues.rs` stopped_queue_requeues_and_resumes |
| E03 | Zamanlama: uygulama açılışında başlat, belirli saatte (günlük, seçili günler veya bir kez), belirli saatte dur… | var | M2 | bir seferlik zamanlama | Kuyruk başına: Akış açılınca başlat; saatte başlat ve durdur (bir kez, her gün, seçili günler); başarısız dosya kuyruğun sonuna alınıp en çok N kez yeniden denenir. Yerel saat; uykuda kaçırılan saat uyanınca bir kez işlenir (başlat ve durdur ikisi de kaçtıysa sonraki geçerli). CLI `queues schedule`, `daemon` | `schedule.rs` birim (yaz saati dahil), `tests/queues.rs` scheduled_start_and_stop, failed_file_is_retried_at_the_end_of_the_queue |
| E04 | Bilgisayarı uykudan uyandırıp kuyruğu çalıştırma ve kuyruk sürerken uyanık tutma (Windows, macOS, Linux ayrı a… | kısmi | M2 |  | Kuyruk sürerken uyanık tutma: macOS IOPMAssertion, Windows SetThreadExecutionState, Linux systemd-inhibit. Eksik: uykudan uyandırma (macOS'ta yönetici izni ister) | `power.rs` pmset testi, `tests/queues.rs` scheduled_start_and_stop |
| E05 | Kuyruk bitince: dosya aç, modem bağlantısını kes, uygulamadan çık, kapat / uyut / hazırda beklet (geri sayımlı… | var | M2 |  | Dosya aç, Akış'tan çık, uyut, hazırda beklet (macOS'ta yok), kapat; bilgisayarı etkileyenler 60 sn geri sayımla, vazgeçilebilir; kuyrukta hiç indirme başlamadıysa yapılmaz. Modem bağlantısı kesme bilinçli olarak yok (çevirmeli bağlantı artık yok) | `tests/queues.rs` empty_queue_reports_nothing_launched, `power.rs` |
| E06 | Kuyruktaki dosyaların sırasını sürükleyerek değiştirme; aynı anda N dosya. | var | M2 |  | Sıra okları ve sürükle-bırak ile sıralama; kuyruk başına aynı anda 1–32 indirme | `tests/queues.rs` reorder_changes_launch_order |
| F01 | Yerleşik kategoriler (Sıkıştırılmış, Belgeler, Müzik, Programlar, Video, Torrent, Genel vb.) ve kullanıcı kate… | var | M2 | tür kategorileri | Yerleşik: Sıkıştırılmış, Belgeler, E-kitaplar, Müzik, Video, Resimler, Programlar, Disk kalıpları, Yapay zekâ modelleri, 3D ve CAD, Torrent, Genel; kullanıcı kategorileri (ad, uzantılar `tar.gz` dahil, siteler, klasör, sıra); önce site sonra uzantı; yerleşikleri geri getirme | `categories.rs` birim |
| F02 | "Son seçilen klasör kategorinin klasörü olsun" ayarı; her şeyi Genel klasörüne kaydetme seçeneği. | kısmi | M2 |  | "Kategorinin klasörü varsa oraya kaydet" ayarı; kapalıyken her şey genel klasöre. Eksik: "son seçilen klasör kategorinin klasörü olsun" (A04 penceresiyle) | `tests/queues.rs` categories_choose_the_folder |
| F03 | Dosya oluşturma tarihini sunucunun bildirdiği tarihe ayarlama. | yok | M2 |  |  | |
| F04 | İnternetten gelme işareti (MOTW / karantina / xattr), varsayılan açık; Windows'ta "bölge bilgisini koruma" gru… | yok | M2 | karantina işareti |  | |
| G01 | Kaynaklar: sayfadaki tüm/seçili bağlantılar (uzantı), sayfanın resimleri, metin ve .ef2 dosyaları, pano, yapış… | yok | M4 |  |  | |
| G02 | Paketler: çok parçalı arşivler tek paket (.partN.rar, .7z.001), sayfa başına paket, "Çeşitli dosyalar", Click'… | yok | M4 |  |  | |
| G03 | Klasör indirme: ftp://, ftps://, ftpes:// ve "Index of" sayfaları; derinlik 0–10 (varsayılan 3); tür filtresi. | yok | M4 |  |  | |
| G04 | Hugging Face model/veri seti/klasörü (dal, etiket, commit) ve GitHub release (latest dahil) tek paket; SHA-256… | yok | M4 | GitHub release |  | |
| G05 | Google Drive paylaşılan klasörleri: Docs/Sheets/Slides → docx/xlsx/pptx, Drawings → png; 50 öğe sınırının bild… | yok | M4 |  |  | |
| G06 | Bağlantı denetimi: Çevrimiçi / Çevrimdışı (404, işareti kalkar) / Giriş gerekli / Meşgul; web sayfalarını gizl… | yok | M4 |  |  | |
| G07 | Paket kutusu: ad, klasör (karışık türlerde kategori klasörleri), arşiv parolası (yalnızca bellekte), bitince a… | yok | M4 |  |  | |
| G08 | Başlat / Kuyruğa ekle / İptal; uzun listeler için büyütülebilir pencere. | yok | M4 |  |  | |
| G09 | Click'n'Load (port 9666): varsayılan kapalı; site başına İzin ver / Engelle / Şimdilik değil; gönderilen bağla… | yok | M4 |  |  | |
| G10 | Arşivler (ZIP, TAR, tar.gz, tar.xz, tek gz/xz yerleşik; 7z ve RAR kurulu bir 7-Zip ile): bitince aç (bölünmüş … | yok | M4 | güvenli arşiv çıkarma |  | |
| H01 | Google Drive dosyaları (virüs uyarısı sayfası, kota mesajı, tarayıcı oturumuyla özel dosyalar), MediaFire, Rap… | yok | M4 |  |  | |
| H02 | Debrid hesapları: Real-Debrid, AllDebrid, Premiumize, TorBox, Mega-Debrid; tarayıcıda oturum açma veya API ana… | yok | M4 |  |  | |
| H03 | Site girişleri (site başına, isteğe bağlı yol kapsamıyla kullanıcı adı/parola, HTTP ve FTP için; parolalar ara… | yok | M4 |  |  | |
| I01 | yt-dlp ile 1000+ site; Ctrl+N ile video sayfası algılama; "Sayfadan video indir" penceresi. | yok | M6 |  |  | |
| I02 | Kalite listesi: çözünürlük, kap, kodek, fps, HDR; tam veya tahmini (~) boyut; "En uyumlu (H.264 + AAC)"; yalnı… | yok | M6 |  |  | |
| I03 | Ses dili seçimi; varsayılan dil ayarı; tek ses izi. | yok | M6 |  |  | |
| I04 | Küçük resmi ses dosyasına kapak olarak gömme. | yok | M6 |  |  | |
| I05 | Altyazılar: yükleyicinin dilleri, otomatik altyazılar, "hepsi", SRT'ye dönüştürme, videoya gömme (MP4/MKV), 20… | yok | M6 |  |  | |
| I06 | Bölümler: gömme ve bölümlere ayırma (kayıpsız, anahtar kareden). | yok | M6 |  |  | |
| I07 | Bir kısmını indirme: hızlı kesim (anahtar kare) ve tam kesim (yeniden kodlama); tahmini boyut; dosya adında ar… | yok | M6 |  |  | |
| I08 | Oynatma listeleri ve kanallar: listeleme ilerlemesi, durdur / kalanını listele, 50'şerli yükleme, tümünü/hiçbi… | yok | M6 |  |  | |
| I09 | Video akışları uygulamanın kendi motoruyla: çok bağlantı, HLS/DASH parçaları paralel, AES-128 çözme, hız sınır… | yok | M6 |  |  | |
| I10 | Canlı yayın kaydı: "Kaydediliyor…", "Durdur ve kaydet", MP4'e dönüştürme ve süre denetimi, olmazsa .ts olarak … | yok | M6 |  |  | |
| I11 | Yardımcı araçlar: yt-dlp, ffmpeg, gallery-dl, JS çalışma zamanı (Node.js/Deno/QuickJS/Bun algılama). İmza veya… | yok | M6 |  |  | |
| I12 | Oturum gerektiren videolar: uzantının gönderdiği sayfa çerezleri; ya da seçilen tarayıcıdan ve profilden çerez… | yok | M6 |  |  | |
| I13 | Site reddinde güncel tarayıcı UA'larıyla yeniden sorgulama; işe yarayanı site başına hatırlama; UA listesinin … | yok | M6 |  | evet | |
| I14 | Uzun başlıkları yol sınırına göre kısaltma; DRM'li içeriği "Korumalı" olarak gösterip indirmeyi denememe. | yok | M6 |  |  | |
| J01 | gallery-dl ile: Wikimedia Commons, Flickr, DeviantArt, ArtStation, Imgur, Pixiv, Pinterest, Danbooru, Gelbooru… | yok | M6 |  |  | |
| J02 | "En fazla N dosya"; resimler uygulamanın motoruyla 4'er 4'er; "Sürdür" yalnızca yenilerini getirsin; durdurunc… | yok | M6 |  |  | |
| K01 | Magnet ve .torrent ekleme; dosya seçimi (çalışan, durmuş veya bitmiş her torrentte sonradan da "Dosyalar…" pen… | yok | M4 |  |  | |
| K02 | İlerleme sekmeleri: Dosyalar, Eşler, Tracker'lar, Parçalar haritası, Genel (info hash, oran, paylaşım süresi). | yok | M4 |  |  | |
| K03 | Komutlar: yeniden denetle, yeniden duyur, tracker ekle, sıralı indirme (ilk ve son parça önce), magnet bağlant… | yok | M4 |  |  | |
| K04 | RSS: içermeli / içermemeli (joker veya regex), bölüm aralıkları (1x5-8, S01E05), her bölümü bir kez alma, kura… | yok | M4 |  |  | |
| K05 | Ayarlar: bitince paylaşmaya devam, paylaşım sınırı (oran veya süre), genel gönderme sınırı (en az 16 KB/s), ma… | yok | M4 |  |  | |
| K06 | Güvenlik: IP blocklist; gelen bağlantı, UPnP, uTP ve DHT ayrı ayrı kapatılabilsin; torrent motoru yalnızca ger… | yok | M4 |  |  | |
| K07 | .torrent oluşturma (CLI). | yok | M4 |  |  | |
| K08 | Dayanıklılık ve dosya güvenliği: torrent kendisine ait olmayan bir dosyanın üzerine asla yazmasın; silerken ya… | yok | M4 |  |  | |
| L01 | Desteklenen tarayıcılar: Chrome, Edge, Brave (Origin dahil), Opera, Vivaldi, Chromium, Helium, Dia, Cra, Firef… | yok | M3 | Chrome/Edge/Brave/Firefox |  | |
| L02 | Yakalama koşulları: gelişmiş entegrasyon açık, tarayıcı seçili, dosya türü listede, site ve adres hariç listed… | yok | M3 |  |  | |
| L03 | Devredilenler: referrer, tüm yönlendirme zincirinin çerezleri (bölümlenmiş çerezler dahil), UA, tarayıcının bi… | yok | M3 |  |  | |
| L04 | Tarayıcının açacağı dosyalar (PDF, ses, video, çerçeve içindekiler dahil) ayarla yakalansın; Google Drive yazd… | yok | M3 |  |  | |
| L05 | Araç çubuğu açılır paneli: bağlantı durumu ve "Nasıl düzeltilir"; İndirmeler (son indirmeler, aç, klasörde gös… | yok | M3 |  |  | |
| L06 | "Bu sayfadaki medya": HLS/DASH akışları (uzantısız olanları ilk birkaç KB'den tanıma), kaliteler ve süre, vide… | yok | M3 |  |  | |
| L07 | "Bu sayfadaki resimler": srcset/<picture> içinden en büyüğü, data-src, resme giden bağlantılar; en küçük geniş… | yok | M3 |  |  | |
| L08 | Sağ tık: bağlantıyı / seçili bağlantıları / tüm bağlantıları indir (1 MB'lık parçalarla). | yok | M3 | sağ tık ile gönderme |  | |
| L09 | Video üzerindeki indirme düğmesi: kalite menüsü (tümü / video / yalnızca ses, kap türü, ses dili), durum renkl… | yok | M3 |  | evet | |
| L10 | Alt (Mac'te Option) + tık ile yakalamayı atlatma. | yok | M3 |  |  | |
| L11 | Uygulama kapalıysa native host uygulamayı başlatsın (≈ 20 sn bekleme); ulaşamazsa indirme tarayıcıda kalsın. | yok | M3 |  |  | |
| L12 | "Tarayıcı entegrasyonunu test et" teşhis aracı ve tek tıkla onarım. | yok | M3 |  |  | |
| L13 | Linux'ta Snap ve Flatpak tarayıcı durumlarını açıklama; AppImage'da native host kopyası. | yok | M3 |  | evet | |
| M01 | IDM uyumlu uygulama anahtarları: /d, /p, /f, /a, /n, /s, /exit, /startup; çalışabilirlik denetimi ve çıkış kod… | kısmi | M1 |  | `/d /p /f /a /n /s /exit /startup`, `-` öneki ve çıplak URL; tek örnek (ikinci başlatma komutu çalışana iletir); `/n` dışında adres onaya önceden doldurulur. `--self-check` → `akis-self-check/1 code=…` ve 0/10/11/12/20 çıkış kodu. Eksik: tepsi simgesi (`/startup` şimdilik simge durumuna küçültür) | `src-tauri/src/switches.rs` birim; gerçek çalıştırmada `code=0` |
| M02 | Ayrı CLI: get, resume, video-info, video-get, playlist-info, playlist-get, gallery-get, torrent-info, torrent-… | kısmi | M1 |  | get, list, resume, rm; uygulamayla aynı veritabanı. video/playlist/torrent yok | elle (kernel.org, Ctrl-C + resume) |
| M03 | Yerel otomasyon API'si: indirme listesi (durum, boyut, hız, kategori, dosyanın diskte olup olmadığı), eylemler… | yok | M5 |  |  | |
| M04 | aria2 JSON-RPC: addUri, addTorrent, pause/unpause/remove ailesi, tell, getFiles/getUris/getServers/getPeers/ge… | yok | M5 |  | evet | |
| M05 | MCP: MDM'in 7 aracının yetenekleri (listele, ekle, duraklat, sürdür, kaldır, kuyruk başlat, kuyruk durdur; kuy… | yok | M5 |  |  | |
| N01 | Uzaktan kontrol: varsayılan kapalı, LAN ile sınırlı, dinleme adresi ve port (8463), QR kod ve kodla eşleştirme… | yok | M6 |  |  | |
| N02 | Headless sunucu: Docker (/config, /downloads, --user), Unraid şablonu, Docker'sız çalıştırma; bayraklar ve ort… | yok | M6 |  |  | |
| N03 | Cihaza gönder: LAN'da DNS-SD ile keşif (_<ürün>._tcp, her açılışta değişen kimlikle; yalnızca gönderme pencere… | yok | M6 |  |  | |
| N04 | Uzantıdan indirmeleri eşleşmiş bir sunucuya gönderme ve sunucunun listesini panelde görme. | yok | M6 |  |  | |
| O01 | Koyu kip (sisteme uy / her zaman koyu), arayüz boyutu %100–200 (Ctrl+ / Ctrl− / Ctrl+0), yazı tipi ve boyutu s… | yok | M2 |  |  | |
| O02 | Tema sistemi: hazır temalar, kullanıcı tema dosyası (miras, tohum renkler, renk rolleri, boyutlar, kontrol biç… | yok | M2 |  | evet | |
| O03 | Menülerde her komutun kısayolu yazsın; her metin kutusunda Kes / Kopyala / Yapıştır / Sil / Tümünü seç bağlam … | yok | M2 |  |  | |
| O04 | Ekran okuyucular: Narrator, NVDA, VoiceOver, Orca, TalkBack; uzun listelerde görünür olmayan satırlara da ulaş… | yok | M2 |  |  | |
| O05 | 87+ dil, RTL, bölgesel tarih/saat biçimi (sistem veya özel; macOS'ta sistem bölgesi), sayıların arayüz diline … | yok | M6 |  |  | |
| O06 | Durum simgeleri, boş listelerde açıklama, açılır listelerde ikonlar, tarayıcı logoları. | yok | M2 |  |  | |
| O07 | Sesler: indirme tamamlandı, indirme başarısız, kuyruk başladı, kuyruk durdu/bitti; olay başına dosya seçimi ve… | yok | M2 |  |  | |
| O08 | Tam ekran uygulama, oyun veya sunum sürerken açılır pencereleri erteleme. | yok | M2 |  |  | |
| P01 | Oturum açılışında başlatma (gizli, tepside); tepsideyken kuyruklar, zamanlayıcı, sınırlar ve kill switch çalış… | kısmi | M2 |  | Menü çubuğu / tepsi simgesi ve menüsü (göster, kuyruk başlat/durdur, tümünü durdur, çık), simgede toplam hız; pencere kapatılınca arka planda sürer. Oturum açılışında başlatma (Genel → Başlangıç): macOS `SMAppService` ajanı, Linux XDG autostart, Windows `Run` kaydı; `/startup` ile pencere açılmaz (menü çubuğunda sürme kapalıysa simge durumunda). Linux ve Windows dalları bu makinede derlenmedi. Eksik: Dock simgesini gizleme, genel kısayol | `login.rs` birim (autostart girdisi, durum biçimi); macOS'ta elle: kaydet → launchd `/startup` ile başlattı, kaldır → kayıt silindi |
| P02 | Silme onayı ayarı. | yok | M2 |  |  | |
| P03 | Ayarları dosyaya dışa/içe aktarma ve metin olarak kopyalama/yapıştırma (sırlar hariç). | yok | M2 |  |  | |
| P04 | Taşınabilir kip (veriler programın yanında, USB bellek senaryosu). | yok | M2 |  |  | |
| P05 | Paketler: Windows setup (kullanıcı/tüm makine), zip, taşınabilir zip, WinGet; x64, ARM64, x86. Linux .deb, .rp… | yok | M2 |  |  | |
| P06 | İmzalı güncelleme denetimi (her açılışta ve çalışırken günde bir, kapatılabilir); "Şimdi güncelle": yeni sürüm… | yok | M2 |  |  | |
| P07 | Veri klasöründe dönen günlük dosyaları (gizli bilgi içermeden). Çökme ve donma raporları: ayrı izleyici süreç;… | yok | M2 |  |  | |
| P08 | Grafik kartı yoksa yazılımsal çizime düşme. | yok | M2 |  |  | |
| P09 | Sorun giderme rehberi kapsamı: hata, hasarlı, baştan başlama, yavaşlık, tarayıcı yakalamıyor, zamanlayıcı çalı… | yok | M2 |  |  | |
| P10 | Tek pencerelik ilk açılış sihirbazı: dil, video yardımcı araçları (her biri ayrı onayla), tarayıcı uzantısı (b… | yok | M2 |  |  | |
| P11 | Pencere durumunun geri yüklenmesi: konum, boyut, kategori paneli, sütunlar, sıralama. | yok | M2 |  |  | |
| P12 | Yardım menüsü: uygulama içi kullanım kılavuzu ve adım adım rehberler, klavye kısayolları sayfası (platform tuş… | yok | M2 |  |  | |
| Q01 | Android uygulaması: alt çubukta İndirmeler / Tarayıcı / Kuyruklar / Ayarlar; alt sayfa olarak ekleme akışı; se… | yok | M7 |  |  | |
| Q02 | Uygulama içi tarayıcı: sayfanın oynattığı HLS/DASH akışını "Video bulundu" diye önerme, kilit simgesinden bağl… | yok | M7 |  |  | |
| Q03 | Telefon ↔ bilgisayar eşleştirme ve gönderim (N03). Mağaza sürümünde mağaza politikasının yasakladığı kaynaklar… | yok | M7 |  |  | |
