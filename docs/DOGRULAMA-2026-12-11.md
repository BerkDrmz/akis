# Uçtan uca doğrulama: 2026-12-11

Kapsam: `7bff838..bc6c928` arasındaki yaklaşık 60 commit. Yalnızca yerel deneme sunucuları
(127.0.0.1), geçici `HOME` / veritabanı / indirme klasörü kullanıldı. İnternete, Anahtar
Zinciri'ne ve sistem ayarlarına dokunulmadı. Masaüstü pencereleri ekranda henüz denenmedi.

Durumlar: **ÇALIŞIYOR**, **KISMEN**, **BAĞLI DEĞİL** (kod ve testi var, kullanıcının ulaşabileceği
yol yok), **YOK** (iddia edilen işlev kodda yok).

## Düzeltilenler (aynı gün)

- **aria2:** `akis serve --aria2` artık `--listen` adresinde dinliyor (`start_aria2_rpc_on`); `127.0.0.1` verilince dışa açılmıyor. Çıktı "yalnızca bu bilgisayar" / "yerel ağa açık" diye doğru yazıyor.
- **Antivirüs:** tehdit ya da tarama hatasında o dosya için sonraki adımlar ve kurallar çalışmıyor; `quarantine_infected` açıksa dosya çöpe gidiyor; ClamAV'da 2 hata, Defender'da 2 tehdit sayılıyor.
- **Webhook:** düz HTTP yalnızca ayrıştırılmış adresin ana makinesi `localhost` ya da geri döngü IP'siyse (`is_loopback_http`).
- **SMTP:** her yanıt kodu denetleniyor (çok satırlı yanıtlar dahil); alıcıda satır sonu / köşeli ayraç reddediliyor; konu RFC 2047 ile kodlanıyor ve satır sonları atılıyor; "." ile başlayan satırlar ikileniyor. STARTTLS ve AUTH hâlâ yok.
- Testler: `crates/akis-core/tests/pipeline_safety.rs`.
- PARITY (K01–K06, K08, C12, I09, D01) ve FEATURES (#12, #13, #16, #17, #27, #29, #30, #31) bu rapora göre güncellendi.

## Düzeltilenler: sessiz hatalar (aynı gün, ikinci tur)

- **C12 kota:** dolunca yeni indirme başlamıyor, süren indirme parça düzeyinde duraklayıp nedeniyle "sırada" bekliyor, pencere kayınca sürüyor. MB = 1 000 000 bayt (arayüzle aynı). `tests/fix_quota.rs`.
- **PAC:** simgeleyici + küçük yorumlayıcı; dize içi `//`, blok yorum, `dnsResolve`, `dnsDomainLevels`, `==`/`!=`, `timeRange`/`dateRange`/`weekdayRange`, `myIpAddress`. Desteklenmeyen yapı açık hata; betik hatasında bağlantı kapalı kalır (ulaşılamayan `.invalid` proxy). `"DIRECT; PROXY …"` artık ilk girişe uyuyor. Ağ ayarlarında Kaydet, PAC hatasını gösteriyor. Uzak PAC artık açılışta ve ayar değişince proxy'siz yükleniyor, saatte bir tazeleniyor; her indirme önce onu bekliyor, yüklenemezse doğrudan gitmeden açık hatayla duruyor. Sistem PAC'ı da arka planda yükleniyor (yüklenene kadar sistemin elle proxy'si kullanılır). `tests/fix_pac.rs`, `tests/fix_pac_preload.rs`.
- **HLS:** SAMPLE-AES / DRM hiç bayt yazmadan reddediliyor; fMP4 `EXT-X-MAP` + `EXT-X-BYTERANGE` doğru; canlı liste "Canlı kaydet"e yönlendiriliyor (canlı kayıttaki boş dosya / yutulan hata da düzeldi); ayrı ses indiriliyor, FFmpeg varsa birleştiriliyor, yoksa not düşülüyor. `tests/fix_hls.rs`.
- **İçe aktarıcılar:** RFC 4180 CSV ve addan sütun seçimi, JDownloader JSON, aria2/Motrix `uris[].uri`, `filename` yalnızca kendi adresine, tanınmayan biçimde açık hata, içe aktarılan klasör denetimi, eklenen/atlanan sayı ve nedenler. `tests/fix_importers.rs`.
- **Küçükler** (`tests/fix_small.rs`): kural saat koşulu ve `{date}` yerel saatte; `akis protocols` HTTPS güvenilen sertifikayı ve site proxy'sini kullanıyor; saf v2 torrent dosya listesi ve v2 kimliği; `--piece-kb` geçersizse hata; `akis get` `-o` yoksa `AKIS_DOWNLOADS`'a iniyor.
- `get` ilerlemesindeki "çok yüksek hız" hata değil: yerelde 1 ms'den kısa sürede inen dosyanın ortalaması.

## Düzeltilenler: BitTorrent motoru (2026-12-12, üçüncü tur)

K01–K08'in asıl eksiği kapandı: torrent artık gerçekten iniyor ve paylaşılıyor.

- **Motor** (`manager/bt_engine.rs`, `bt_wire.rs`, `bt_tracker.rs`, `bt_udp.rs`, `bt_dht.rs`): eş protokolü, uzantılar ve magnet üst verisi (BEP 3/10/9), eş değişimi (BEP 11), HTTP(S) ve UDP tracker (BEP 15), DHT (BEP 5). Blok düzeyinde en nadir parça önce seçici, bitiş kipi, parça başına SHA-1; bozuk veri gönderen eş engelleniyor. Yalnızca seçili dosyalar yazılıyor, Akış'ın oluşturmadığı dosyaya yazılmıyor.
- **Gizlilik:** SOCKS5 varken eşlere ve HTTP tracker'a yalnızca proxy'den gidiliyor; DHT, UDP tracker ve gelen bağlantı kapanıyor. Gizli torrentte DHT / PEX yok. Motor yalnızca etkin torrent varken dinliyor, 60 sn boşta kalınca kapanıyor. Veritabanının sahibi olmayan süreç (uygulama açıkken CLI) motoru çalıştırmıyor.
- **Bağlantı:** masaüstü, `akis scheduler` ve `akis serve` açılışta motoru başlatıyor; `akis torrent-get` indirip bitince çıkıyor. Torrent penceresi her saniye tazeleniyor (hız, eşler, tracker'lar).
- **Testler:** `tests/bt_engine.rs` 4 uçtan uca test (yalnızca 127.0.0.1): elle yazılmış bağımsız paylaşıcıdan çok dosyalı indirme, bozuk veri gönderen eşin engellenmesi, yalnızca seçili dosya, yerel HTTP tracker üzerinden magnet ile iki Akış arasında üst veri + indirme + paylaşma, test kancası olmadan yerel eşe bağlanılmaması. Beş kez üst üste geçti. Birim testler: tel iletileri, tracker yanıtı, UDP tracker (9), DHT (12).
- **Hız (yerel, tek eş, optimize derleme):** 512 MB Akış'tan Akış'a başlangıç dahil 2,08 sn (≈ 246 MB/sn).
- **Gerçek sürü (2026-12-12):** `akis torrent-get` ile Debian'ın resmi `debian-13.8.0-amd64-netinst.iso` torrenti (795 MB), geçici veritabanıyla, gelen bağlantı ve DHT kapalı: 75 sn'de indi (ortalama ≈ 10,6 MB/sn, 27 eşe kadar; çoğu qBittorrent / Transmission). SHA256 Debian'ın listesiyle aynı, karantina işareti kondu. Aynı hatta curl ile doğrudan HTTP indirme ≈ 10,2 MB/sn: motor hattı dolduruyor. Eşler UDP tracker'lardan geldi (opentrackr, stealth.si; her biri ~50 eş). Debian'ın HTTP tracker'ı (6969) bu ağdan curl ile de bağlanmıyor; Akış "zaman aşımı" gösterdi. İndirilen dosya silindi.
- **Magnet + DHT (2026-12-12):** aynı kalıbın tracker'sız magnet'i (`xt` + `dn` yalnızca), DHT açık, gelen bağlantı kapalı: üst veri eşlerden alındı, 151 sn'de indi, SHA256 aynı, 39 eş (hepsi DHT / PEX). İlk eşe ulaşmak ~65 sn sürdü: ilk DHT araması önyükleme bitmeden boş tabloyla yapılıp 60 sn bekleniyordu. Düzeltildi: arama tablo dolana kadar (en çok 20 sn) bekliyor, eş bulunamazsa 5-10-20-40-60 sn aralıkla yeniden deniyor ve gerekirse yeniden önyüklüyor. Düzeltmeyle ilk eş ~33 sn'de geldi. İndirilenler silindi.
- **WebSeed (BEP 19, 2026-12-12):** `.torrent` `url-list` ve magnet `ws` motorda; yerel testte hiç eş yokken yalnızca HTTP sunucusundan çok dosyalı indirme ve bozuk veri gönderen WebSeed'in bırakılması. Gerçek sunucu: Debian netinst torrentinin kendi iki WebSeed'i (önceki denemelerde motor kullanamıyordu); 30 sn'de 250 MB, SHA-1 doğrulamalı, ikinci adres 404 verip bırakıldı. İlk sürüm parça başına istek attığı için 3,6 MB/sn'de kaldı; ardışık parçaları tek istekte alınca ≈ 8,4 MB/sn.
- **Port açma (2026-12-12):** NAT-PMP / PCP motora bağlandı (isteğe bağlı, varsayılan kapalı); elle yazılmış sahte ağ geçidiyle NAT-PMP ve yalnızca PCP konuşan iki kipte eşleme, dış portun tracker'a duyurulması ve ayar kapanınca silme sınandı. Test bir hata da buldu: "Yeniden duyur" istenirken duyuru yoldaysa gelen yanıt bir sonraki duyuruyu 60 sn sonraya yazıyor, istek kayboluyordu; düzeltildi. Ayrıca WebSeed bırakıldığında eşler sekmesinde nedenin bazen görünmemesi (seyrek test düşüşü) düzeltildi; 25 koşu üst üste geçti. Gerçek yönlendirici (2026-12-12, elle `AKIS_LIVE_PORTMAP=1` testi, port dinlenmeden): ev yönlendiricisi 5351'e gelen NAT-PMP ve PCP isteğini ICMP ile anında reddetti (desteklemiyor). **UPnP IGD (2026-12-12):** NAT-PMP ve PCP olmazsa SSDP ile IGD aranır (önce ağ geçidinin 1900 portuna bağlı soketle, olmazsa çok noktaya yayınla), cihaz tanımından WANIPConnection / WANPPPConnection denetim adresi alınır, SOAP AddPortMapping / DeletePortMapping / GetExternalIPAddress; yalnızca ağ geçidi adresindeki cihaz ve denetim adresi kabul edilir, HTTP proxy'siz, yönlendirmesiz, 5 sn ve 64 KB sınırlı; 725'te süresiz eşleme, 718'de sonraki port; sahte SSDP + SOAP yönlendiriciyle uçtan uca test (upnp_is_used_when_natpmp_and_pcp_are_missing). Ev yönlendiricisi tek noktaya SSDP'ye yanıt vermedi; çok noktaya yayın Claude'un kabuğundan macOS Yerel Ağ izni olmadığı için gönderilemedi (EHOSTUNREACH), bu yüzden UPnP gerçek yönlendiricide denenemedi. Uygulamaya `NSLocalNetworkUsageDescription` (src-tauri/Info.plist) eklendi; paketlenmiş uygulamada izin sorusu ve gerçek eşleme henüz denenmedi.
- **Akıllı engelleme (2026-12-12):** tam test koşusunda seyrek düşen bir test gerçek bir hatayı gösterdi: bozuk veri gönderen eşle aynı parçaya katkıda bulunan dürüst eş, iki karışık parça düşünce o da engelleniyordu (kötü niyetli bir eş dürüst eşleri böyle dışarıda bırakabilirdi). Artık yalnızca tek gönderenli bozuk parça engeller; karışık parçada bloklar hatırlanır ve parça doğrulanınca farklı veri gönderen engellenir. Yeni test 10, tüm bt_engine testleri 15 koşu üst üste geçti.
- **Kalan:** uTP, yerel eş keşfi yayını, torrent'e özel bağdaştırıcı yok; saf v2 torrent indirme düzeltildi ve libtorrent'in gerçek v2 test sürüsünde doğrulandı (2026-12-12; v2 magnet büyük dosyalarda hâlâ yok); melez torrentlerin `.pad` dolgu dosyaları artık diske yazılmıyor. Masaüstü arayüzü elle denenmedi.

## 1. PARITY'de "var" görünen ama gerçekte olmayan / bağlı olmayanlar

| Madde | Durum | Bulgu |
|---|---|---|
| K01–K08 BitTorrent | **YOK → düzeltildi (üçüncü tur)** | Eşler arası protokol (peer wire), DHT, UDP izleyici yok. `torrent-get` yalnızca kayıt açıyor, hiçbir bayt inmiyor (`manager/torrent.rs:314`, `:420`). `dht_enabled` yalnızca bayrak. Her kayda genel UDP izleyiciler ekleniyor ama kullanılmıyor. |
| #17 WebSeed (BEP 19), BEP 52 v2 | **Düzeltildi (2026-12-12)** | `fetch_webseed_range`, `create_bep52_torrent`, `parse_bep52_torrent` yalnızca testlerde. Saf v2 torrent'te `torrent-info` dosya listesini boş gösteriyor (`bencode.rs:335`). WebSeed motora bağlandı; saf v2 torrent iniyor ve `torrent-info` dosyaları gösteriyor (yukarıdaki BitTorrent bölümü). |
| #16 WebDAV / S3 / SFTP / SMB | **WebDAV + S3 BAĞLANDI (2026-12-12)** | `akis get dav:// s3:// sftp:// smb://` → "Desteklenmeyen şema". `protocols.rs` yalnızca testlerden çağrılıyor. SMB'de indirme işlevi hiç yok. WebDAV/S3 dosyayı tamamen belleğe alıyor (devam, ilerleme yok). SigV4 imzası AWS test vektörüyle doğru. **Düzeltme (2026-12-12):** `dav://`/`davs://` eklenirken HTTP(S)'e çevrilip normal motorla (bölümlü, sürdürülebilir) iniyor, adresteki parola anahtar deposuna alınıyor, şifresiz HTTP'de parolalı adres reddediliyor; `s3://kova/anahtar` profilden (uç nokta, bölge, erişim anahtarı; gizli anahtar anahtar deposunda) her başlatmada 12 saatlik imzalı adresle iniyor, kayıtta imzalı adres saklanmıyor; imza AWS'nin belgelediği örnekle birebir. SFTP ve SMB hâlâ yok (çevrimdışı SSH/SMB kütüphanesi yok); artık ne yapılacağını söyleyen hata veriyor (`tests/p1_cloud.rs`). |
| #29 İmzalı WASM eklentileri | **Site çözücüler BAĞLANDI (2026-12-15)** | Sanal alan iyi çalışıyor (yakıt, bellek, yetenek sınırları denendi). Ama eklenti kurma yolu yok; `verify_signed_plugin` yalnızca testlerden çağrılıyor; `wasm-run` imza denetlemiyor. **Düzeltme (2026-12-15):** `.akisplugin` paketi masaüstünden ve `akis plugins install` ile kuruluyor; imza kullanıcının güvendiği imzacı listesine göre denetleniyor; site çözücüler eklemede tanınmayan şemayı çeviriyor (`ipfs://` → `https://ipfs.io/ipfs/…`, CLI ile geçici veritabanında denendi). Diğer türler kurulmuyor. `wasm-run` yalnızca imzasız geliştirici denemesi olarak kaldı, hiçbir şey kurmuyor. |
| C12 Veri kotası | **KISMEN** | Sayıyor ama durdurmuyor: kota aşıldıktan sonra 24 MB indirme sorunsuz tamamlandı. MB yerine MiB sayıyor. |
| #31 Torrent akış sunucusu | Denenemedi | Torrent artık iniyor (üçüncü tur); akış sunucusuyla oynatma elle denenmedi. |
| K04 RSS, K06 engel listesi | Düzeltildi (üçüncü tur) | Eklenen torrent iniyor; engel listesi eşlere ve DHT'ye uygulanıyor. |
| M03 kapsamlı belirteçler | KISMEN | read/write/admin ayrımı doğru çalışıyor ama kullanıcının belirteç üretebileceği bir yol (CLI, API, arayüz) yok. |

## 2. Güvenlik

1. ~~**`akis serve --aria2` her zaman `0.0.0.0`'a bağlanıyor**, `--listen 127.0.0.1` verilse bile (`extra.rs:773` → `start_aria2_rpc(.., true, ..)`, `aria2.rs:333`).~~ Düzeltildi.
2. ~~**Antivirüs sonucu hattı durdurmuyor:** `Infected` sonrası taşıma ve bildirim sürüyor (`pipeline.rs` ~706). `quarantine_infected` hiç okunmuyor. ClamAV'ın hata kodu 2 ("not found") virüs sayılıyor.~~ Düzeltildi.
3. ~~**Webhook düz HTTP denetimi önekle yapılıyor:** `starts_with("http://127.0.0.1")`, `http://127.0.0.1.ornek.com` adresine Bearer belirteci açık gidebilir (koddan çıkarıldı).~~ Düzeltildi.
4. ~~**Eşleştirmedeki "parmak izi" TLS sertifikası değil**, rastgele bir dizi; taşıma düz HTTP (`remote.rs:397`).~~ Düzeltildi (2026-12-16): sunucu yalnızca TLS (kendinden imzalı ECDSA P-256), parmak izi gerçek sertifika özeti, istemciler sertifikaya sabitliyor; düz HTTP'de hiçbir uç çalışmıyor (`tests/m6_remote.rs`). Android istemcisi de aynı parmak izine sabitliyor (`CertPinning.kt`, `CertPinningTest`; emülatörde gerçek sunucuyla denendi).
5. ~~**CLI geçici veritabanıyla da gerçek Anahtar Zinciri'ni kullanıyor** (`Manager::new`, `manager/mod.rs:483`); `api on`, `aria2 on`, `pair-with` uygulamanın gerçek kayıtlarına yazar.~~ Düzeltildi (2026-12-16): sır deposu veritabanına bağlı. Uygulamanın kendi veritabanı anahtar deposunda `Akış` kaydını, başka bir veritabanı (`--db`, `AKIS_DB`) o veritabanına özel `Akış · <özet>` kaydını kullanıyor; uygulamanın parolalarına dokunulmuyor. Denemede `AKIS_SECRETS=memory` ya da `file` (veritabanının yanında `0600` düz metin) anahtar deposuna hiç gitmiyor; uygulamanın veritabanında bu ayar yok sayılıyor. `akis secrets` hangisinin kullanıldığını gösteriyor. Geçici veritabanıyla `api on` → ayrı süreçte `api status` dosya deposuyla denendi (`secrets::tests::scope_depends_on_database`).

## 3. Doğruluk hataları

- **SMTP:** ~~sunucu 550/503 dönse de "gönderildi" diyor~~ (düzeltildi); ~~STARTTLS ve AUTH yok~~ (2026-12-16: STARTTLS, 465'te TLS, AUTH PLAIN / LOGIN eklendi; yerel sahte sunucuyla sınandı, gerçek sağlayıcıyla denenmedi); ~~konu RFC 2047 kodlanmıyor~~ (düzeltildi).
- **HLS (`download_hls_stream`):** SAMPLE-AES şifreli baytları olduğu gibi yazıyor; fMP4 `#EXT-X-MAP` ve `#EXT-X-BYTERANGE` yok sayılıyor (dosya iki kez birleştiriliyor); canlı liste VOD gibi alınıp "tamam" deniyor; ayrı ses akışı yok sayılıyor. Düz VOD ve AES-128 (açık/örtük IV, anahtar değişimi) doğru.
- **PAC:** dize içinde `//` geçen satır (`"http://cdn.*"`) yorum sanılıp kuralı bozuyor, tüm betik `DIRECT` dönüyor (`pac.rs:208-212`). `dnsResolve`, `dnsDomainLevels`, `host ==` desteklenmiyor ve sessizce yanlış sayılıyor.
- **İçe aktarıcılar (#30):** tarayıcı CSV'sinde `tab_url` sütunu `url`'den önce gelirse sayfa adresi alınıyor; tırnaklı virgül kesiliyor; yeni JSON `.crawljob` sessizce 0; eski `.crawljob`'da `filename=` tüm adreslere uygulanıyor; aria2 RPC/Motrix `uris[].uri` biçimi atlanıyor; masaüstü içe aktarmada `dir` doğrulanmıyor ve hatalar yutuluyor (`pipeline_ui.rs` ~322).
- **Kural hattı saat koşulu UTC** (`current_utc_hour`); "22–06" Türkiye'de 01–09 oluyor.
- **`akis protocols HTTPS`:** güvenilen sertifikalı yerel sunucuda başarısız (`protocol_cache.rs` ~165, güven listesini taşımayan istemci).
- ~~**Uzaktan gönderim:** alıcı yeniden başlayınca devam bilgisi kayboluyor (bellekte tutuluyor, `remote.rs:992`).~~ Düzeltildi (2026-12-16): yarım gelen dosyanın durumu `.akis-incoming/<kimlik>.json` olarak `.part`'ın yanında tutuluyor; alınan bayt hiçbir zaman diskteki `.part` boyunu aşmıyor. Aktarım gönderen cihaza bağlı (başka eşleşmiş cihaz göremiyor, yazamıyor). Boşluk bırakan parça 409 ve sürülecek baytla, dosya boyunu aşan parça 400 ile reddediliyor (önceden her ofsete yazılıp dev seyrek dosya açılabiliyordu). Gönderen 409'da bildirilen yerden sürüyor. Bir haftadır dokunulmamış yarım dosyalar sunucu açılırken siliniyor. `tests/m6_remote.rs` (`n03_incoming_transfer_survives_receiver_restart_and_rejects_bad_chunks`).
- Küçükler: `torrent-create --piece-kb 1` sessizce 16 KB; saf v2'de `info_hash` alanı yanıltıcı; `akis get` `AKIS_DOWNLOADS`'u okumuyor (dosya çalışma klasörüne iniyor); `--allow-http` yardımda yok; MCP araç sayısı 21 (belgede 16); `update-helpers` güncellemiyor yalnızca denetliyor; WebDAV adları yüzde kodlu kalıyor; S3 uç nokta yol önekini siliyor; `get` ilerleme satırındaki hız yanlış.
- #18 içerik kopyası ve #19 SHA256SUMS yalnızca masaüstü yolunda; CLI'dan çalışmıyor (masaüstünde denenmedi).

## 4. Doğrulanıp çalışanlar

- HTTPS çoklu bağlantılı indirme, sertifika parmak izi onayı, sunucu özetiyle SHA-256 doğrulaması.
- Yarıda öldürülen indirmenin kaldığı yerden devamı.
- **Hız sınırı (C11):** 2000 KB/sn'de 1941, 1000 KB/sn'de 1024 KB/sn ölçüldü; kapatınca 20 MB/sn.
- Metalink 4 (bozuk özet doğru reddediliyor), `stats`, `where`, `why`, `diagnose`.
- **Yerel API (M03):** OpenAPI 3.1, 401/403 ayrımı, `Origin` reddi, WebSocket olayları.
- aria2 JSON-RPC (gizli anahtar zorunlu), MCP (21 araç, indirme ekleme denendi).
- Eşleştirme (tek kullanımlık kod), 4 MiB parçalı gönderim + SHA-256, yol atlatma temizliği, `unpair`.
- Şifreli ayar eşitleme: düz metin sızmıyor, yanlış parola ve bozuk dosya reddediliyor.
- Torrent oluşturma (v1) ve magnet ayrıştırma: info hash bağımsız hesapla aynı.
- WASM sanal alan sınırları, S3 SigV4 imzası, `zsync-manifest`, `stats`, `metered`, `wake-schedule` (yalnızca listeliyor ve komutu yazıyor).
- yt-dlp / gallery-dl / ffmpeg yokken temiz hata.
- Kural hattı kuru çalıştırması; webhook, ntfy, Discord ve Telegram istek biçimleri.

Yeniden üretme betikleri: `/private/tmp/claude-501/s/867517176547/scratchpad/e2e/{http,torrent,api,misc}/`.
