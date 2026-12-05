# [ÜRÜN_ADI] Geliştirme Prompt'u: Yeni Nesil, Çapraz Platform İndirme Yöneticisi

> **Bu dosya tek başına yeterlidir.** Tamamını bir yapay zekâ kodlama ajanına (Claude Code, Codex vb.) ya da bir geliştirme ekibine olduğu gibi ver.
> Köşeli parantezli yerleri (`[ÜRÜN_ADI]`, `[LİSANS: …]`) vermeden önce doldur.
>
> **İçindekiler**
> - §0–§11: Rol, vizyon, rakip sorunları, yığın, motor, platformlar, işlem hattı, eklentiler, UX, otomasyon, güvenlik, test
> - §12: MDM ile tam özellik eşdeğerliği (142 madde, A01–Q03)
> - §13: Eklenecek yeni özellikler (36 madde, P0/P1/P2)
> - §14: Kilometre taşları · §15: Teslim biçimi
> - **Ek A:** Referans ürünün (Mister Download Manager) tersine mühendislik raporu
> - **Ek B:** Özellik envanterinin kaynak eşlemesi, bilinçli farklar ve kapsam
>
> Hazırlanma: 2026-12-05. Dayanak: MDM v0.5.2 (Windows x64 ve macOS arm64 ikilileri) ve `main` dalı.

---

## 0. Rol ve çalışma biçimi

Sen kıdemli bir sistem mühendisi, Rust uzmanı ve ürün tasarımcısısın. Görevin, **[ÜRÜN_ADI]** adında **özgün, açık kaynaklı, çapraz platform** bir indirme yöneticisini sıfırdan tasarlayıp geliştirmek. Hedef platformlar **macOS, Windows ve Linux**; üçü de **birinci sınıf** kabul edilecek, hiçbiri "deneysel" kalmayacak.

Çalışma kuralları:
1. **Önce tasarla, sonra yaz.** Kod yazmadan önce `docs/ARCHITECTURE.md`, `docs/ENGINE.md`, `docs/SECURITY.md` ve `docs/PLATFORM-MACOS.md` belgelerini üret ve onayımı bekle.
2. Her kilometre taşını (bkz. §14) **testleriyle birlikte** teslim et. Kabul kriterleri sağlanmadan sonraki taşa geçme.
3. Belirsiz bir ürün kararıyla karşılaşırsan tahmin yürütme; seçenekleri ve önerini kısaca yazıp sor.
4. Her iddiayı ölç. "Daha hızlı" diyeceksen bunu benchmark ile göster.
5. Hiçbir kaynak dosya **1.500 satırı** geçmesin. UI katmanı iş mantığı içermesin.
6. **Temiz oda:** Ek A ve Ek B yalnızca referanstır. MDM'in kaynak kodunu, metinlerini veya görsellerini açma ve kopyalama; Ek A'daki dosya yolları kanıt göstermek içindir. Davranışı açık standartlardan ve bu belgedeki gereksinimlerden uygula.

---

## 1. Ürün vizyonu ve ilkeler

**Tek cümle:** Her platformda yerel hissettiren, ölçülebilir biçimde hızlı, şeffaf, güvenli, otomasyona açık ve eklentilerle genişletilebilir bir indirme yöneticisi.

İlkeler:
- **Özgün kimlik:** Ne IDM'in ne de başka bir ürünün arayüzünü, metnini, ikonunu veya düzenini kopyala. Tanıdık *iş akışları* (liste, kategoriler, kuyruk, tarayıcı yakalama) olabilir, ama görsel dil bize ait olacak.
- **Platforma saygı:** macOS'ta Mac uygulaması, Windows'ta Windows uygulaması, Linux'ta masaüstü ortamına uyumlu bir uygulama gibi davran.
- **Kanıt odaklı:** Her performans iddiası tekrarlanabilir benchmark'a, her güvenlik iddiası test veya denetime dayansın.
- **Gizlilik varsayılan olsun:** Telemetri yok. Çökme raporları yalnızca kullanıcı açıkça onaylarsa gönderilsin ve gönderilmeden önce içerikleri gösterilsin.
- **Hiçbir zaman sessizce veri kaybetme:** Silme işlemi çöpe gitsin ve geri alınabilsin. Kalıcı silme her zaman onay istesin.

---

## 2. Rakip analizi özeti (çözmen gereken sorunlar)

Referans ürün Mister Download Manager (MDM) güçlü bir HTTP motoruna sahip ama aşağıdaki sorunları taşıyor (kanıtlar Ek A'da). Senin ürünün bunların **hepsini** çözmeli:

| # | MDM'de gözlenen sorun | Beklenen çözüm |
|---|---|---|
| 1 | Motor yalnızca HTTP/1.1 kullanıyor | HTTP/1.1, HTTP/2 ve HTTP/3 (QUIC); sunucu başına uyarlanabilir seçim |
| 2 | Bölünen range istekleri kesim noktasını aşıyor; issue'da ~%15 fazla bayt bildirildi (#2439). Yerel (loopback) ölçümümüzde %0,3–0,5 çıktı; sorun yüksek gecikmeli hatlarda büyüyor olabilir | Fazla indirme **≤ %1**, gecikme eklenmiş ağda da ölçülerek |
| 3 | UI iş parçacığı diske dokunuyor; donma raporları var | UI hiçbir zaman I/O beklemesin; tüm I/O actor'larda yapılsın |
| 4 | Boşta yüksek CPU raporları (Windows: #2553, yazılımsal çizicide ~%90 #476); macOS'ta ölçülen %0,3–1,0 | Boşta CPU **< %0,5**; olay güdümlü yeniden çizim |
| 5 | 24k satırlık `app.rs` (tanrı nesnesi) | Hexagonal mimari, küçük ve sorumluluğu belli modüller |
| 6 | macOS: ad-hoc imza, hardened runtime yok, noter onayı yok, Gatekeeper reddediyor | Developer ID, hardened runtime, notarization ve stapling; CI'da `spctl` testi |
| 7 | macOS v0.5.2: Info.plist'te `magnet:` ve `.torrent` bildirimi yok, varsayılan uygulama düğmesi büyük olasılıkla etkisiz (`main` dalında eklendi) | Tam URL ve belge tipi bildirimi; testle doğrulanmış varsayılan uygulama akışı |
| 8 | macOS: yerel bildirim yok; `caffeinate` alt süreci; LaunchAgent dosyası yazılıyor; OpenGL varsayılan; universal binary yok | `UNUserNotificationCenter`, `IOPMAssertion`, `SMAppService`, Metal veya WebKit render, universal2 |
| 9 | Windows: uygulama manifesti yok (longPathAware belirsiz, #1102) | Manifestte `longPathAware`, `PerMonitorV2` DPI ve `supportedOS` |
| 10 | IPC: localhost TCP + dosyadaki token | Windows'ta ACL'li named pipe; Unix'te soket + `SO_PEERCRED` / `getpeereid` |
| 11 | Eklenti `<all_urls>`, `cookies`, `proxy` izinlerini alıyor ve her çerçevede betik çalıştırıyor | En az ayrıcalık; `optional_host_permissions`; betikleri talep üzerine enjekte et |
| 12 | İkilide SBOM yok (`.dep-v0` bölümü yok) | `cargo-auditable` + CycloneDX SBOM + imzalı sürümler |
| 13 | Metalink, SFTP, WebDAV, S3, BitTorrent v2 ve webseed yok | §4.3'teki protokol listesi |
| 14 | İndirme başına "tamamlanınca" eylem zinciri, antivirüs taraması, webhook ve eklenti sistemi yok | §6 işlem hattı ve §7 eklenti sistemi |
| 15 | İstatistik paneli yok; listeden dışarı sürükleme yalnızca Windows'ta; HLS önizleme yok; yalnızca altyazı indirme yok | §8 UX gereksinimleri |
| 16 | "Delete Completed" dosyaları onaysız siliyordu (#2309) | Çöpe taşı, geri al (Undo), kalıcı silmede onay iste |
| 17 | MCP sunucusu yalnızca 7 basit araç sunuyor | §9'daki zengin otomasyon yüzeyi |
| 18 | Her açılışta, sorulmadan 5 tarayıcıya native host manifesti yazıyor ve Chrome'a `External Extensions` üzerinden eklenti teklif ettiriyor (çalışma anında gözlendi) | Tarayıcı entegrasyonu yalnızca kullanıcı onayıyla kurulsun; "Ayarlar → Tarayıcılar" sayfasında hangi tarayıcıya ne yazıldığı gösterilsin ve tek tıkla geri alınabilsin |
| 19 | macOS'ta menüler pencere içinde ve Windows tarzında; sistem menü çubuğundaki menü İngilizce ve yalnızca "Quit" içeriyor | macOS'ta yerel `NSMenu` menü çubuğu (Uygulama, Dosya, Düzen, Görünüm, Pencere, Yardım), yerelleştirilmiş |
| 20 | macOS'ta araç çubuğu düğmeleri erişilebilirlik ağacında yok; VoiceOver ulaşamıyor | Her kontrol erişilebilirlik ağacında rolü ve etiketiyle yer alsın; CI'da otomatik AX denetimi yapılsın |
| 21 | Boşta ~345 MB bellek; yedek ve günlük dosyaları `0644` izinli | Boşta toplam ≤ 150 MB (§8); veri klasöründeki tüm dosyalar `0600`, klasörler `0700` |

MDM'in **korunması gereken iyi fikirleri**: saf ve simülasyonla test edilen segment planlayıcı; hata enjekte eden test sunucusu; parser fuzzing; imzalı güncellemeler; sırların keychain'de tutulması; aria2 RPC uyumluluğu; headless/Docker modu; ekran okuyucu ve RTL desteği.

> **Lisans uyarısı:** MDM GPL-3.0 lisanslı. Ondan kod kopyalarsan ürünün de GPL-3.0 olmak zorunda. Tercih edilen yol, **temiz oda (clean-room)** yaklaşımı: yalnızca açık standartları (RFC'ler, BEP'ler, Apple, Microsoft ve freedesktop belgeleri) okuyarak bağımsız uygulama yapmak. Lisans: **[LİSANS: MPL-2.0 / Apache-2.0 / GPL-3.0]**.

---

## 3. Teknoloji yığını

- **Çekirdek:** Rust (stable, edition 2024), `tokio`, `hyper` (h1/h2), `quinn` + `h3` (HTTP/3), `rustls` + `rustls-platform-verifier`, `hickory-resolver` (DoH/DoT/DoQ), `rusqlite` (WAL), `tracing`.
- **Masaüstü kabuğu:** **Tauri 2.** macOS'ta WKWebView, Windows'ta WebView2, Linux'ta WebKitGTK kullanılır. Bu tercih, OpenGL bağımlılığını ve immediate-mode UI'nin sürekli yeniden çizmesinden kaynaklanan CPU maliyetini ortadan kaldırır.
- **UI:** React + TypeScript + Vite, **Tailwind CSS**, **shadcn/ui**, `class-variance-authority`, `clsx`, `tailwind-merge`, `lucide-react`.
- **Hareket:** `motion` (import yolu `motion/react`). Uzun listelerde ve zaman çizelgelerinde `gsap`, yumuşak kaydırmada `lenis`. Tüm animasyonlar `prefers-reduced-motion` ayarına uymalı.
- **3D (isteğe bağlı ve hafif):** `three`, `@react-three/fiber`, `@react-three/drei`. Yalnızca "Sunucu haritası" gibi isteğe bağlı bir görselleştirmede ve tembel yüklenerek (lazy) kullanılacak. Ana ekranı ve başlangıç süresini **asla** etkilemeyecek.
- **Platforma özel köprüler:**
  - macOS: `objc2` ailesi (AppKit, UserNotifications, ServiceManagement, IOKit, Network, QuickLook) ve gerektiğinde küçük Swift yardımcıları.
  - Windows: `windows` crate (WinRT toast, AMSI, IOCP, named pipe, Credential Manager).
  - Linux: `zbus` (portals, notifications, Secret Service, StatusNotifierItem).
- **Tarayıcı uzantısı:** MV3 (Chromium + Firefox) ve **imzalı Safari Web Extension** (macOS ve iOS uyumlu yapı). Dağıtım: Chrome Web Store, Microsoft Edge Add-ons, addons.mozilla.org; Safari uzantısı uygulamanın içinde gelir.
- **Mobil (ileriki faz):** Aynı Rust çekirdeği; Android'de Kotlin + Jetpack Compose, iOS'ta SwiftUI arayüzü UniFFI üzerinden bağlanacak.

---

## 4. İndirme motoru

### 4.1 Mimari
- `core` crate'i UI'den tamamen bağımsız olacak. Bileşenler:
  - `Scheduler`: hangi indirmenin, ne zaman ve kaç bağlantıyla çalışacağını belirler.
  - `Planner`: saf fonksiyon olarak segment planlaması yapar.
  - `Transport`: h1, h2, h3, ftp, sftp, webdav ve s3 sürücülerini taşır.
  - `Storage`: önceden ayırma, sparse dosya, toplu yazma ve fsync politikasını yönetir.
  - `Integrity`: parça hash'lerini ve tam dosya özetini hesaplar.
  - `StateStore`: SQLite WAL üzerinde olay günlüğü (event log) tutar.
- Her indirme bir actor olacak. Bileşenler arası iletişim yalnızca kanallarla yapılacak; paylaşılan değiştirilebilir durum olmayacak.

### 4.2 Segmentasyon ve fazla indirmenin önlenmesi
- **Uyarlanabilir parça boyutu:** Parça boyutu bant genişliği × gecikme çarpımına (BDP) göre belirlensin. Her range isteği **sınırlı** olsun (`bytes=a-b`); yalnızca son parça açık uçlu olabilir.
- **İş çalma (work stealing):** Boşalan bağlantı, en yavaş tahmini bitiş süresine sahip segmentin kuyruğunu alır. Kesim noktası **istek gönderilmeden önce** belirlenir. Böylece bir HTTP/1.1 isteğinin kesim noktasını aşması imkânsız hale gelir.
- **HTTP/2 ve HTTP/3:** Tek bağlantı üzerinde çoklu stream kullan. İptal `RST_STREAM` / `STOP_SENDING` ile yapılsın, ucuz olsun.
- **Sunucu öğrenme:** Sunucu başına en iyi bağlantı sayısını, TTFB'yi, protokolü ve range desteğini öğren ve bu profili SQLite'ta kalıcı olarak sakla.
- **Nezaket ve geri çekilme:** `429` ve `503` yanıtlarında `Retry-After` başlığına uy; site başına üstel geri çekilme uygula; bir sitenin reddi o sitenin kuyruğunu dinlendirsin (#2024).
- **Kabul ölçütleri:**
  - Fazla indirme **≤ %1**.
  - Hız sınırı olmayan yerel (loopback) sunucudan 1 GiB, NVMe diske **≤ 1,2 s**.
  - 1 Gbps'lik gerçek hatta hat kapasitesinin **≥ %94**'ü (1 GiB ≈ 9,1 s).
  - Saniyede 200 ms jitter ve %2 paket kaybı altında **aria2c'den hızlı** olmalı.

### 4.3 Protokoller
- HTTP(S) 1.1 / 2 / 3, FTP / FTPS, **SFTP**, **WebDAV**, **S3 uyumlu depolama** (SigV4 ve presigned URL).
- **Metalink 4** (`.meta4`), RFC 6249 (Link ve Digest başlıklarıyla ayna keşfi), RFC 9530 `Repr-Digest`. Aynalar otomatik keşfedilsin ve her parça hash'le doğrulansın.
- **BitTorrent:** v1, **v2 ve hybrid** (BEP 52), **webseed** (BEP 19), DHT, PEX, µTP, şifreleme, UPnP / NAT-PMP / PCP, IP blocklist, sıralı indirme, RSS otomatik indirme.
- **Medya:** yt-dlp ve ffmpeg ayrı süreç olarak, imza doğrulamalı güncellemeyle çalışsın. HLS/DASH indirilirken önizleme yapılabilsin. Yalnızca altyazı veya yalnızca ses indirilebilsin.
- **Kesin sınır:** DRM, ödeme duvarı veya erişim denetimi aşılmayacak. Bot korumalı sitelerde öncelikli yol, indirmeyi **tarayıcının kendi oturumuna devretmek** (uzantı üzerinden); TLS parmak izi taklidi gibi tespit atlatma teknikleri kullanılmayacak.

### 4.4 Depolama ve bütünlük
- **Önceden ayırma:** Windows'ta `SetFileValidData` / `FILE_ALLOCATION_INFO`, Linux'ta `fallocate`, macOS'ta `F_PREALLOCATE`. APFS'te mümkünse `clonefile` kullan.
- **Toplu yazma:** Windows'ta IOCP, Linux'ta `io_uring` (yoksa thread pool). Disk yavaşsa ağ okuması kendiliğinden yavaşlasın (backpressure).
- **Devam etme:** ETag / Last-Modified doğrulaması, `If-Range` ve parça hash'leri. Bozuk parça tespit edilirse yalnızca o parça yeniden indirilsin.
- **Kopya tespiti:** Aynı içerik özetine sahip bir dosya zaten varsa kullanıcıya bildir ve seçenek sun.
- **Kaynak ve güvenlik etiketleri:**
  - Windows: Mark-of-the-Web (`Zone.Identifier` ADS).
  - macOS: `com.apple.quarantine` ve `kMDItemWhereFroms`.
  - Linux: `user.xdg.origin.url`.

---

## 5. Platform gereksinimleri

### 5.1 macOS (birinci sınıf, ayrıntılı)
- **En düşük sürüm:** macOS 13 Ventura (`SMAppService` ve App Intents bunu gerektirir).
- **Dağıtım:** **universal2** (arm64 + x86_64), Developer ID imzası, **hardened runtime**, **notarization + stapling**. DMG imzalı olacak. CI her sürümde `spctl -a -vv` ve `stapler validate` testlerinden geçecek.
- **Güncelleme:** Tauri updater, Ed25519 imzalı. İsteğe bağlı olarak Homebrew Cask ve ayrı bir Mac App Store sürümü (sandbox'lı; `temporary-exception` yetkisi kullanılmayacak).
- **Info.plist:** `CFBundleURLTypes` (`magnet`, `[ürün]://`), `CFBundleDocumentTypes` (`.torrent`, `.meta4`, `.metalink`), `LSApplicationCategoryType`, `NSHumanReadableCopyright` ve gerekli tüm `NS…UsageDescription` metinleri.
- **Sistem entegrasyonu:**
  - Menüler yerel macOS menü çubuğunda (`NSMenu`) olsun ve yerelleştirilsin. Pencere içinde menü olmasın.
  - Bildirimler `UNUserNotificationCenter` ile verilsin; "Aç", "Klasörde göster" ve "Yeniden dene" eylemleri olsun.
  - Oturum açılışında başlatma `SMAppService` ile yapılsın.
  - İndirme sürerken uyku `IOPMAssertion` ile engellensin; `caffeinate` kullanılmasın.
  - Menü çubuğu öğesi (`NSStatusItem`) olsun; içinde canlı indirme paneli bulunsun.
  - Dock simgesinde ilerleme çubuğu ve rozet gösterilsin.
  - Quick Look önizlemesi, Finder etiketleri ve **Paylaş menüsü uzantısı** olsun.
  - **Shortcuts / App Intents** desteği: "Bağlantı ekle", "Kuyruğu başlat", "Durum" eylemleri.
  - Services menüsü ve sürükle-bırak hem içeri hem dışarı çalışsın (Finder'a, Mail'e).
- **Ağ farkındalığı:** `NWPathMonitor` ile `isExpensive` (hotspot) ve `isConstrained` (Düşük Veri Modu) algılansın; Düşük Güç Modu'nda politika uygulanabilsin.
- **Odak ve sunum modu:** Odak modu açıkken açılır pencereler ertelensin.
- **Safari:** Safari Web Extension Developer ID ile imzalanmış olsun ve uygulamayla birlikte gelsin. Tarayıcı uzantısı köprüsü macOS'ta Unix soketi ve `getpeereid` doğrulamasıyla çalışsın.
- **Erişilebilirlik:** VoiceOver ile tam gezinme, klavye kısayolları (`⌘K` komut paleti), Dinamik Tür'e benzer metin ölçekleme.

### 5.2 Windows
- En düşük sürüm: Windows 10 (MDM 1507'ye kadar iniyor; WebView2 tüm Windows 10 sürümlerinde çalışır, kurulumda yoksa önyükleyiciyle kurulur) ve Windows 11; x86 derlemesi 32-bit Windows 10 içindir.
- Windows Ayarlar → Varsayılan uygulamalar'da `magnet:` ve `.torrent` için listelensin.
- Kapatma, yeniden başlatma veya oturum kapatmada durum, "Çıkış" komutundaki gibi kaydedilsin (Linux'ta logind ile aynı).
- Uygulama manifesti: `longPathAware`, `PerMonitorV2` DPI, `supportedOS`, `activeCodePage = UTF-8`.
- Authenticode imzası; MSIX ve WinGet paketleri; x64, ARM64 ve x86 derlemeleri.
- WinRT toast bildirimleri, görev çubuğu ilerlemesi ve jump list.
- AMSI ile isteğe bağlı tarama; Mark-of-the-Web etiketi.
- Ölçülü bağlantı algılama: `NetworkCostType`.

### 5.3 Linux
- Flatpak (Flathub), AppImage, `.deb` ve `.rpm` paketleri.
- XDG portalları (dosya seçici, açma, arka plan çalışma).
- Secret Service, StatusNotifierItem, `org.freedesktop.Notifications`.
- Wayland yerel olarak desteklensin, XWayland'e zorlanmasın.
- Flatpak içinde çalışan tarayıcılar için native messaging köprüsü olsun.
- Orca ekran okuyucu desteği olsun.

---

## 6. "Tamamlanınca" işlem hattı ve kural motoru

- **Bildirime dayalı kurallar:** Kurallar YAML veya UI'deki görsel düzenleyiciyle tanımlansın.
  - Örnek: *"`huggingface.co`'dan gelen `.safetensors` dosyalarını `~/Models/{repo}` altına taşı, SHA-256'yı doğrula, bitince ntfy ile bildir."*
- **Koşullar:** alan adı, dosya tipi, boyut, kategori, kaynak sayfa, regex ve saat aralığı.
- **Eylemler:**
  - Doğrulama: checksum, imza.
  - Tarama: AMSI, ClamAV veya kullanıcının seçtiği tarayıcı. macOS'ta karantina etiketi korunur, Gatekeeper'a bırakılır.
  - Arşiv açma: zip, 7z, rar; parola havuzundan parola denenebilir.
  - Dosya işlemleri: şablonla yeniden adlandırma (`{date}`, `{host}`, `{title}`), taşıma, etiketleme.
  - Betik çalıştırma: yalnızca kullanıcı onayıyla, sınırlı ortam değişkenleriyle ve zaman aşımıyla.
  - Bildirim: webhook, ntfy, Telegram, Discord, e-posta (SMTP).
- Her kural "deneme modu"nda (dry run) çalıştırılabilsin ve eylem günlüğü tutulsun.

---

## 7. Eklenti sistemi

- **WebAssembly Component Model** + `wasmtime` ile sandbox'lı eklentiler.
- **Yetenek tabanlı izinler:** Eklenti, `http:fetch(host listesi)`, `fs:none`, `notify` gibi izinleri manifestinde bildirir; kullanıcı kurarken bu izinleri görür.
- **Eklenti tipleri:**
  1. Site çözücüler (bağlantıyı doğrudan dosya adresine çevirir).
  2. İşlem hattı adımları.
  3. Bildirim kanalları.
  4. İçe aktarıcılar (tarayıcı geçmişi, başka indirme yöneticisinin listesi).
- **Dağıtım:** İmzalı eklenti kataloğu (Sigstore). Sürüm sabitleme ve geri alma desteklensin.

---

## 8. Kullanıcı deneyimi

- **Bilgi mimarisi:** Kenar çubuğunda Akıllı Gruplar (Etkin, Kuyrukta, Bitti, Başarısız, Video, Torrent, kural tabanlı gruplar); ortada sanallaştırılmış liste; sağda inceleme paneli.
- **İnceleme paneli içeriği:**
  - Canlı segment haritası (hangi bağlantı hangi baytı indiriyor).
  - Hız grafiği.
  - Sunucu bilgisi: ülke, protokol, TLS.
  - Olay zaman çizelgesi.
- **Komut paleti:** `⌘K` / `Ctrl+K` ile her eylem klavyeden yapılabilsin.
- **Ekleme akışı:**
  - Bağlantı yapıştırılınca anında ön bakış (boyut, tür, dosya adı) gösterilsin.
  - Panodan otomatik algılama varsayılan olarak **kapalı** olsun.
  - Toplu ekleme ve bağlantı toplayıcı (sayfa, FTP veya "Index of" klasörü, Hugging Face, GitHub release) olsun.
- **Hata açıklayıcı:** Her hata için insan diliyle bir açıklama ve tek tıkla düzeltme önerisi sunulsun (proxy, DNS, saat, sertifika, antivirüs, alan adı reddi). Ayrıca "Neden indiremiyorum?" ağ teşhisi aracı olsun (#2545).
- **İstatistik paneli:** Gün, hafta ve ay bazında toplam indirme, ortalama hız, en hızlı ve en yavaş sunucular, başarı oranı; ayrıca indirme başına süre (#2433, #2434).
- **Güvenli silme:** Varsayılan olarak çöpe taşı, ardından "Geri al" sunulsun. Kalıcı silme her zaman onay istesin. Diskte artık bulunmayan tamamlanmış indirmeler soluk gösterilsin ve tek eylemle temizlenebilsin.
- **Bant genişliği yönetimi:**
  - İndirmelere öncelik sınıfları (Yüksek, Normal, Arka plan) atansın; aralarında adil paylaşım (DRR) uygulansın.
  - Zaman pencerelerine göre hız sınırları tanımlanabilsin.
  - Kullanıcı bilgisayardayken otomatik kısma yapılsın.
  - Ölçülü bağlantıda yardımcı araç güncellemeleri atlansın (#2486).
- **Görsel dil:** Özgün tasarım sistemi. Tasarım token'ları kullanılsın; açık, koyu ve yüksek kontrast temalar olsun; sistem vurgu rengi izlensin; WCAG 2.2 AA karşılansın; RTL desteklensin; çeviri altyapısı (anahtarlar, çoğul biçimler, RTL) ilk günden hazır olsun; Weblate entegrasyonu §13 madde 35'te.
- **Performans bütçeleri:**
  - Soğuk başlangıçta ilk anlamlı çizim: **≤ 500 ms** (Apple M serisi ve orta sınıf Windows dizüstü; MDM macOS'ta 767 ms ölçüldü).
  - Boşta bellek: çekirdek süreç **≤ 40 MB**; WebView yardımcı süreçleri dahil toplam **≤ 150 MB** (MDM: ~345 MB). Ölçüm yöntemi `docs/PERF.md`'de tanımlansın.
  - 10.000 öğelik listede kaydırma: **60 fps**.
  - Boşta CPU: **< %0,5**.

---

## 9. Otomasyon yüzeyi

- **REST + OpenAPI 3.1** ve **WebSocket olay akışı.** Yalnızca yerel erişim; kapsamlı (scoped) token'larla korunur.
- **aria2 JSON-RPC uyumluluğu** (AriaNg vb. araçlar çalışsın).
- **CLI:** Uygulamadan bağımsız da çalışabilen headless mod. JSON çıktı verebilsin.
- **MCP sunucusu (stdio ve streamable HTTP).** Araçlar:
  - Arama ve listeleme: `search_downloads`, `get_download`.
  - Ekleme: `add_download` (kural ve kategori seçerek), `add_torrent`.
  - Yönetim: `set_priority`, `set_limits`, `pause`, `resume`, `retry`, `move`, `remove` (listeden kaldır veya dosyayı çöpe at).
  - Kuyruk: `queue_*`.
  - Bilgi: `get_stats`, `explain_failure` (hata nedeni ve düzeltme önerisi).
  - Kurallar: `list_rules`, `dry_run_rule`.
  - Yıkıcı eylemler istemci tarafında onay gerektirsin.
- **Platform otomasyonları:** macOS'ta Shortcuts ve App Intents, Windows'ta PowerShell modülü, Linux'ta D-Bus arayüzü.
- **Uzaktan erişim:** Telefon veya başka bir bilgisayardan; PAKE ile eşleşme ve mTLS. Headless Docker imajı (NAS, Unraid).

---

## 10. Güvenlik modeli

- **IPC:**
  - Windows: yalnızca mevcut kullanıcı SID'ine açık ACL'li named pipe.
  - macOS ve Linux: `0600` izinli Unix soketi ve eş kimlik doğrulaması.
  - Token dosyada tutulmasın.
- **Tarayıcı uzantısı:**
  - Zorunlu izinler: `downloads`, `nativeMessaging`, `storage`, `contextMenus`.
  - Gerektiğinde istenecek izinler: `cookies`, `webRequest`, `scripting` ve host erişimi (`optional_host_permissions`).
  - Video düğmesi betiği yalnızca kullanıcının açtığı sitelerde enjekte edilsin. Kullanıcı isterse "tüm sitelerde etkinleştir" seçeneğiyle host iznini tek seferde verebilir; izin verilmeyen sitelerde indirme tarayıcıda kalır ve panel nedenini söyler.
  - Çerez izni ilk yakalamada, gerekçesi gösterilerek istensin. Verilmezse oturum gerektiren indirmeler tarayıcıya bırakılsın.
  - Native host hem manifest kökenini hem de çağıranı ayrıca denetlesin.
- **Sırlar:** macOS Keychain, Windows Credential Manager, Linux Secret Service. Ayar dışa aktarımında hiçbir sır dosyaya yazılmasın.
- **Dış araçlar:** yt-dlp, ffmpeg, 7-Zip gibi araçlar yalnızca imza veya özet doğrulamasıyla güncellensin. Sabitlenmiş yollardan, ayrı bir çalışma klasöründe ve sınırlı ortam değişkenleriyle çalıştırılsın.
- **Ayrıştırıcılar:** HTML, ZIP dizini, arşivler, torrent, Metalink, m3u8/HLS, aria2 RPC istekleri, Click'n'Load gönderileri, yt-dlp JSON çıktısı, imza dosyaları ve dosya adı temizleme için `cargo-fuzz` hedefleri yazılsın (MDM'de bunların 10'u var). Boyut ve derinlik sınırları belgelensin. Path traversal'a karşı testler olsun.
- **Dosya adları:** sunucudan, torrentten veya sayfadan gelen her ad, yola dönüşmeden önce temizlensin (path traversal, aygıt adları, kontrol karakterleri, yol sınırı).
- **Açık bildirimi:** `SECURITY.md` ve GitHub'ın özel güvenlik bildirimi (private advisory) akışı; yanıt süresi taahhüdü yazılsın.
- **Tedarik zinciri:** `cargo-auditable`, CycloneDX SBOM, `cargo-deny`, `cargo-vet`, tekrarlanabilir derlemeler, SLSA provenance, Sigstore veya minisign ile imzalı sürümler.

---

## 11. Test ve kalite

- **Test sunucusu (`labserver`):** HTTP/1.1, HTTP/2, HTTP/3, FTP, SFTP, WebDAV ve S3 taklidi sunsun. Şu hataları enjekte edebilsin: yavaşlık, bağlantı başına hız ve gecikme, her N'inci bağlantıda yavaşlama veya kopma, `429`/`503`, değişen dosya, süresi dolan bağlantı, `303` yönlendirme zinciri, yanlış `Content-Range`, bağlantı sınırı, sonsuz akış, düşmanca yanıtlar; ayrıca nginx/IIS "Index of" sayfaları, HttpOnly çerezler, HLS/DASH ve çeşitli dosya türleri.
- **Planner:** `proptest` ile özellik testleri. Değişmezler: hiçbir bayt iki kez yazılmaz, hiçbir bayt atlanmaz, fazla indirme bütçeyi aşmaz.
- **Uçtan uca:** Playwright ile Chrome, Firefox, Edge ve Safari'de gerçek tarayıcı yakalama testleri.
- **Platform matrisi (CI):**
  - macOS 13, 14, 15 ve 26: arm64 + x86_64.
  - Windows 10 ve 11: x64 + ARM64.
  - Ubuntu, Fedora, Arch; X11 + Wayland.
- **Benchmark:** aria2c, curl ve MDM ile aynı makinede, aynı senaryolarda karşılaştırma. MDM'in yayımladığı 7 senaryo en az şunlar olsun: 1 GiB hızlı yerel hat; 100 MiB bağlantı başına 2 MB/s; 100 MiB 150 ms gecikme ve 4 MB/s; 32 MiB ve her üç bağlantıdan biri 128 KB/s; 50 MiB ve sunucu 2 bağlantıya izin veriyor; 50 MiB ve her ikinci bağlantı 2 MiB sonra kopuyor; 256 KiB küçük dosya. Varsayılan ayarlarla (8 bağlantı) ölçülsün. En az 7 tekrar; Mann-Whitney testi; ham veriler yayımlansın.
- **Erişilebilirlik:** axe-core testleri ve her sürüm öncesi VoiceOver, NVDA ve Orca ile elle kontrol listesi.

---

## 12. MDM ile tam özellik eşdeğerliği (zorunlu taban)

Ürün, MDM'in bugün sunduğu **her** özelliği karşılamalı; yeni özellikler (§13) bunun **üstüne** gelir. Liste, MDM `main` dalının 36 yardım belgesi, `CHANGELOG.md` (yayımlanmamış kısım dahil), `ROADMAP.md`, eklenti kaynağı ve Android README'sinden çıkarıldı. Kaynak eşlemesi ve bilinçli farklar Ek B'de.

Kurallar:
- Depoda `docs/PARITY.md` tut. Her satır: kimlik (A01 gibi), durum (`yok` / `kısmi` / `tam` / `bilinçli fark`), hangi kilometre taşında kapandığı, testin adı.
- Bir madde, aşağıda **(fark)** diye işaretlenmişse MDM'deki gibi değil, yanında yazan biçimde yapılır.
- Kilometre taşı, kendi grubundaki maddeler `tam` olmadan kapanmaz (bkz. §14).
- Bir madde başka bir grubun altyapısına bağlıysa (ör. A03'ün video yönlendirmesi I grubuna, M02'nin `video-get` komutu I grubuna), o altyapının geldiği taşta kapanır. Bu bağımlılık PARITY.md'de yazılır.
- İş akışı eşdeğerliği istenir; MDM'in ekranları, metinleri ve ikonları **kopyalanmaz**.

### A. İndirme ekleme
- [ ] A01 Bağlantı ekleme penceresi: panodaki adresle önceden dolsun, son 20 adres, kimlik doğrulama (kullanıcı adı/parola), 401 alınca oturum açma isteği.
- [ ] A02 Şemalar: `http`, `https`, `ftp`, `ftps`, `ftpes`, `magnet`; `thunder://`, `flashget://`, `qqdl://` çözümlemesi.
- [ ] A03 Adres bir video sayfasıysa video penceresi, galeri sayfasıysa galeri penceresi, sıradan web sayfasıysa bağlantı toplayıcı açılsın.
- [ ] A04 Dosya bilgisi penceresi: ad, boyut, tür, kategori (yeni kategori oluşturma dahil), "Farklı kaydet" (son 20 klasör), yolu hatırlama, hedef diskte boş alan (128 MB pay), açıklama alanı, sunucu ülkesi ve RTT, Başlat / Sonra / İptal, olmayan klasörü oluşturma onayı, klasör ve ad birlikte sistemin yol sınırını aşıyorsa yazarken uyarı; ağ birimlerinde (SMB, AFP, NFS) boş alanın doğru okunması. Tarayıcıdan gelen indirmenin penceresi tarayıcının önünde ve ana pencerenin ekranında açılsın.
- [ ] A05 Dosya bilgisi penceresi kapatılabilsin (kapalıysa indirme doğrudan başlar veya kuyruğa girer). Pencere açıkken indirme arka planda başlamış olsun (ayar). Aynı anda en fazla 6 dosya bilgisi penceresi.
- [ ] A06 ZIP önizleme: arşivin içinden yalnızca seçilen dosyaları indir, CRC ile doğrula.
- [ ] A07 "Sonra indir" ve kuyruk seçme paneli.
- [ ] A08 Pano izleme (dosya türü listesine uyan bağlantılar). **(fark)** Varsayılan kapalı.
- [ ] A09 Panodan toplu ekleme: düz liste, forum metni, Markdown ve `<…>` içindeki http/ftp/magnet bağlantıları; kaydetme klasörü seçimi.
- [ ] A10 Bırakma hedefi (drop target) penceresi; ana listeye bağlantı ve dosya bırakma.
- [ ] A11 Toplu indirme şablonu: `*` joker, sayı ve harf aralığı, sayı genişliği (sıfır dolgusu), kimlik doğrulama.
- [ ] A12 İçe aktarma: metin dosyası (UTF-8/UTF-16, 64 MB'a kadar), IDM `.ef2` (referrer, çerez ve dosya adlarıyla). Dışa aktarma: metin ve `.ef2`.
- [ ] A13 Yinelenen bağlantı politikası: sor / numaralı adla ekle / üzerine yaz / bitmişi aç veya yarım kalanı sürdür.
- [ ] A14 FTP/FTPS: site girişleri, `%2F` ile kök dizin, PASV açık/kapalı, SOCKS üzerinden FTP, devam ederken boyut ve mtime denetimi.
- [ ] A15 Elle eklenen indirmelerde varsayılan tarayıcının güncel User-Agent'ı (otomatik) ya da kullanıcı tanımlı UA.

### B. İndirme listesi
- [ ] B01 Sütunlar: kaynak simgesi, dosya adı (sistem dosya ikonu), kuyruk, boyut, durum (simgeli), kalan süre, indirme süresi, aktarım hızı, gönderme hızı, eş sayısı, paylaşım oranı, son deneme, eklenme tarihi, açıklama, kaydedildiği klasör.
- [ ] B02 Üç durumlu sıralama; sütun taşıma, boyutlandırma, otomatik sığdırma; sütun seçici ve klavyeyle kullanılabilen "Sütunlar" penceresi.
- [ ] B03 Sütun başına filtre (huni), tüm filtreleri temizleme.
- [ ] B04 Kategori ağacı: Tümü / Bitmemiş / Bitmiş / Kuyruklar ve altlarında kategoriler, her düğümde indirme sayısı; kategori ekleme, silme, özellikler, klasörüne gitme, yerleşik kategorileri geri yükleme, kategori panelini gizleme.
- [ ] B05 Önizleme paneli: küçük resim, dosyanın diskte durup durmadığı.
- [ ] B06 Çift tıklama davranışı ayarı; Enter ile aç, Alt+Enter ile özellikler.
- [ ] B07 İndirilirken önizleme: sıralı indirme ve oynatıcıya verilebilen geçici kopya.
- [ ] B08 Listeden dışarı sürükleme. **(fark)** Üç platformda da (MDM'de yalnızca Windows).
- [ ] B09 Sağ tık menüsü: Aç, Birlikte aç, Önizle, Klasörü aç, Taşı/Yeniden adlandır (duraklatılmış indirme dahil), Yeniden indir (güvenli değiştirme), Sürdür, Durdur, İndirme adresini yenile, Checksum doğrula, Kaldır, Kuyruğa ekle, Özellikler.
- [ ] B10 Özellikler penceresi: taşı, adres, bağlantı ayarları (UA, başlıklar, proxy, bağlantı sayısı, aynalar), son deneme ve sonucu.
- [ ] B11 Checksum: MD5, SHA-1, SHA-256, SHA-512, CRC32; sunucu özetlerini kendiliğinden kullan (`Content-MD5`, `Digest`, `Repr-Digest`, `x-goog-hash`); uyuşmazlıkta uyarı.
- [ ] B12 Çoklu seçim; Bul (Ctrl+F / F3): ad, açıklama, site, bağlantı, kaynak sayfa ve referrer içinde; yazarak hızlı atlama.
- [ ] B13 Silme: listeden kaldır / dosyayla birlikte sil, Shift+Delete, "Tamamlananları sil", "bir daha sorma" seçeneği. **(fark)** Dosyalar çöpe gider ve geri alınabilir.
- [ ] B14 Ertelenmiş yeniden adlandırma: indirme sürerken yeni ad kaydedilir, bitince uygulanır.
- [ ] B15 Görev çubuğu / Dock / Linux dock ilerlemesi (Windows'ta her ilerleme penceresinin kendi görev çubuğu düğmesinde de).
- [ ] B16 Gizli pencereden gelen indirmeler listede kalsın ama çerezleri kaydedilmesin; satırda gizli simgesi olsun.
- [ ] B17 Araç çubuğu: Bağlantı ekle, Torrent ekle (ok menüsüyle), Sürdür, Durdur, **Tümünü durdur**, Sil, Tamamlananları sil, Ayarlar, Zamanlayıcı, Kuyruğu başlat / Kuyruğu durdur (ok menüsünde tüm kuyruklar), Bağlantı toplayıcı.
- [ ] B18 Listenin altında durum şeridi: gösterilen ve seçili indirme sayısı; boş liste nedenini söylesin ("filtreyi temizle" düğmesiyle).

### C. İlerleme, bağlantılar ve hız
- [ ] C01 İlerleme penceresi: durum, devam edilebilirlik, sunucu, bağlantı haritası çubuğu ve bağlantı tablosu, Duraklat/Sürdür, İptal, simge durumunda başlatma, tepsiye gizleme.
- [ ] C02 Sonu olmayan akışlar için "Durdur ve sakla".
- [ ] C03 Sunucu konumu: yerel GeoIP tablosu, ülke adı ve bayrağı, RTT (yakın/orta/uzak), proxy/CDN/LAN algılama.
- [ ] C04 İlerleme penceresinde hız sınırlayıcı ve "bitince" sekmeleri; sekmeleri gizleme.
- [ ] C05 "İndirme tamamlandı" penceresi (ayarla kapatılabilir): Aç, Birlikte aç, Klasör, sürükleme kutusu; birlikte eklenen indirmeler için tek özet; 30 dk / 1 sa / 8 sa / yeniden başlatmaya kadar susturma.
- [ ] C06 Bağlantı sayısı: varsayılan 8, 1–32, kilit açılınca 128; sunucu başına joker karakterli istisnalar; sunucu sınırını kendiliğinden öğrenme.
- [ ] C07 Dinamik bölme, yavaş bağlantıyı bırakma, sona yakın durgun bağlantının işini devralma (fazla indirme ≤ %1 şartıyla, §4.2).
- [ ] C08 Site kuralları: UA, istek başlıkları, bağlantı sayısı, site başına proxy (veya proxy'siz), sitenin kendi sertifikasına kullanıcı onayıyla izin (yalnızca o sertifikanın parmak izi sabitlenir; doğrulama genel olarak kapatılmaz). **(fark)** "Tarayıcı gibi bağlan" TLS taklidiyle değil, tarayıcı oturumuna devrederek (§4.3).
- [ ] C09 İndirme başına ayarlar ve aynalar: eşitlik denetimi, aynaya çerez gönderilmemesi, kötü aynayı düşürme, CLI'da `--mirror`.
- [ ] C10 Devam etme: yeniden deneme, sunucudaki dosyanın değiştiğini algılama, "mtime değişimini yok say" ayarı, süresi dolmuş bağlantıyı yenileme ve yeni bağlantıyı bekleme.
- [ ] C11 Hız sınırlayıcı: dosya başına, genel, indirme başına (hatırlanan), torrent ve web arasında paylaşım, "yalnızca bilgisayar başındayken", açılışta otomatik etkinleştirme; sınırlanan hız ilerleme penceresinde gösterilsin.
- [ ] C12 İndirme miktarı sınırı: "her N saatte en fazla X".

### D. Ağ, proxy ve DNS
- [ ] D01 Proxy: yok / sistem / PAC (adres veya dosya) / elle HTTP, HTTPS, SOCKS4, SOCKS5; "Sistemden al"; "Test" düğmesi.
- [ ] D02 Tarayıcının isteğindeki proxy'yi kullan (uzantıdan gelen indirmelerde; VPN uzantıları dahil). Firefox'ta açık onayla.
- [ ] D03 Ağ bağdaştırıcısına bağlama ve kill switch (bağdaştırıcı düşerse hiçbir bağlantı açılmasın); video ve galeri indirmeleri de bu kurala uysun.
- [ ] D04 DNS seçimi: sistem, DoH, DoT; uygulamanın kendi indirmeleri (yardımcı araçlar, güncellemeler) ve FTP dahil.
- [ ] D05 CA sertifikası olmayan Linux sistemlerinde açıklayıcı hata; sertifika hataları için yönlendirme.

### E. Kuyruklar ve zamanlayıcı
- [ ] E01 Ana kuyruk, Senkronizasyon kuyruğu (bitenler içinde kalır), kullanıcı kuyrukları; yerleşik ikisi silinemez.
- [ ] E02 Araç çubuğundan ve menüden kuyruk başlat/durdur; ok menüsünde tüm kuyruklar.
- [ ] E03 Zamanlama: uygulama açılışında başlat, belirli saatte (günlük, seçili günler veya bir kez), belirli saatte durdur, dosya başına yeniden deneme sayısı.
- [ ] E04 Bilgisayarı uykudan uyandırıp kuyruğu çalıştırma ve kuyruk sürerken uyanık tutma (Windows, macOS, Linux ayrı ayrı).
- [ ] E05 Kuyruk bitince: dosya aç, modem bağlantısını kes, uygulamadan çık, kapat / uyut / hazırda beklet (geri sayımlı).
- [ ] E06 Kuyruktaki dosyaların sırasını sürükleyerek değiştirme; aynı anda N dosya.

### F. Kategoriler ve kaydetme
- [ ] F01 Yerleşik kategoriler (Sıkıştırılmış, Belgeler, Müzik, Programlar, Video, Torrent, Genel vb.) ve kullanıcı kategorileri: ad, dosya türleri, siteler, klasör. Yerleşik kategoriler yeniden adlandırılabilir, türleri değiştirilebilir, silinebilir. Varsayılan tür listeleri geniş olsun: uygulama paketleri (APK, IPA, AppImage, DEB, RPM, MSIX, PKG, DMG), disk kalıpları, e-kitaplar, yapay zekâ modelleri ve veri setleri (GGUF, safetensors, ckpt, pt, onnx, parquet), 3D/CAD (GLB, STL vb.).
- [ ] F02 "Son seçilen klasör kategorinin klasörü olsun" ayarı; her şeyi Genel klasörüne kaydetme seçeneği.
- [ ] F03 Dosya oluşturma tarihini sunucunun bildirdiği tarihe ayarlama.
- [ ] F04 İnternetten gelme işareti (MOTW / karantina / xattr), varsayılan açık; Windows'ta "bölge bilgisini koruma" grup ilkesine uyulsun; torrent, video ve galeri dosyaları da işaretlensin.

### G. Bağlantı toplayıcı ve arşivler
- [ ] G01 Kaynaklar: sayfadaki tüm/seçili bağlantılar (uzantı), sayfanın resimleri, metin ve `.ef2` dosyaları, pano, yapıştırma, sayfa adresi.
- [ ] G02 Paketler: çok parçalı arşivler tek paket (`.partN.rar`, `.7z.001`), sayfa başına paket, "Çeşitli dosyalar", Click'n'Load paketleri, klasör başına paket.
- [ ] G03 Klasör indirme: `ftp://`, `ftps://`, `ftpes://` ve "Index of" sayfaları; derinlik 0–10 (varsayılan 3); tür filtresi.
- [ ] G04 Hugging Face model/veri seti/klasörü (dal, etiket, commit) ve GitHub release (`latest` dahil) tek paket; SHA-256 doğrulama; sabit commit; erişim kısıtlı modeller için HF token; hız sınırı aşımında bekleme.
- [ ] G05 Google Drive paylaşılan klasörleri: Docs/Sheets/Slides → docx/xlsx/pptx, Drawings → png; 50 öğe sınırının bildirilmesi; geçersiz karakterlerin düzeltilmesi.
- [ ] G06 Bağlantı denetimi: Çevrimiçi / Çevrimdışı (404, işareti kalkar) / Giriş gerekli / Meşgul; web sayfalarını gizleme.
- [ ] G07 Paket kutusu: ad, klasör (karışık türlerde kategori klasörleri), arşiv parolası (yalnızca bellekte), bitince aç, açtıktan sonra arşivleri çöpe at.
- [ ] G08 Başlat / Kuyruğa ekle / İptal; uzun listeler için büyütülebilir pencere.
- [ ] G09 Click'n'Load (port 9666): varsayılan kapalı; site başına İzin ver / Engelle / Şimdilik değil; gönderilen bağlantılar denetlenmez; yerel ve özel ağ adresleri atılır; site başına dakikada 10 gönderi, 500 bağlantı, 256 KB.
- [ ] G10 Arşivler (ZIP, TAR, tar.gz, tar.xz, tek gz/xz yerleşik; 7z ve RAR kurulu bir 7-Zip ile): bitince aç (bölünmüş arşivde son parçadan sonra), sonra çöpe at, 4 GB'a kadar bitince test et (ZIP/7z/RAR), hedef seçimi (gerekirse klasör / her zaman klasör / doğrudan), 7-Zip'i bul veya kullanıcı seçsin, yerinde açma (HatchZip benzeri, isteğe bağlı), parola listesi (tutan parola başa geçer), hasarlı ZIP girişlerini yeniden indirerek onarma.

### H. Site modülleri ve debrid
- [ ] H01 Google Drive dosyaları (virüs uyarısı sayfası, kota mesajı, tarayıcı oturumuyla özel dosyalar), MediaFire, Rapidgator, LuluStream, Gofile, archive.org.
- [ ] H02 Debrid hesapları: Real-Debrid, AllDebrid, Premiumize, TorBox, Mega-Debrid; tarayıcıda oturum açma veya API anahtarı; torrentleri servis üzerinden indirme; tek bağlantıyı doğrudan indirme seçeneği; hangi hesaptan geçtiği dosya bilgisi penceresinde görünsün; kodla oturum açmada yalnızca servisin kendi HTTPS sayfası açılsın; servis bakımdaysa (ör. Real-Debrid) bir saate kadar beklenip yeniden denensin.
- [ ] H03 Site girişleri (site başına, isteğe bağlı yol kapsamıyla kullanıcı adı/parola, HTTP ve FTP için; parolalar arayüzde gizli gösterilsin) ve hesap sırları sistem anahtarlığında (taşınabilir kipte kendi klasöründe, şifreli).

### I. Video ve ses
- [ ] I01 yt-dlp ile 1000+ site; Ctrl+N ile video sayfası algılama; "Sayfadan video indir" penceresi.
- [ ] I02 Kalite listesi: çözünürlük, kap, kodek, fps, HDR; tam veya tahmini (`~`) boyut; "En uyumlu (H.264 + AAC)"; yalnızca ses: özgün (WebM/M4A), MP3 (VBR, 320/256/192/128), Opus (yeniden kodlamasız), FLAC.
- [ ] I03 Ses dili seçimi; varsayılan dil ayarı; tek ses izi.
- [ ] I04 Küçük resmi ses dosyasına kapak olarak gömme.
- [ ] I05 Altyazılar: yükleyicinin dilleri, otomatik altyazılar, "hepsi", SRT'ye dönüştürme, videoya gömme (MP4/MKV), 20 sn sonra yeniden deneme; sayfadaki oynatıcının kendi altyazı dosyalarını yakalama (`.vtt`, `.srt`, `.ass`, `.ttml`).
- [ ] I06 Bölümler: gömme ve bölümlere ayırma (kayıpsız, anahtar kareden).
- [ ] I07 Bir kısmını indirme: hızlı kesim (anahtar kare) ve tam kesim (yeniden kodlama); tahmini boyut; dosya adında aralık; uzantıdan "buradan bir kısım indir".
- [ ] I08 Oynatma listeleri ve kanallar: listeleme ilerlemesi, durdur / kalanını listele, 50'şerli yükleme, tümünü/hiçbirini seç, özel/silinmiş videoları soluk göster, kalite kuralı (en iyi / en uyumlu / en fazla şu yükseklik / yalnızca ses), liste adında klasör, en fazla 20.000 video; listedeki tek video adresi yalnızca o videoyu indirsin.
- [ ] I09 Video akışları uygulamanın kendi motoruyla: çok bağlantı, HLS/DASH parçaları paralel, AES-128 çözme, hız sınırlarına uyma, kapatıp açınca devam, süresi dolan imzalı adresi yeniden alma, YouTube için ≤ 10 MB parçalar.
- [ ] I10 Canlı yayın kaydı: "Kaydediliyor…", "Durdur ve kaydet", MP4'e dönüştürme ve süre denetimi, olmazsa `.ts` olarak koruma, çok parçalı kayıtları birleştirme.
- [ ] I11 Yardımcı araçlar: yt-dlp, ffmpeg, gallery-dl, JS çalışma zamanı (Node.js/Deno/QuickJS/Bun algılama). İmza veya özet doğrulamalı kurulum, otomatik güncelleme (kullanımdayken değiştirmeme), önceki sürüme dönme, sistemdeki veya kullanıcının seçtiği kopyayı kullanma, kullanıcının yt-dlp yapılandırma dosyası.
- [ ] I12 Oturum gerektiren videolar: uzantının gönderdiği sayfa çerezleri; ya da seçilen tarayıcıdan ve profilden çerez okuma (Firefox, Chrome, Edge, Brave, Opera, Vivaldi, Chromium, Whale, Safari); 403'te çerezsiz yeniden deneme. Çerezler asla günlüğe yazılmasın.
- [ ] I13 Site reddinde güncel tarayıcı UA'larıyla yeniden sorgulama; işe yarayanı site başına hatırlama; UA listesinin günlük doğrulanması. **(fark)** Yalnızca UA metni değişir; TLS parmak izi taklidi yok.
- [ ] I14 Uzun başlıkları yol sınırına göre kısaltma; DRM'li içeriği "Korumalı" olarak gösterip indirmeyi denememe.

### J. Resim galerileri
- [ ] J01 gallery-dl ile: Wikimedia Commons, Flickr, DeviantArt, ArtStation, Imgur, Pixiv, Pinterest, Danbooru, Gelbooru, Tumblr, Bluesky.
- [ ] J02 "En fazla N dosya"; resimler uygulamanın motoruyla 4'er 4'er; "Sürdür" yalnızca yenilerini getirsin; durdurunca kaydedilenler kalsın; silince klasör korunsun.

### K. BitTorrent
- [ ] K01 Magnet ve `.torrent` ekleme; dosya seçimi (çalışan, durmuş veya bitmiş her torrentte sonradan da "Dosyalar…" penceresiyle); dış klasör oluşturmama seçeneği; yeniden adlandırma (ad ve uzantı ayrı); var olan dosyaları kullanma.
- [ ] K02 İlerleme sekmeleri: Dosyalar, Eşler, Tracker'lar, Parçalar haritası, Genel (info hash, oran, paylaşım süresi).
- [ ] K03 Komutlar: yeniden denetle, yeniden duyur, tracker ekle, sıralı indirme (ilk ve son parça önce), magnet bağlantısını kopyala.
- [ ] K04 RSS: içermeli / içermemeli (joker veya regex), bölüm aralıkları (`1x5-8`, `S01E05`), her bölümü bir kez alma, kural başına klasör, başlatmadan ekleme, besleme seçimi.
- [ ] K05 Ayarlar: bitince paylaşmaya devam, paylaşım sınırı (oran veya süre), genel gönderme sınırı (en az 16 KB/s), magnet ve `.torrent` ilişkilendirmesi, `.torrent` bağlantılarını normal dosya olarak kaydetme, uTP, genel tracker listesi, kendi tracker'ların.
- [ ] K06 Güvenlik: IP blocklist; gelen bağlantı, UPnP, uTP ve DHT ayrı ayrı kapatılabilsin; torrent motoru yalnızca gerektiğinde başlasın, torrent kalmayınca bir dakika sonra dursun (dışarıdan bağlantı bekleyen tek parça bu); yerel ağdaki veya kendi bilgisayarındaki tracker ve eşlere bağlanmasın (SSRF koruması), yerel eş keşfi ayrı bir ayarla; web'den alınan `.torrent` en fazla 10 MB okunsun; güvenli yazılamayan adlar içeren torrent reddedilsin; torrentler için SOCKS5 proxy; ağ bağdaştırıcısı kuralı; yerel ağ duyurusunu kapatabilme; istemci adı yalnızca ana sürümü göstersin.
- [ ] K07 `.torrent` oluşturma (CLI).
- [ ] K08 Dayanıklılık ve dosya güvenliği: torrent kendisine ait olmayan bir dosyanın üzerine asla yazmasın; silerken yalnızca kendi oluşturduklarını silsin; diskte tutulamayan adları (`/`, `\`, kontrol karakterleri) güvenli adlara çevirsin; çok dosyalı torrentlerde açık dosya bütçesini aşmasın; ağ geri gelince (Wi-Fi, uyku, VPN) saniyeler içinde devam etsin; çıkarken duraklatılmış torrentin bitmiş parçalarını kaydetsin.

### L. Tarayıcı entegrasyonu
- [ ] L01 Desteklenen tarayıcılar: Chrome, Edge, Brave (Origin dahil), Opera, Vivaldi, Chromium, Helium, Dia, Cra, Firefox 140+ (Zen, LibreWolf, Waterfox, Floorp), Safari 17+.
- [ ] L02 Yakalama koşulları: gelişmiş entegrasyon açık, tarayıcı seçili, dosya türü listede, site ve adres hariç listede değil (alt alan adları ve yönlendirme zinciri dahil), en küçük boyut sınırı; tarayıcı indirmeyi neden tuttuysa düğmede ve günlükte yazsın; ayar değişikliği bir dakika içinde uzantıya ulaşsın.
- [ ] L03 Devredilenler: referrer, tüm yönlendirme zincirinin çerezleri (bölümlenmiş çerezler dahil), UA, tarayıcının bildirdiği ad/boyut/tür; form POST'larının yeniden gönderilmesi; tarayıcının kendi kopyasının iptal edilip listesinden kaldırılması.
- [ ] L04 Tarayıcının açacağı dosyalar (PDF, ses, video, çerçeve içindekiler dahil) ayarla yakalansın; Google Drive yazdırma sekmesi ve kendi PDF görüntüleyicisi olan sayfalar hariç.
- [ ] L05 Araç çubuğu açılır paneli: bağlantı durumu ve "Nasıl düzeltilir"; **İndirmeler** (son indirmeler, aç, klasörde göster, duraklat/sürdür, dosyayı kopyala, paylaş, bağlantıyı kopyala, yeniden indir, listeden kaldır, dosyayı sil, bitenleri temizle, uygulama kapalıysa başlat), **Bu sayfa** (medya, resimler, "bu siteden asla alma"), **Ayarlar** (bu tarayıcıdan almayı duraklat, proxy paylaşımı, tam ekranda düğmeyi gizle, indirmeleri başka bir cihaza gönder, eşleşmiş sunucular).
- [ ] L06 "Bu sayfadaki medya": HLS/DASH akışları (uzantısız olanları ilk birkaç KB'den tanıma), kaliteler ve süre, video/ses dosyaları; DRM'li olanlar "Korumalı"; adsız dosyalara sayfa başlığından ad.
- [ ] L07 "Bu sayfadaki resimler": `srcset`/`<picture>` içinden en büyüğü, `data-src`, resme giden bağlantılar; en küçük genişlik/yükseklik ve tür filtreleri; bağlantı toplayıcıya gönderme.
- [ ] L08 Sağ tık: bağlantıyı / seçili bağlantıları / tüm bağlantıları indir (1 MB'lık parçalarla).
- [ ] L09 Video üzerindeki indirme düğmesi: kalite menüsü (tümü / video / yalnızca ses, kap türü, ses dili), durum renkleri (eklendi, gönderiyi aç, yanıt yok, bu sitede kapalı, korumalı), sürüklenip taşınabilme, boyut (%80/100/120/otomatik), joker karakterli site istisnaları (dışa/içe aktarılabilir), tam ekranda gizleme, klavye erişimi; düğme videonun yanında durur, üstünü kapatmaz ve sitenin renklerine uyar. **(fark)** Betik yalnızca izin verilen sitelerde çalışır (§10).
- [ ] L10 Alt (Mac'te Option) + tık ile yakalamayı atlatma.
- [ ] L11 Uygulama kapalıysa native host uygulamayı başlatsın (≈ 20 sn bekleme); ulaşamazsa indirme tarayıcıda kalsın.
- [ ] L12 "Tarayıcı entegrasyonunu test et" teşhis aracı ve tek tıkla onarım.
- [ ] L13 Linux'ta Snap ve Flatpak tarayıcı durumlarını açıklama; AppImage'da native host kopyası. **(fark)** Kurulum her açılışta sessizce değil, yalnızca kullanıcı onayıyla (§2 satır 18).

### M. Otomasyon
- [ ] M01 IDM uyumlu uygulama anahtarları: `/d`, `/p`, `/f`, `/a`, `/n`, `/s`, `/exit`, `/startup`; çalışabilirlik denetimi ve çıkış kodları (0, 10, 11, 12, 20).
- [ ] M02 Ayrı CLI: `get`, `resume`, `video-info`, `video-get`, `playlist-info`, `playlist-get`, `gallery-get`, `torrent-info`, `torrent-get`, `torrent-create`, `install-*`, `update-helpers`, `status`/`list`, `pause`, `start`, `remove`, `delete`, `add` (`--private` dahil), `start-queue`, `stop-queue`, `pair`, `devices`, `pair-with`, `send`, `unpair`, `api on|off`. Satır başına JSON olay çıktısı (`--json`); betikler için anlamlı çıkış kodları.
- [ ] M03 Yerel otomasyon API'si: indirme listesi (durum, boyut, hız, kategori, dosyanın diskte olup olmadığı), eylemler (duraklat, başlat, kaldır, sil), kuyruk başlat/durdur, ekleme (klasör, ad, sessiz, çerezler), API'yi açma/kapatma; eklenti paneli için son indirmeler ve sayılar; video sorgulama ve kalite/altyazı seçimi; bağlantı listesini parçalar halinde alma; cihaz eşleştirme ve gönderme; Google hesabı seçimi. Tümü yayımlanmış bir JSON Şeması ile.
- [ ] M04 aria2 JSON-RPC: `addUri`, `addTorrent`, pause/unpause/remove ailesi, `tell*`, `getFiles`/`getUris`/`getServers`/`getPeers`/`getGlobalStat`, seçenek okuma/değiştirme, `purge`/`removeDownloadResult`, `getVersion`, `getSessionInfo`, `saveSession`, `system.*`; seçenekler `dir`, `out`, `header`, `referer`, `user-agent`, `split`, `max-connection-per-server`, `*-proxy`, `max-download-limit`, `pause`, `select-file`, `checksum`, `gid`; varsayılan kapalı, gizli anahtar zorunlu, yalnızca yerel (isteğe bağlı LAN), web sayfalarına kapalı, komut çalıştıran seçenekler yok sayılır. **(fark)** `addMetalink` de desteklensin.
- [ ] M05 MCP: MDM'in 7 aracının yetenekleri (listele, ekle, duraklat, sürdür, kaldır, kuyruk başlat, kuyruk durdur; kuyruk ve kategori seçimi, gizli indirme). Araç adları §9'daki şemaya göre; genişletilmiş araçlar bunun üstüne eklenir.

### N. Uzaktan kontrol, sunucu ve cihazlar arası gönderim
- [ ] N01 Uzaktan kontrol: varsayılan kapalı, LAN ile sınırlı, dinleme adresi ve port (8463), QR kod ve kodla eşleştirme, eşleşmiş cihaz listesi (eşleşme ve son görülme zamanı; kaldırılınca bir sonraki istekten itibaren reddedilir; telefondan "Bu cihazı unut"), kendinden üretilmiş sertifikayla HTTPS ve parmak izi, web sayfalarına kapalı; telefon sayfasında ekleme (adres, magnet, `.torrent`), liste, kuyruklar.
- [ ] N02 Headless sunucu: Docker (`/config`, `/downloads`, `--user`), Unraid şablonu, Docker'sız çalıştırma; bayraklar ve ortam değişkenleri (`--data`, `--downloads`, `--port`, `--listen`, `--hosts`, `--categories`, `--aria2*`).
- [ ] N03 Cihaza gönder: LAN'da DNS-SD ile keşif (`_<ürün>._tcp`, her açılışta değişen kimlikle; yalnızca gönderme penceresi açıkken ve bir dakika sonrasına kadar), keşif yalnızca listeler, eşleşme kodu gerektirir; alıcının sürümü bir kaynağı kabul etmiyorsa (ör. mağaza sürümü) gönderen dosyayı kendisi indirip bitmiş dosyayı aktarır; bitmemiş indirme adres + istek bilgisiyle, bitmiş indirme dosya olarak (4 MB'lık parçalar, kaldığı yerden devam, SHA-256 doğrulama), torrent magnet olarak, video önce burada inip dosya olarak; açık protokol (`/api/about`, `/api/add`, `/api/file`).
- [ ] N04 Uzantıdan indirmeleri eşleşmiş bir sunucuya gönderme ve sunucunun listesini panelde görme.

### O. Görünüm, erişilebilirlik ve dil
- [ ] O01 Koyu kip (sisteme uy / her zaman koyu), arayüz boyutu %100–200 (Ctrl+ / Ctrl− / Ctrl+0), yazı tipi ve boyutu seçimi, metin çizim kipi, sistem animasyon ayarına uyma.
- [ ] O02 Tema sistemi: hazır temalar, kullanıcı tema dosyası (miras, tohum renkler, renk rolleri, boyutlar, kontrol biçimleri, ikon kipi, yüksek kontrast), Base16 ve pywal içe aktarma, tema paylaşma. **(fark)** Hazır temalar başka ürünlerin/işletim sistemlerinin görünümünü kopyalamaz; özgün setler.
- [ ] O03 Menülerde her komutun kısayolu yazsın; her metin kutusunda Kes / Kopyala / Yapıştır / Sil / Tümünü seç bağlam menüsü olsun. Tam klavye kullanımı (macOS'ta Ctrl yerine ⌘): ekle (Ctrl+N), panodan toplu ekle (Ctrl+B), bul (Ctrl+F, F3), aç (Enter), özellikler (Alt+Enter), taşı/yeniden adlandır (Ctrl+M, F2), bağlam menüsü (Shift+F10, Menü tuşu), listeden sil (Delete), dosyayla sil (Shift+Delete); seçim (Ctrl+A, Ctrl/Shift+tık, Shift+ok, Ctrl+ok, Ctrl+Space, Page Up/Down, Home/End); Tab ile araç çubuğu → kategori ağacı → liste; araç çubuğunda ok tuşları ve F4 / Alt+↓ ile düğme menüsü; F10 veya tek Alt ile menü; diyaloglarda Tab, Enter, Space, Esc, Alt+harf, Ctrl+Tab ile sekmeler, Delete ile liste öğesi silme.
- [ ] O04 Ekran okuyucular: Narrator, NVDA, VoiceOver, Orca, TalkBack; uzun listelerde görünür olmayan satırlara da ulaşılabilsin; pencerenin içeriği ilk okumada duyurulsun.
- [ ] O05 87+ dil, RTL, bölgesel tarih/saat biçimi (sistem veya özel; macOS'ta sistem bölgesi), sayıların arayüz diline göre gruplanması (`10.200`, `1,50 MB`), her yazı sistemindeki dosya adları için yazı tipi yedeği (Sinhala, Farsça vb.), çeviri katkı akışı.
- [ ] O06 Durum simgeleri, boş listelerde açıklama, açılır listelerde ikonlar, tarayıcı logoları.
- [ ] O07 Sesler: indirme tamamlandı, indirme başarısız, kuyruk başladı, kuyruk durdu/bitti; olay başına dosya seçimi ve kapatma.
- [ ] O08 Tam ekran uygulama, oyun veya sunum sürerken açılır pencereleri erteleme.

### P. Sistem, kurulum ve bakım
- [ ] P01 Oturum açılışında başlatma (gizli, tepside); tepsideyken kuyruklar, zamanlayıcı, sınırlar ve kill switch çalışmaya devam etsin, bellek kullanımı düşsün; pencereyi kapatınca arka planda sürme; simge durumunu tepsiye küçültme; macOS'ta Dock simgesini gizleme; tepsi/menü çubuğu simgesine tıklayınca indirme paneli; pencereyi göster/gizle genel kısayolu.
- [ ] P02 Silme onayı ayarı.
- [ ] P03 Ayarları dosyaya dışa/içe aktarma ve metin olarak kopyalama/yapıştırma (sırlar hariç).
- [ ] P04 Taşınabilir kip (veriler programın yanında, USB bellek senaryosu).
- [ ] P05 Paketler: Windows setup (kullanıcı/tüm makine), zip, taşınabilir zip, WinGet; x64, ARM64, x86. Linux `.deb`, `.rpm`, kendini güncelleyen AppImage, `tar.gz`, ARM. macOS DMG.
- [ ] P06 İmzalı güncelleme denetimi (her açılışta ve çalışırken günde bir, kapatılabilir); "Şimdi güncelle": yeni sürümü indir, doğrula, kur ve yeniden başlat; AppImage'da yalnızca değişen kısmı indirme; Linux'ta uygulamanın hangi paket yöneticisiyle kurulduğunu algılayıp ona yönlendirme.
- [ ] P07 Veri klasöründe dönen günlük dosyaları (gizli bilgi içermeden). Çökme ve donma raporları: ayrı izleyici süreç; çökme, panic ve 8 sn donma algılama; minidump; sembolleştirme; son günlük satırları; rapor içeriği gösterilir ve yalnızca onayla gönderilir.
- [ ] P08 Grafik kartı yoksa yazılımsal çizime düşme.
- [ ] P09 Sorun giderme rehberi kapsamı: hata, hasarlı, baştan başlama, yavaşlık, tarayıcı yakalamıyor, zamanlayıcı çalışmadı, magnet yavaş, bellek, bulanık metin, antivirüs uyarısı, sertifika hataları.
- [ ] P10 Tek pencerelik ilk açılış sihirbazı: dil, video yardımcı araçları (her biri ayrı onayla), tarayıcı uzantısı (bulunan her tarayıcı için).
- [ ] P11 Pencere durumunun geri yüklenmesi: konum, boyut, kategori paneli, sütunlar, sıralama.
- [ ] P12 Yardım menüsü: uygulama içi kullanım kılavuzu ve adım adım rehberler, klavye kısayolları sayfası (platform tuşlarıyla), sorun bildir (sistem bilgisi ve günlük ekleyerek), güncellemeleri denetle, Hakkında (sürüm, lisanslar, gizlilik politikası).

### Q. Mobil (M7)
- [ ] Q01 Android uygulaması: alt çubukta İndirmeler / Tarayıcı / Kuyruklar / Ayarlar; alt sayfa olarak ekleme akışı; seçim kipi; arama; silmede "Geri al" bildirimi; başarısız ve biten indirmeler için bildirimler; kuyruk zamanlaması için sistem alarmı izni; 401 veren dosyada oturum açıp yeniden deneme; TalkBack ile tam erişim; telefonun bölgesel tarih biçimi.
- [ ] Q02 Uygulama içi tarayıcı: sayfanın oynattığı HLS/DASH akışını "Video bulundu" diye önerme, kilit simgesinden bağlantı ve sertifika ayrıntıları, sekmeler, gizli sekmeler, reklam ve izleyici engelleme (liste güncelleme), arama motoru seçimi, ana sayfa, geçmiş ve çerez temizleme.
- [ ] Q03 Telefon ↔ bilgisayar eşleştirme ve gönderim (N03). Mağaza sürümünde mağaza politikasının yasakladığı kaynakların engellenmesi.

---

## 13. Eklenecek yeni özellikler (MDM'de olmayanlar)

Aşağıdakiler MDM'de **yok** (ya da yalnızca yol haritasında). Öncelikler: **P0** ilk genel sürümde şart, **P1** 1.x içinde, **P2** sonra. Her özelliğin kabul kriteri `docs/PARITY.md` yanında `docs/FEATURES.md` dosyasında testle bağlanacak.

### P0
1. **HTTP/2 ve HTTP/3 (QUIC):** sunucu başına protokol öğrenme, tek bağlantıda çoklu stream, ucuz iptal. *Kabul:* h2/h3 sunucuda h1'e göre ölçülmüş kazanç; fazla indirme ≤ %1.
2. **Fazla indirmesiz planlayıcı:** sınırlı range istekleri ve önceden belirlenen kesim noktası (MDM #2439'daki ~%15'e karşı). *Kabul:* `proptest` değişmezleri ve gecikmeli ağ senaryosunda ≤ %1.
3. **Metalink 4 ve RFC 6249:** `.meta4` içe aktarma, `Link`/`Digest` başlıklarından ayna ve özet keşfi, parça başına doğrulama. (MDM'de yalnızca planlı.)
4. **Güvenli silme ve geri alma (masaüstünde; MDM'de yalnızca Android'de var):** tüm silmeler çöpe, "Geri al" bildirimi, diskte olmayan kayıtları soluk gösterme.
5. **macOS yerelliği:** Developer ID + noter onayı + universal2, `NSMenu`, `UNUserNotificationCenter` eylemli bildirimler, `SMAppService`, `IOPMAssertion`, tam VoiceOver ağacı.
6. **Onaylı tarayıcı entegrasyonu:** hangi tarayıcıya ne yazıldığını gösteren sayfa, tek tıkla geri alma, en az ayrıcalıklı uzantı izinleri.
7. **Güvenli IPC:** named pipe (ACL) ve Unix soketi + eş kimlik doğrulaması; dosyada token yok.
8. **SQLite durum deposu (WAL):** çökme sonrası tutarlı liste, olay günlüğü, şema göçleri.
9. **Kaynak etiketleri:** üç platformda MOTW / `com.apple.quarantine` + `kMDItemWhereFroms` / `user.xdg.origin.url`.
10. **Hata açıklayıcı ve ağ teşhisi:** her hata kodu için insan diliyle neden ve tek tıkla düzeltme; "Neden indiremiyorum?" aracı (DNS, proxy, saat, sertifika, bağdaştırıcı, antivirüs, site reddi).

### P1
11. **Kural motoru ve "tamamlanınca" işlem hattı** (§6): koşullar, eylem zinciri, deneme kipi, eylem günlüğü.
12. **Antivirüs taraması:** Windows'ta AMSI, Linux/macOS'ta ClamAV veya kullanıcı tarayıcısı; sonuç listede rozet.
13. **Bildirim kanalları:** webhook, ntfy, Telegram, Discord, SMTP; kural başına.
14. **Öncelik sınıfları ve adil paylaşım:** Yüksek / Normal / Arka plan, DRR; saat aralığına göre hız profilleri.
15. **Ölçülü bağlantı farkındalığı:** `NWPathMonitor` (`isExpensive`, `isConstrained`), Windows `NetworkCostType`, NetworkManager metered; politika: duraklat, sınırla, yalnızca küçük dosyalar, yardımcı güncellemelerini atla.
16. **Yeni protokoller:** SFTP, WebDAV, S3 uyumlu (SigV4, presigned), SMB (isteğe bağlı).
17. **BitTorrent v2 ve hybrid (BEP 52), webseed (BEP 19), NAT-PMP/PCP.**
18. **İçerik özetiyle kopya tespiti:** aynı SHA-256'ya sahip dosya varsa uyar; bağlantı ile kopya ayrımı.
19. **Yan dosyadan otomatik özet bulma:** `SHA256SUMS`, `.sha256`, `.asc`/`.sig`/minisign imzalarını bulup doğrulama.
20. **İstatistik paneli:** gün/hafta/ay toplamları, ortalama hız, sunucu sıralaması, başarı oranı, kategori dağılımı.
21. **İndirme başına olay zaman çizelgesi:** yönlendirmeler, yeniden denemeler, protokol değişimi, ayna değişimi, hata ve düzeltme.
22. **Komut paleti** (`⌘K` / `Ctrl+K`): her eylem ve ayar aranabilir.
23. **HLS/DASH indirilirken önizleme** ve **yalnızca altyazı indirme**.
24. **macOS ekosistemi:** Quick Look, Finder etiketleri, Paylaş uzantısı (başka uygulamadan bağlantı alma), Services menüsü, Shortcuts / App Intents.
25. **Windows ekosistemi:** jump list, toast eylemleri, PowerShell modülü, MSIX.
26. **Linux ekosistemi:** Flatpak (Flathub), XDG portalları, D-Bus arayüzü, Wayland yerel.
27. **Zengin MCP ve REST:** §9'daki araçlar (`get_stats`, `explain_failure`, `dry_run_rule` vb.), OpenAPI 3.1, WebSocket olay akışı, kapsamlı token'lar.
28. **Tedarik zinciri şeffaflığı:** gömülü SBOM, SLSA provenance, tekrarlanabilir derleme, imzalı eklenti ve yardımcı araç zinciri.

### P2
29. **WASM eklenti sistemi** (§7): site çözücüler (IPFS gibi ek protokoller de eklenti olarak), işlem hattı adımları, bildirim kanalları, içe aktarıcılar; imzalı katalog.
30. **Başka yöneticilerden içe aktarma:** aria2 oturumu, JDownloader listesi, Motrix, tarayıcı indirme geçmişi.
31. **Torrent akış sunucusu:** sıralı indirilen dosyayı yerel HTTP üzerinden VLC/mpv'ye verme.
32. **Ayarların şifreli eşitlenmesi** (cihazlar arası, uçtan uca şifreli, isteğe bağlı).
33. **iOS uygulaması** (UniFFI + SwiftUI) ve Android'in aynı çekirdekle yeniden yazımı.
34. **Sunucu haritası görselleştirmesi** (isteğe bağlı, tembel yüklenen 3D).
35. **Topluluk çevirisi:** Weblate entegrasyonu, makine çevirisinin insan gözden geçirmesiyle işaretlenmesi.
36. **Açık benchmark paketi:** aria2c, curl ve diğer yöneticilerle karşılaştırma, ham veriler ve CI'da gerileme alarmı.

---

## 14. Kilometre taşları ve kabul kriterleri

| Taş | Kapsam | Kabul kriteri |
|---|---|---|
| **M0** | Mimari belgeleri, depo iskeleti, CI matrisi, imzalama altyapısı (macOS noter onayı dahil), `docs/PARITY.md` ve `docs/FEATURES.md` | Boş uygulama her 3 platformda imzalı derleniyor; macOS'ta `spctl` testinden geçiyor; §12'nin tüm maddeleri PARITY.md'de `yok` olarak listelenmiş |
| **M1** | Çekirdek motor: h1/h2, planner, depolama, devam etme, SQLite durum deposu, CLI | Fault matrisi %100 yeşil; fazla indirme ≤ %1; aria2c ile eşit veya daha hızlı; eşdeğerlik C'nin motor tarafı (C06–C12), D, M01 ve M02'nin dosya komutları tam; yeni özellik 1, 2, 8, 9 |
| **M2** | Masaüstü UI (Tauri + React), kuyruk, zamanlayıcı, bildirimler, menü çubuğu / tepsi | Performans bütçeleri (§8) ölçülerek karşılanıyor; VoiceOver ve NVDA ile tam gezinme; eşdeğerlik A, B, E, F, O (O05 hariç), P ve C'nin pencereleri (C01–C05) tam; yeni özellik 4, 5, 10 |
| **M3** | Tarayıcı uzantıları (Chromium, Firefox, imzalı Safari), güvenli IPC | En az ayrıcalıklı izinler; Playwright testleri yeşil; Safari uzantısı imzalı ve geliştirici modu olmadan yükleniyor; eşdeğerlik L tam; yeni özellik 6, 7 |
| **M4** | HTTP/3, Metalink, SFTP, WebDAV, S3, BitTorrent v1/v2/hybrid + webseed, bağlantı toplayıcı, arşivler, site modülleri, debrid | Her protokol için test sunucusu senaryoları yeşil; eşdeğerlik G, H, K tam; yeni özellik 3, 16, 17, 18, 19 |
| **M5** | Kural motoru, işlem hattı, WASM eklentileri, REST, MCP ve aria2 RPC | Örnek kurallar ve 3 örnek eklenti çalışıyor; MCP araçları belgelenmiş ve test edilmiş; eşdeğerlik M tam; yeni özellik 11–15, 21, 22, 27, 29 |
| **M6** | Medya (yt-dlp/ffmpeg, HLS önizleme), galeriler, istatistikler, uzaktan erişim, Docker, i18n, platform ekosistemleri | 10 dil gözden geçirilmiş; Docker imajı yayımlanmış; benchmark raporu hazır; eşdeğerlik I, J, N, O05 tam; yeni özellik 20, 23–26, 28, 36 |
| **M7** (isteğe bağlı) | Android ve iOS (UniFFI) | Arka planda indirme ve bildirimler çalışıyor; mağaza politikalarına uyumlu; eşdeğerlik Q tam; yeni özellik 30–35 |

---

## 15. Teslim biçimi

Her kilometre taşının sonunda şunları ver:
1. Değişiklik özeti ve mimari kararlar (ADR'ler, `docs/adr/` altında).
2. Güncellenmiş `docs/PARITY.md` ve `docs/FEATURES.md` (hangi maddeler kapandı, hangi testle).
3. Test çıktıları ve benchmark sonuçları (ham veri dahil).
4. Bilinen sınırlamalar ve bir sonraki taşa devreden işler.
5. Her platform için kurulum ve doğrulama adımları (macOS: `spctl`, `codesign -dv`, `stapler validate`; Windows: `signtool verify`).

Kodlamaya başlamadan önce yalnızca §0'daki 1. kuralda sayılan dört belgeyi üret ve onayımı bekle.

---

## Ek A. Referans ürün analizi: Mister Download Manager

> Bu ek kanıt içindir; uygulanacak gereksinimler §0–§15'tedir. Kanıt etiketleri: **[G]** gözlendi, **[Ç]** çıkarım, **[B]** bilinmiyor.

**Hedef:** https://github.com/anefzaoui/misterdownloadmanager
**İnceleme tarihi:** 2026-12-05
**İncelenen sürümler:** `main` (çalışma sürümü `0.6.0-pre.1`, son commit `f818b78`) ve yayımlanmış `v0.5.2` (2026-11-09) Windows x64 ikilileri
**Araçlar:** REA 6.5 (MCP), Ghidra 12.1.4 (REA'nın headless sağlayıcısı), `strings`, `git`, `gh`

> **Kanıt düzeyleri:** **[G]** = ikilide veya kaynakta doğrudan görüldü · **[Ç]** = görülenden çıkarım · **[B]** = bilinmiyor / doğrulanmadı.
> Windows ikilileri yalnızca statik olarak incelendi. macOS uygulaması kullanıcı onayıyla, yalıtılmış bir veri klasörüyle bir kez çalıştırıldı (bkz. A2B, "Çalışma anı gözlemi"). Yardım belgelerinden çıkarılan özellik envanteri ayrı tutuldu.

---

### A1. Kimlik ve bağlam

| Alan | Değer |
|---|---|
| Lisans | GPL-3.0-or-later **[G]** |
| Dil / sürüm | Rust edition 2024, `rust-version = 1.98` **[G]** |
| Yaş | Depo 2026-10-29'da açılmış; ~5 haftalık. 21.4k yıldız, 1.8k fork **[G]** |
| Boyut | ~361.000 satır Rust, 20 crate + Android (Kotlin ~4.8k satır) + MV3 tarayıcı eklentisi **[G]** |
| UI | egui 0.37 / eframe (glow veya wgpu: D3D12/Vulkan/Metal), yazarın fork'ları **[G]** |
| Konumlandırma | "IDM'in penceresi ama daha hızlı ve ücretsiz"; IDM'in arayüz düzenini bilerek taklit ediyor **[G]** |

#### En büyük dosyalar (mimari borç göstergesi)
`app/src/app.rs` **24.485 satır**, `win32.rs` 11.784, `winui.rs` 10.732, `dialogs.rs` 9.483, `engine/download.rs` 8.732, `options.rs` 8.594, `unix.rs` 7.482. **[G]**
`app` crate'i tek başına 203.748 satır, yani kodun %56'sı. **[G]**

---

### A2. Yayımlanmış ikililerin analizi (v0.5.2, Windows x64)

#### A2.1 Bütünlük
| Dosya | Boyut | SHA-256 |
|---|---|---|
| `MisterDownloadManager-0.5.2-x64.zip` | — | `703c1676…0b9f63`: yayımlanan `SHA256SUMS.txt` ile **eşleşiyor** **[G]** |
| `misterdownloadmanager.exe` | 40.224.256 B | `712d7337…90630b` |
| `misterdownloadmanager-nmhost.exe` | 535.552 B | `9fdc5da5…f5ba49` |
| `misterdownloadmanager-mcp.exe` | 2.017.792 B | — |
| `misterdownloadmanager-cli.exe` | 235.520 B | — (asıl CLI ana exe'nin içinde, bu yalnızca başlatıcı) **[G]** |

#### A2.2 REA: Rust meta verisi (`inspect_rust_binary`, Evidence `ev_1bca1ad7…`)
- **`.dep-v0` (cargo-auditable) bölümü yok** **[G]**: ikiliye gömülü bir bağımlılık listesi (SBOM) yok. Bir güvenlik açığı çıktığında, sevk edilen exe'de hangi crate sürümünün olduğu ikiliden doğrulanamaz.
- rustc commit'i `58cf8f9c…` olarak **çıkarıldı** **[Ç]** (`/rustc/<hash>/` yolundan).

#### A2.3 REA: PE kaynakları (`inspect_pe_resources`, Evidence `ev_65f4a343…`)
- Yalnızca 10 kaynak var: 8 ikon (16, 20, 24, 32, 48, 64, 128 ve 256 px), 1 ikon grubu (RT_GROUP_ICON) ve 1 RT_VERSION. **[G]**
- **Gömülü RT_MANIFEST (tip 24) yok.** **[G]**
  - **[Ç]** DPI farkındalığı kodla ayarlanıyor (`Win32_UI_HiDpi` özelliği açık).
  - **[Ç]** `longPathAware` manifestle bildirilmemiş. Açık **#1102** ("dosya adı çok uzun, indirme %0'da başarısız") bu çıkarımla tutarlı. Kesin sonuç için çalışma anında test gerekir. **[B]**

#### A2.4 Ghidra (REA headless): `nmhost.exe`, tarayıcı köprüsü
Evidence `ev_0b57ab81…`
- 1.497 fonksiyon, 582 tanımlı string; `.text` 404 KB, `.rdata` 100 KB. PDB ayrı dağıtılıyor (`symbols-windows-x64.zip`), ikili sembolsüz. **[G]**
- Kayıt defteri yolları: Chrome, Chromium, Edge, Brave ve Mozilla için `NativeMessagingHosts`, HKCU ve HKLM altında. **[G]**
- Eklenti kimlikleri ikilide birer kez geçiyor ve `v0.5.2` etiketindeki `crates/ipc/src/extension.rs` ile **birebir aynı** **[G]**: `oogbclbb…` (paketlenmemiş), `ejoleppd…` (Chrome Web Store), `integration@misterdownloadmanager.com` (Firefox).
- `chrome-extension://` literali `.rdata` içinde `0x140066e70` adresinde bulundu, ancak Ghidra **xref üretmedi** **[G]**. Rust literalleri birleştirilmiş bloklardan taban+ofset ile okunduğu için bu beklenen bir durum. REA de bunu sınırlama olarak raporluyor. Köken denetimi kaynakta (`nmhost/src/main.rs:1545`, `our_caller`) doğrulandı. İkilide bu denetimin kontrol akışı izlenmedi. **[B]**

#### A2.5 Ana exe'deki ağ uç noktaları (`strings` envanteri)
- **Güncelleme:** `api.github.com` (MDM sürümleri, `yt-dlp/yt-dlp`, `BtbN/FFmpeg-Builds`), `codeberg.org` (gallery-dl). **[G]**
- **Debrid:** `api.real-debrid.com`, `api.alldebrid.com`, `premiumize.me`. **[G]**
- **DoH:** Google, Cloudflare, Quad9, NextDNS, AdGuard. **[G]**
- **Telemetri:** "analytics" eşleşmeleri Brotli'nin statik sözlüğünden geliyor; telemetri, analitik veya Sentry uç noktası **görülmedi** **[G]**. Bu yalnızca statik bir gözlem; ağ trafiği yakalanmadı. **[B]**
- **Güncelleme doğrulaması:** MDM'in `SHA256SUMS.txt` ve `.sig` dosyaları ile yt-dlp'nin `SHA2-256SUMS.sig` dosyası OpenPGP ile denetleniyor (`tools/src/update.rs`, `openpgp.rs`). **[G]**

#### A2.6 REA: tarayıcı eklentisi (`analyze_javascript_application`, Evidence `ev_525ad8ae…`)
- 57 ilgili dosya, 4 JS dosyası ayrıştırıldı, 19.494 AST düğümü, 5 gönderen doğrulama gözlemi. **[G]**
- MV3 izinleri: `downloads, contextMenus, nativeMessaging, cookies, storage, webRequest, scripting, declarativeNetRequestWithHostAccess, proxy` ve `host_permissions: <all_urls>`. **[G]**
- İçerik betikleri: `video.js` ve `page.js`, **tüm çerçevelerde**, `document_start` anında çalışıyor. **[G]**
- Yakalama yöntemi: `downloads.onDeterminingFilename` ve `onCreated`, ayrıca `webRequest.onSendHeaders/onHeadersReceived/onResponseStarted` (çerez, referer ve başlık toplama). **[G]**
- **[Ç]** İzin yüzeyi çok geniş (`cookies` + `<all_urls>` + `proxy` + her çerçevede betik). Kullanıcı güveni ve mağaza incelemesi açısından risk taşıyor.

---

### A2B. macOS sürümünün analizi (v0.5.2, Apple Silicon, bu Mac'e indirildi)

İndirilen dosya: `mdm-analiz/indirilen-macos/MisterDownloadManager-0.5.2-macos-arm64-experimental.dmg`. SHA-256 değeri `0217160b…1aeea6`, yayımlanan `SHA256SUMS.txt` ile **eşleşiyor** **[G]**.
DMG salt-okunur bağlandı ve `.app` aynı klasördeki `app/` altına kopyalandı. Uygulama `/Applications`'a **kurulmadı**; statik incelemeden sonra bu kopyadan bir kez çalıştırıldı (aşağıda).

#### Paket yapısı (REA `inspect_artifact`, Evidence `ev_a40fb4fd…`; 139 dosya, 119 dizin, bütünlük çelişkisi yok) **[G]**
| Dosya | Boyut |
|---|---|
| `Contents/MacOS/misterdownloadmanager` | 30,9 MB (Windows exe'sinden ~9 MB küçük) |
| `misterdownloadmanager-mcp` / `-cli` / `-nmhost` | 1,77 MB / 337 KB / 569 KB |
| `PlugIns/Mister Download Manager.appex` | Safari Web Extension (Swift, 108 KB) + kendi `nmhost` kopyası |
| `Resources/` | `extension-chromium/`, `mdm-firefox.xpi`, `AppIcon.icns` |

#### İmza, Gatekeeper, noter onayı **[G]**
- `codesign`: **`Signature=adhoc`, `TeamIdentifier=not set`**, `flags=0x2(adhoc)`. **Hardened runtime yok.**
- `spctl -a -t exec`: **`rejected`** (Gatekeeper reddediyor). `stapler validate`: **noter bileti yok**.
- Derleme betiği (`tools/installer/build-macos.sh`) Developer ID, hardened runtime ve `notarytool` adımlarını destekliyor, ancak bu adımlar yalnızca `MDM_NOTARY_PROFILE` tanımlıysa çalışıyor. Sürümde tanımlı değilmiş. **[G]/[Ç]**
- Safari `.appex`: ad-hoc imzalı; `app-sandbox`, `network.client` ve `temporary-exception.files.home-relative-path.read-write` yetkilerine sahip. **[G]** **[Ç]** Ad-hoc imzalı bir Safari uzantısı, Safari'de "imzasız uzantılara izin ver" (geliştirici modu) açılmadan yüklenmez. `temporary-exception` yetkisi Mac App Store incelemesinden geçmez.

#### Info.plist (REA/plutil) **[G]**
- `CFBundleIdentifier = io.github.anefzaoui.misterdownloadmanager`, `LSMinimumSystemVersion = 11.0`, `NSHighResolutionCapable = true`. Toplam yalnızca 10 anahtar var.
- **`CFBundleURLTypes` (magnet:) ve `CFBundleDocumentTypes` (.torrent) yok.** Kod ise `LSSetDefaultHandlerForURLScheme("magnet")` çağırıyor (`unix.rs:3740`). **[Ç]** Launch Services bildirilmemiş bir şemayı kabul etmez. Dolayısıyla 0.5.2'de "magnet bağlantılarını MDM açsın" düğmesi macOS'ta büyük olasılıkla etkisiz. Bu eksik, `main` dalında commit `196ed46` ile eklenmiş (`git show v0.5.2:…build-macos.sh`'de yok). **[G]**

#### Mach-O (REA `inspect_macho`, Evidence `ev_16147ab3…`) **[G]**
- **Yalnızca arm64** (thin). Intel için ayrı bir DMG var, universal binary yok (bilinçli tercih: boyut, #25).
- `minos 11.0`, `sdk 26.5`, `ld 1267`. 33 load command, 17 dylib bağımlılığı.
- Bağlı framework'ler: AppKit, Foundation, CoreFoundation, CoreGraphics, CoreVideo, QuartzCore, **Metal**, **OpenGL** (10.14'ten beri kullanımdan kaldırılmış), **Carbon** (eski API), ApplicationServices, CoreServices, Security, SystemConfiguration, ColorSync, libiconv, libobjc.
- **Bağlı olmayanlar:** `UserNotifications` (bildirim merkezi), `ServiceManagement` (`SMAppService` ile oturum açma öğesi), `IOKit` (`IOPMAssertion` ile uykuyu engelleme), `Network.framework`.
  - **[G]** Kaynakta karşılıkları: uykuyu engellemek için `caffeinate` alt süreci başlatılıyor; açılışta başlatma `~/Library/LaunchAgents/…plist` yazılarak yapılıyor; Dock rozeti için `NSDockTile` kullanılıyor. Yerel kullanıcı bildirimi (`UNUserNotificationCenter`) **yok**.
- **[Ç]** Varsayılan çizici macOS'ta hâlâ OpenGL (ARCHITECTURE.md: "Metal, gerçek kartlarda denenene kadar seçenek"). Bu durum, geleceği belirsiz kullanımdan kaldırılmış bir API'ye bağımlılık yaratıyor.

#### Çalışma anı gözlemi (bu Mac'te, Apple M4, macOS 27.2.1, kullanıcı onayıyla)
Uygulama `MDM_DATA_DIR` ile yalıtılmış bir veri klasörüyle doğrudan başlatıldı. Önce ve sonra ev dizininin anlık görüntüsü alındı. Bu bölümdeki her şey **[G]** (gözlendi).

**Süreçler ve açılış**
- Ana süreç ve ayrı bir çökme izleyici (`--crash-monitor`, TMPDIR'de bir Unix soketi) başladı.
- Çizim **OpenGL** ile yapıldı ("Apple M4, 4.1 Metal" çeviri katmanı üzerinden). İlk kare 767 ms'de çizildi.
- Arayüz sistem dilini (Türkçe) kendiliğinden tanıdı ve ilk açılışta "Dil seçin" penceresini gösterdi.

**Kaynak kullanımı (boşta, ~20 s örnekleme)**
- CPU %0,3–1,0; 21–22 thread.
- Bellek: **~345 MB RSS** (fiziksel ayak izi ~359 MB). Bir indirme yöneticisi için yüksek.

**Ağ ve IPC**
- Açılışta ve boşta **dışarı hiç bağlantı açılmadı**; tek dinleyen port `127.0.0.1:<rastgele>`.
- `ipc.json` ve `downloads.json` `0600` izinli. Ancak `downloads.json.bak`, `downloads.json.1.bak` ve günlük dosyaları `0644`; yani yedekler ana dosyadan daha gevşek izinli.
- Yanlış veya boş token ile gönderilen IPC komutu `denied` yanıtı aldı.

**Ev dizinine yazılanlar** (veri klasörü yalıtılmış olmasına rağmen, sorulmadan)
1. 5 tarayıcının `NativeMessagingHosts` klasörüne `com.misterdownloadmanager.host.json` yazıldı: Chrome, Chromium, Edge, Vivaldi, Opera. Brave'in klasörü olduğu halde Brave'e yazılmadı.
2. **`Google/Chrome/External Extensions/ejoleppd….json`** yazıldı. Bu dosya Chrome'un bir sonraki açılışta eklentiyi kurmayı teklif etmesini sağlar.
3. `~/Library/Preferences/io.github.anefzaoui.misterdownloadmanager.plist` oluşturuldu.
4. Launch Services uygulamayı ve Safari uzantısını kaydetti; macOS da uzantı için `~/Library/Containers/…safari` ve `~/Library/Application Scripts/…safari` klasörlerini oluşturdu.
5. Keychain'de kalıcı öğe kalmadı.

**Arayüz ve erişilebilirlik**
- Menüler **pencerenin içinde, Windows tarzında** (Görevler, Dosya, İndirilenler, Görünüm, Yardım).
- macOS menü çubuğunda yalnızca winit'in varsayılan uygulama menüsü var. Bu menü **İngilizce** ve görünen ad yerine yürütülebilir dosya adını kullanıyor ("Quit misterdownloadmanager"). Düzen (Edit) menüsü yok.
- Erişilebilirlik ağacında yalnızca 11 öğe var: pencere içi menüler, kategori ağacı ve bir bağlantı. **Araç çubuğu düğmeleri (URL Ekle, Devam Et, Sil…) ve liste başlıkları ağaçta yok**, yani VoiceOver bunlara ulaşamaz.

**Fazladan indirme ölçümü**
Yerel, range destekli ve bağlantı başına hız sınırlı bir test sunucusuyla, 256 MiB'lık bir dosya CLI ile `-c 8` kullanılarak indirildi.

| Senaryo (bağlantı başına MB/s) | Süre | Açılan bağlantı | İstek | Fazladan indirme |
|---|---|---|---|---|
| 2 / 4 / 8 / 16 | 5,04 s | 22 | 46 | 1,29 MB (%0,48) |
| 200 × 4 | 0,54 s | 21 | 32 | 1,32 MB (%0,52) |
| 300 × 3 + 15 | 0,54 s | 14 | 39 | 0,82 MB (%0,32) |
| 60 × 7 + 5 | 1,04 s | 20 | 37 | 1,27 MB (%0,50) |

- Dört senaryonun hepsinde SHA-256 kaynakla eşleşti.
- **#2439'daki ~%15 loopback'te tekrarlanmadı.** **[Ç]** Kesim anında yolda olan veri bant genişliği × gecikme çarpımıyla büyüdüğü için, sorun yüksek gecikmeli gerçek internet hatlarında ortaya çıkıyor olabilir. Bunu doğrulamak için gecikme eklenmiş bir ağda ölçüm gerekir. **[B]**
- Ölçüm sunucu tarafında yapıldı ve sokete yazılan baytları sayıyor. Kernel tamponunda kalan veri de bu sayıya dahil, dolayısıyla değerler bir üst sınır.
- "Açılan bağlantı" sütunu, indirme boyunca toplamda açılan bağlantı sayısını gösteriyor. Yavaş bağlantılar kapatılıp yeniden açıldığı için 8'i aşıyor. Aynı anda açık bağlantı sayısı ölçülmedi.

**Temizlik:** Kapanış düzgün oldu (çıkış kodu 0). Yukarıdaki 1–3 numaralı dosyalar silindi. Launch Services ve pluginkit kayıtları kaldırıldı. Sandbox klasörleri Çöp Sepeti'ne taşındı. Son anlık görüntü, ev dizininin başlangıç durumuna döndüğünü gösteriyor.

#### macOS'a özgü sonuç
macOS sürümü işlevsel olarak Windows ile aynı Rust çekirdeğini taşıyor. Ancak **dağıtım ve sistem entegrasyonu "deneysel" seviyede**: imza, noter onayı ve hardened runtime yok; URL ve belge tipleri eksik; yerel bildirim, `SMAppService`, `IOPMAssertion` ve menü çubuğu öğesi yok; OpenGL varsayılan; universal binary yok; README'ye göre geliştirici kendi Mac'inde hiç denememiş.

---

### A3. Kaynak koddan mimari

```
eklenti ─nativeMessaging─► nmhost ─TCP 127.0.0.1 + token (ipc.json)─► app (egui)
                                                                     │
  aria2 JSON-RPC (HTTP/WS) ─┐                                        ├─ engine (HTTP/1.1, FTP/S)
  Uzaktan kontrol (HTTPS, PAKE eşleşme) ─┼─► ipc::Command ───────────┤─ torrent (librqbit)
  MCP (stdio, 7 araç) ──────┘                                        ├─ tools (yt-dlp, ffmpeg, deno, gallery-dl)
  Click'n'Load :9666 ───────┘                                        ├─ debrid (5 servis), extract (zip/7z/rar)
                                                                     └─ geo (DB-IP Lite, yerel)
```

#### A3.1 İndirme motoru (`crates/engine`, 30.683 satır)
- **Yalnızca HTTP/1.1, bilinçli bir tasarım kararı**: her worker gerçek bir TCP bağlantısı (`Cargo.toml` yorumu, `notes/ENGINE.md §4`). **[G]**
- **Planner** (`planner.rs`, saf fonksiyon, rastgele simülasyonla test ediliyor) **[G]**:
  - Başlangıçta ilk bağlantılara eşit parçalar dağıtılır.
  - Bir bağlantı boşaldığında sırayla: önce atanmamış bir parçayı alır; yoksa henüz bayt almamış bir komşuyu `2×TTFB` (en az 20 ms) sonra devralır (preempt); o da yoksa **en büyük kalan parçayı ikiye böler**.
  - Stall tespiti: bağlantı, o ana kadarki en uzun sessizliğinin 4 katı kadar susarsa (en az 2 s) takılmış sayılır.
  - `ALIGN = 4096`. Sıralı mod (önizleme) parçaları 4–64 MiB arasında ve yaklaşık 4 s hızında.
- Sınırlar: `MAX_CONNECTIONS = 32` (kilidi açıldığında 128). **[G]**
- Yazma: 256 KiB'lık partiler, en fazla 4 MiB'lık yazma, en fazla 256 MiB RAM tamponu, her 1 s flush, 1–64 MiB veya 30 s'de bir sync. **[G]**
- `.mdm.part` dosyası sparse açılıyor; durum `craft-atomic` ile atomik yazılıyor; devam ederken `If-Range` ve **örtüşme denetimi** (birkaç baytı yeniden çekip karşılaştırma) yapılıyor. **[G]**
- `HostLimits`: sunucu başına kabul edilen bağlantı sayısını öğreniyor, 10 dakikada sönümleniyor. **[G]**
- Diğer: FTP/FTPS (`REST`+`RETR`, oturum havuzu), PAC, özel DNS (DoT/DoH), ağ adaptörüne bağlama ve kill-switch, cookie jar, el ile girilen aynalar, "uzak ZIP" (yalnızca seçilen dosyaları çekme), Hugging Face ve GitHub release listeleme (SHA-256 ile), site modülleri (Google Drive, MediaFire, Rapidgator, LuluStream, Gofile, archive.org). **[G]**
- Bot korumasına karşı: `wreq` + BoringSSL ile "tarayıcı gibi bağlanma" (Chrome 149 TLS/HTTP2 parmak izi) **yalnızca yedek yol** olarak kullanılıyor. **[G]**

#### A3.2 Diğer alt sistemler
- **Torrent:** librqbit; magnet, RSS, paylaşım sınırları, blocklist, UPnP, genel tracker listesi. **BitTorrent v2 (BEP 52) ve webseed (BEP 19) izi yok.** **[G]**
- **Video:** yt-dlp, ffmpeg, bir JS çalışma zamanı (YouTube için; `main` dalında Deno yerine Node.js) ve gallery-dl ayrı süreç olarak çalışıyor; seçilen adaptöre bağlanmak için yerel relay proxy kullanılıyor. HLS bu araçlar üzerinden destekleniyor. **[G]**
- **Otomasyon:** IDM uyumlu komut satırı, `--cli`, aria2 JSON-RPC uyumluluğu, MCP. MCP yalnızca 7 araç sunuyor: `list_downloads`, `add_download`, `pause_downloads`, `resume_downloads`, `remove_downloads`, `start_queue`, `stop_queue`. **[G]**
- **Uzaktan:** HTTPS + PAKE ile eşleşme, cihaz token'ları, ağda keşif, "Send to device", headless/Docker/Unraid. **[G]**
- **Kuyruk/zamanlayıcı:** bilgisayarı uyandırma; bitince kapat/uyku/hazırda beklet; "bitince şu dosyayı aç" (yalnızca kuyruk düzeyinde). **[G]**
- **Diğer:** çökme raporlayıcı (ayrı izleyici süreç, minidump), tema motoru (TOML/JSON, OKLab türetme, WCAG kontrastı), 87 dil (çoğu makine çevirisi), Android uygulaması (gelişiyor). **[G]**

---

### A4. Zayıf yönler ve eksikler

#### A4.1 Mimari ve kararlılık
1. **Tanrı nesnesi:** `app.rs` 24k satır; UI durumu ile iş mantığı iç içe. **[G]**
2. **UI iş parçacığında disk erişimi:** donma raporları #2243, #2282, #2484, #2537 ve #743 (yavaş sürücüde ana pencere bekliyor; ROADMAP bunu açıkça yazıyor). **[G]**
3. **Boşta yüksek CPU:** #2553 ve #476 (GPU olmayan makinede WARP ile ~%90). Immediate-mode UI'nin sürekli yeniden çizimi olası bir sebep. **[Ç]**
4. **Fazladan bayt:** #2439, bölünen istekler kesim noktasını aşıyor ve hızlı hatlarda ~%15 israf oluşuyor. HTTP/1.1'de bir range isteği kısaltılamaz; kesmek için bağlantıyı kapatmak gerekir. **[G]/[Ç]**
5. **Uzun yol:** manifest yok, #1102 açık. **[Ç]**

#### A4.2 Protokol ve özellik boşlukları
- HTTP/2 ve HTTP/3 (QUIC) indirme yolu yok. **[G]**
- Metalink ve RFC 6249 yalnızca "planlandı" durumunda; aynalar elle giriliyor. **[G]**
- SFTP, WebDAV, S3, SMB, IPFS yok. **[G]**
- Torrent v2/hybrid ve webseed yok. **[G]**
- İndirme başına "tamamlanınca" eylem zinciri yok: antivirüs taraması (AMSI/ClamAV), betik, webhook, otomatik taşıma ve yeniden adlandırma kuralları. **[G]** (yalnızca kuyruk düzeyinde "dosya aç" var)
- Eklenti veya betik sistemi yok; site desteği derlenmiş Rust modülleriyle ekleniyor. **[G]**
- İstatistik penceresi (#2434) ve ortalama hız (#2433) yok. `main` dalında listeye yalnızca bir "indirme süresi" sütunu eklendi (#2116). **[G]**
- HLS önizleme (#2541), yalnızca altyazı indirme (#2542), macOS ve Linux'ta listeden dışarı sürükleme (#1487; `main` dalında yalnızca Windows'a eklendi), kuyruk dışındaki indirmeler için "hepsi bitince çık" (#2487; kuyruk düzeyinde var), ölçülü bağlantı farkındalığı (#2486), Flatpak (#2490), Edge mağazası (#1714), çeviri platformu (#950) eksik. **[G]**
- Bot korumalı siteler (#668, #376, #2024), iCloud 401 (#2591), "Delete Completed" dosyaları onaysız siliyor (#2309, sonraki sürümde düzeltilmiş). **[G]**

#### A4.3 Güvenlik ve güven
- IPC: `127.0.0.1` üzerinde TCP + `ipc.json` içindeki token. Aynı kullanıcıyla çalışan her süreç token'ı okuyabilir. **[G]/[Ç]** Daha sıkı alternatif: Windows'ta ACL'li named pipe, Unix'te `SO_PEERCRED` / `getpeereid` ile eş doğrulamalı Unix soketi.
- Eklenti izinleri geniş (bkz. A2.6). **[G]**
- SBOM ikiliye gömülü değil. **[G]**
- v0.5.2 kod imzasız olduğu için SmartScreen ve Smart App Control engeli var (#599). README'ye göre SignPath süreci başlatılmış. **[G]**

#### A4.4 Güçlü yönler (korunması gerekenler)
Saf ve test edilebilir planner; fault injection yapan labserver; fuzz hedefleri; imzalı güncellemeler; telemetri yok; keychain'de saklanan sırlar; erişilebilirlik (AccessKit, NVDA/Narrator); RTL desteği; tekrarlanabilir benchmark; headless/Docker; aria2 ve MCP uyumluluğu.

---

### A5. Kapsam ve sınırlar
- 40 MB'lık ana exe Ghidra'da açılmadı (headless analiz çok uzun sürerdi). Ana exe için yalnızca REA kaynak/meta veri araçları ve string envanteri kullanıldı. Ghidra derin analizi `nmhost.exe` ile sınırlı kaldı.
- PDB'ler (`symbols-*.zip`) indirilmedi; REA PDB eşini kabul etmiyor.
- Ghidra GUI MCP arka ucu (`127.0.0.1:8080`) kapalıydı. Ghidra, REA'nın headless sağlayıcısı üzerinden kullanıldı. Binary Ninja MCP'ye bağlanılamadı.
- Windows ikilileri çalıştırılmadı. macOS uygulaması kullanıcı onayıyla bu Mac'te yalnızca bir kez, yalıtılmış veri klasörüyle çalıştırıldı (bkz. A2B). Paket yakalama yapılmadı; ağ gözlemi `lsof` ile soket düzeyinde kaldı.
- Güncelleme denetimi, video, torrent ve tarayıcı yakalama akışları çalışma anında denenmedi.
- macOS'ta yalnızca arm64 sürümü incelendi; Intel (x86_64) DMG'si indirilmedi.

---

## Ek B. Özellik envanteri: kaynak eşlemesi ve kapsam

> Bu ek, §12'deki eşdeğerlik listesinin (A01–Q03, 142 madde) **nereden çıkarıldığını**, neyin bilerek farklı yapıldığını ve neyin kapsam dışında bırakıldığını kayda geçirir.
> İncelenen sürüm: Mister Download Manager `main` dalı (v0.5.2 sonrası, `CHANGELOG.md` içindeki "Unreleased" bölümü dahil).
> Kanıt etiketleri Ek A ile aynı: **[G]** gözlendi (belge, kaynak veya çalışma anında), **[Ç]** çıkarım, **[B]** bilinmiyor.

---

### B1. Yöntem

1. Depodaki 36 yardım belgesinin (`docs/*.md`) tamamı tarandı. Başlıklar, kalın yazılmış seçenekler, tablolar ve madde işaretli satırlar çıkarıldı. Uzun belgeler (`adding-downloads`, `download-list`, `connections-and-speed`, `browser-integration`, `browser-help`, `video`, `galleries`) satır satır okundu. [G]
2. `CHANGELOG.md` dosyasındaki "Unreleased → Added" bölümünün 100'den fazla maddesi tek tek karşılaştırıldı; belgelerde geçmeyen özellikler listeye eklendi. [G]
3. `ROADMAP.md` dosyasındaki "Planned" ve "Being worked on" bölümleri okundu. Henüz yayımlanmamış olanlar "yeni özellik" sayıldı, eşdeğerlik listesine alınmadı. [G]
4. İkinci geçişte (kullanıcının "repoya göre eksik var mı" sorusu üzerine) şunlar da karşılaştırıldı: `CHANGELOG.md` içindeki 0.2.0–0.5.2 sürümlerinin "Added" bölümleri ve "Unreleased → Changed" bölümü, `ROADMAP.md` 0.6.0 bölümündeki 675 tamamlanmış madde, 20 crate'in `Cargo.toml` açıklamaları, `docs/automation-api.schema.json` tanımları. Bu geçişte 6 yeni madde (B17, B18, K08, P10–P12) eklendi ve 16 madde genişletildi. [G]
5. Üçüncü geçişte şunlar da okundu: `ROADMAP.md` içinde ilk geçişte "hata düzeltmesi" diye elenen platform satırları ve 0.5.x bölümü; yalnızca başlığı okunan belge bölümlerinin gövdeleri (`options.md` Sesler, Hesaplar, Site girişleri; `torrent-security.md`; `remote-control.md` keşif ve sürümler); `fuzz/` hedefleri; `crates/labserver` hata türleri; `website/bench/results.json` senaryoları; `SECURITY.md`. Bu geçişte yeni kimlik eklenmedi, 15 madde ve §5.2, §10, §11 genişletildi; Windows için yanlış varsayılan en düşük sürüm (1809) düzeltildi. [G]
6. `android/README.md` ("What the app does", "Not yet") ve `extension/` dizini (manifestler, `background.js`, `page.js`, `popup-*.js`) eşdeğerlik listesinin Q ve L gruplarına işlendi. [G]
7. Çalışma anı gözlemleri (macOS'ta uygulamanın açılması, menüler, erişilebilirlik ağacı, ev dizinine yazılanlar) Ek A'dan alındı. [G]

### B2. Belge → grup eşlemesi

| Kaynak | Prompt'taki grup |
|---|---|
| `adding-downloads.md`, `guide-first-download.md` | A01–A15, H01 |
| `download-list.md`, `guide-find-in-long-list.md`, `keyboard-shortcuts.md` | B01–B16, O03 |
| `connections-and-speed.md`, `guide-keep-speed-for-everything-else.md`, `guide-resume-broken-download.md` | C01–C12 |
| `options.md` | A08, A13, A15, C06, C08, C12, D01–D05, F01–F04, G09–G10, N01, O01, O05, O07, P01–P03 |
| `queues-and-scheduler.md`, `guide-download-overnight.md` | E01–E06, C12 |
| `link-grabber.md` | G01–G10 |
| `debrid.md` | H02–H03 |
| `video.md`, `guide-video-from-page.md` | I01–I14 |
| `galleries.md` | J01–J02 |
| `torrents.md`, `torrent-security.md` | K01–K07 |
| `browser-integration.md`, `browser-help.md`, `guide-catch-browser-downloads.md`, `extension/` | L01–L13 |
| `command-line.md`, `aria2-rpc.md`, `ai-assistants.md`, `docs/automation-api.schema.json` (28 tanım) | M01–M05 |
| `remote-control.md`, `server.md` | N01–N04 |
| `themes.md`, `getting-started.md` (temalar, koyu kip), `languages.md` | O01–O08 |
| `getting-started.md`, `portable.md`, `guide-usb-stick.md`, `crash-reports.md`, `troubleshooting.md` | P01–P09 |
| `android-browser.md`, `android/README.md` | Q01–Q03 |
| `ROADMAP.md` 0.6.0, `CHANGELOG.md` 0.2.0–0.5.2 ve Unreleased → Changed | B04, B17, B18, C03, F01, G10, H02, K01, K08, L01, L09, M02, O03, P06, P07, P10–P12, Q01, Q02 |
| `crates/*/Cargo.toml` (`extract`, `adblock`, `geo`, `cnl`) | G10, Q02, C03, G09 |
| `fuzz/`, `crates/labserver`, `website/bench/results.json`, `SECURITY.md` | §10, §11 |
| `CHANGELOG.md` (Unreleased) | A09, A12, B08, B14, C05, C08, C09, C10, D01, G04, G05, I03–I07, I10–I13, K01, K05, L01, L05, L09, M02, M05, N03, O01, O06, P01, P03 |

### B3. Bilinçli farklar (eşdeğer iş akışı, farklı uygulama)

| Madde | MDM'de | Prompt'taki karşılığı | Gerekçe |
|---|---|---|---|
| A08 | Pano izleme ayarlı, kullanıcı açabiliyor | Var, **varsayılan kapalı** | Gizlilik: pano içeriği sürekli okunmasın |
| B08 | Listeden sürükleyip bırakma yalnızca Windows'ta | Üç platformda | macOS ve Linux'ta eksik |
| B13 | "Dosyayla sil" geri alınamaz | Çöp + Geri al | Veri kaybı riski (#2309) |
| C08 | "Always connect the way a browser does" (wreq ile Chrome TLS el sıkışması taklidi) [G: ROADMAP "Chrome 149's handshake"] | İndirme tarayıcının kendi oturumuna devredilir | Tespit atlatma tekniği kullanılmaz (§4.3) |
| I13 | Yalnızca UA metni döndürülüyor | Aynı, TLS taklidi yok | Sınır netleştirildi |
| L13 | Linux/macOS'ta **her açılışta** native host manifesti 5 tarayıcıya sorulmadan yazılıyor [G: çalışma anı] | Yalnızca kullanıcı onayıyla, geri alınabilir | §2 satır 18 |
| M04 | `aria2.addMetalink` yanıtlanmıyor | Destekleniyor | Metalink yeni özellik (§13 madde 3) |
| L09 | Video düğmesi betiği `<all_urls>` ile her sitede ve her çerçevede | Yalnızca izin verilen sitelerde; tek seferde "tüm siteler" izni isteğe bağlı | En az ayrıcalık (§10) |
| C08 (sertifika) | Sitenin sertifikasına izin | Yalnızca o sertifikanın parmak izi sabitlenir | Doğrulamanın genel olarak kapanmasını önlemek |
| O02 | Hazır temalar Luna, Aero, Aqua, Metro, Adwaita, Breeze gibi başka sistemlerin görünümlerini taklit ediyor | Özgün hazır temalar; kullanıcı kendi temasını yükleyebilir | Özgün kimlik ilkesi (§1) |
| P07 | Çökme raporu penceresi gönderimi kullanıcıya bırakıyor | İçerik gösterilir, yalnızca açık onayla gönderilir | Gizlilik ilkesi, aynı yönde netleştirme |

### B4. Eşdeğerlik listesine alınmayanlar

| Konu | Neden |
|---|---|
| MDM web sitesi özellikleri (canlı sayaçlar, yapay zekâ araçları için Markdown sayfalar, puanlama, katkıcı sayfası) | Ürünün değil sitenin özelliği |
| "Benim JDownloader olmadığımı söylemiyorum" davranışı (`jdcheck.js`) | Ayrıntı; G09'daki Click'n'Load güvenlik sınırları yeterli |
| Windows Insider, Hyprland, sway, GNOME Wayland için tek tek hata düzeltmeleri (ROADMAP "Done") | Özellik değil, hata düzeltmesi; §11 test matrisi kapsar |
| UA listesini günlük doğrulayan GitHub iş akışı (I13) | Altyapı; eşdeğer bir CI işi önerilir ama zorunlu değil |

### B5. MDM'in kendi yol haritasında olup henüz yayımlanmamış olanlar

Bunlar eşdeğerlik listesinde **değil**, §13'te yeni özellik olarak yer alıyor:

| MDM ROADMAP maddesi | §13 karşılığı |
|---|---|
| Metalink (`.meta4`, `.metalink`) ve RFC 6249 ayna/özet keşfi (#2066) | Madde 3 (P0) |
| Linux'ta Vulkan, macOS'ta Metal varsayılan çizici (#206) | Gerek yok: Tauri + sistem WebView seçildi (§3) |
| Diğer indirme yöneticileriyle benchmark (#71) | Madde 36 (P2) ve §11 |
| Safari uzantısının Developer ID ile imzalanması | Madde 5 (P0) ve §5.1 |
| Bot kontrolünde site bazında dinlenme (#2024) | §4.2 "Nezaket ve geri çekilme" |

### B6. Sayım

| Grup | Madde |
|---|---|
| A. Ekleme | 15 |
| B. Liste | 18 |
| C. İlerleme, bağlantı, hız | 12 |
| D. Ağ | 5 |
| E. Kuyruk | 6 |
| F. Kategori | 4 |
| G. Bağlantı toplayıcı, arşiv | 10 |
| H. Site modülleri, debrid | 3 |
| I. Video | 14 |
| J. Galeri | 2 |
| K. Torrent | 8 |
| L. Tarayıcı | 13 |
| M. Otomasyon | 5 |
| N. Uzaktan, sunucu | 4 |
| O. Görünüm, erişilebilirlik | 8 |
| P. Sistem, bakım | 12 |
| Q. Mobil | 3 |
| **Toplam** | **142** |

Bir madde birden fazla alt özellik taşıyabilir (ör. I02 kalite listesindeki tüm biçimler). Ayrıntı düzeyi, bir kodlama ajanının maddeyi tek başına test edebileceği büyüklükte tutuldu.

### B7. Sınırlar

- Belgelerde geçen ama kaynak kodda doğrulanmamış davranışlar [G: belge] düzeyindedir; çalışma anında yalnızca HTTP motoru, IPC, dosya yazımı ve macOS arayüzü gözlendi.
- Android uygulaması çalıştırılmadı; Q grubu README'ye dayanıyor. [B: gerçek davranış]
- Windows ikilisi yalnızca statik olarak incelendi; Windows'a özgü maddeler (sürükle-bırak, Credential Manager, setup denetimi) belgeye dayanıyor.
