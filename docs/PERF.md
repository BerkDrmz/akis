# Akış performans bütçeleri

Kaynak: `MDM-GELISTIRME-PROMPTU.md` §8 "Performans bütçeleri". Bütçeler yayın derlemesi (`npx tauri build --bundles app`) için geçerlidir; hata ayıklama derlemesi ölçülmez.

| Ölçü | Bütçe | MDM |
|---|---|---|
| Soğuk başlangıçta ilk anlamlı çizim | ≤ 500 ms | 767 ms (macOS) |
| Boşta bellek, çekirdek süreç | ≤ 40 MB | |
| Boşta bellek, WebView süreçleri dahil | ≤ 150 MB | ~345 MB |
| 10.000 öğelik listede kaydırma | 60 fps | |
| Boşta CPU | < %0,5 | |

## Son ölçüm (0.8.0-dev, 2026-12-08)

Apple M4, 16 GB, macOS 27.2, 60 Hz ekran; yayın derlemesi, `python3 scripts/perf.py` varsayılanları.

| Ölçü | Sonuç | Bütçe |
|---|---|---|
| İlk anlamlı çizim, 10.000 kayıt (5 çalıştırmanın ortancası) | 447 ms (derlemeden sonraki ilk: 536 ms) | ≤ 500 ms |
| Boşta bellek, çekirdek (1.000 kayıt) | 36 MB | ≤ 40 MB |
| Boşta bellek, WebView dahil (1.000 kayıt) | 128 MB | ≤ 150 MB |
| Boşta CPU, pencere önde (1.000 kayıt) | %0,05 | < %0,5 |
| Kaydırma, 10.000 kayıt | 60 fps, p95 17 ms, p99 18 ms, en uzun 28 ms; 360 karede 1 kaçan kare, 33 ms'yi aşan yok | 60 fps |
| Bilgi: boşta, 10.000 kayıt | çekirdek 36 MB, toplam 150 MB, CPU %0,02 | |

10.000 kayıtta WebView belleği JavaScript çöpünün ne zaman toplandığına göre 130–165 MB arasında oynar; bu yüzden bellek ve CPU bütçesi gerçekçi ağır bir listeyle (1.000 kayıt) sınanır, 10.000 kayıt bilgi olarak raporlanır.

## Güncel ölçüm (0.8.0-dev, 2026-12-11 — M3–M7 + P1/P2 sonrası)

Apple Silicon (`arm64`), yayın derlemesi (`Akış.app` 34,48 MiB, ad-hoc imzalı ve `codesign --verify --deep --strict` doğrulamalı), `python3 -I scripts/perf.py`.

M3–M7 ve P1/P2 diyalogları eklendikten sonra ilk ölçümde ana JS paketi 566,54 kB'a çıkmış, ilk çizim 611 ms ve WebView dahil toplam bellek 156,5–180,3 MB olmuştu. Yapılan iyileştirmeler:

- **34 diyalog + `Inspector` + `AppMenuBar` kod bölme (`React.lazy`):** başlangıç paketi (`main-*.js`) **566,54 kB → 102,43 kB** (%82 küçülme; Vite >500 kB uyarısı kalktı).
- **Paralel açılış başlatması ve ertelenmiş ikincil kontroller (`main.tsx`, `App.tsx`):** `startLanguage` ve `startAppearance` paralel çalışır; `explain`, `setupInfo`, `crashReports` gibi ilk çizime gerekmeyen IPC'ler ilk liste boyandıktan 150 ms sonrasına ertelenir.
- **`AKIS_PERF` kipinde ilk kurulum penceresi (`setup.rs`):** `kurulum.json` olmayan temiz profillerde `SetupDialog` tam ekran bulanıklık katmanının ölçümü bozması önlendi (`progress.rs` ile aynı kural); `WebContent` boşta belleği 118 MB → 90 MB düştü.

| Ölçü | Önce (bölme öncesi) | Sonra (2026-12-11) | Bütçe |
|---|---|---|---|
| `main-*.js` ilk açılış paketi | 566,54 kB (154,5 kB gzip) | **102,43 kB** (32,2 kB gzip) | — |
| `exec` → `main` | 8 ms | **7–9 ms** | — |
| İlk anlamlı çizim, 10.000 kayıt (5 çalıştırma ortancası) | 611 ms | **497–505 ms** (en iyi 462 ms) | ≤ 500 ms |
| Boşta bellek, çekirdek (1.000 kayıt) | 37,0 MB | **36,0–37,0 MB** | ≤ 40 MB |
| Boşta bellek, WebView dahil (1.000 kayıt) | 156,5–180,3 MB | **152,3 MB** (`WebContent` 90 MB, `GPU` 19 MB, `Net` 6,3 MB) | ≤ 150 MB |
| Boşta CPU, sakin pencere (1.000 / 10.000 kayıt) | %0,05 | **%0,03–0,05** (etkileşimli masaüstünde %0,40–0,98) | < %0,5 |
| Kaydırma, 10.000 kayıt | 60 fps | **60 fps**, p95 18 ms, p99 18 ms, en uzun 24 ms, **0 kaçan kare** (%0 > 33 ms) | 60 fps |
| Bilgi: boşta, 10.000 kayıt | çekirdek 39 MB, toplam 186,3 MB | çekirdek **38,0 MB**, toplam **168,2 MB** (`WebContent` 109 MB) | |

> Not: Masaüstü etkileşimli oturumda ölçüldüğünde `GPU` katmanı (~19 MB) toplam WebView belleğini 152,3 MB (bütçenin ~2,3 MB üstü) ve kısa süreli CPU sıçramasını etkileyebilir; tam sessiz ortamda `scripts/perf.py` ile yeniden doğrulanmalıdır.

## Enerji ölçümü (0.8.4, 2026-12-25)

Apple M4, macOS 27.3, yayın derlemesi, pencere önde. Dört sürecin (çekirdek ve üç WebKit süreci) toplamı; CPU `ps -o cputime` farkı, GPU `ioreg` `accumulatedGPUTime` farkı. Yüzdeler tek çekirdeğe göredir.

| Durum | CPU | GPU |
|---|---:|---:|
| Boşta, pencere açık (25 sn) | %0,04 | %0,00 |
| Üç dosya ~70 MB/sn ile inerken (16 sn) | %12,2 (arayüz %2,4, gerisi veriyi alıp diske yazmak) | %0,26 |

- İlerleme en çok saniyede bir çizilir, pencere görünmüyorken hiç çizilmez (`lib/progress.ts`).
- Sürekli dönen canlandırma ve arka plan bulanıklığı (`backdrop-filter`) yoktur; üstteki ışık sabit bir renk geçişidir.
- Açılıştan sonraki ilk ~20 saniyede açılış işleri sürer; boştaki ölçüm bunlar bitince yapılır.

### Tepside bellek (P01)

Ana pencere 5 dakika gizli kalınca kapatılır, WebContent süreci biter; çekirdek, GPU ve ağ yardımcıları sürer. Debug derlemesi, boş liste, `/startup` ile gizli açılış, `AKIS_PARK_SECS=40`, `footprint -p`:

| Durum | Çekirdek | WebContent | GPU | Networking | Toplam |
|---|---|---|---|---|---|
| Gizli, park öncesi | 30 MB | 42 MB | 13 MB | 6 MB | 91 MB |
| Park sonrası | 29 MB | — | 13 MB | 6 MB | 48 MB |

Dolu listede WebContent daha büyüktür (1.000 kayıtta WebView süreçleri toplam ~92 MB), kazanç da o kadar artar.

### Ölçerken bulunup düzeltilenler

- **Çekirdekte geride kalan yığın:** 10.000 kayıt tek IPC yanıtıyla (~6,7 MB JSON) gidince ara bellek serbest kalsa da parçalı sayfalarda kalıyor, boştaki ayak izi 51 MB oluyordu (kullanılan yığın yalnızca ~16 MB). Liste artık 1.000'erlik sayfalarla gelir (`list_downloads` `after`/`limit`, `Store::list_page`, anahtar tabanlı sayfalama): 36 MB.
- **Odaktaki metin alanı:** açılışta bağlantı alanı odaklanıyordu; pencere öndeyken yanıp sönen imleç WebKit'i her yarım saniyede çizdiriyordu (%1,5–3 CPU, GPU süreci 68 MB). Açılışta liste doluysa odak listeye, boşsa bağlantı alanına gider (⌘L değişmedi).
- **Yeniden yüklemede O(n²):** liste yenilenince her kayıt eski listede `find` ile aranıyordu (10.000 kayıtta 50 milyon karşılaştırma); artık kimlik eşlemesiyle.
- **Arayüzde paylaşılan nesneler:** varsayılan bağlantı ayarları, boş özet listesi ve aynı klasör yolu kayıt başına ayrı nesne yerine tek donmuş örnek; `toItem` kaydı kopyalamaz.
- Bildirim eylemi tek kaydı bulmak için tüm listeyi okumuyor (`Store::get`).

## İndirme hızı

Mister Download Manager 0.5.2 (`misterdownloadmanager-cli get`, `--direct`) ile aynı dosyada karşılaştırma. Apple M4, pil; yayın derlemesi. Sunucu yerel ve aralık destekli (200 MB rastgele veri, düz HTTP, Akış'ta `--allow-http`); iki araç sırayla, ikişer kez. Süre `CLOCK_UPTIME_RAW` ile ölçülür, Mac'in uyuduğu koşular işaretlenip ayrıca değerlendirildi. Süreye özet hesabı ve yayımlama dahildir.

| Senaryo | Akış önce | Akış şimdi | MDM |
|---|---|---|---|
| Sınırsız, 8 bağlantı | 0,84–0,87 sn | 0,44 sn | 0,57 sn |
| Sınırsız, 16 bağlantı | 1,10–1,70 sn | 0,45–0,48 sn | 0,57 sn |
| Bağlantı başına 2 MB/s + 150 ms ilk bayt, 8 bağlantı | 14,2 sn | 13,6–14,4 sn | 14,1–14,3 sn |
| Bağlantı başına 2 MB/s + 150 ms ilk bayt, 16 bağlantı | 7,8 sn | 7,06–7,11 sn | 7,56–7,57 sn |

Önce: 16 bağlantı 8'den yavaştı (aralıklı açılış), indirme bittikten sonra ~0,4 sn özet bekleniyordu. Düzeltmeler `ENGINE.md` "İndirme hızı" bölümünde.

### Gerçek hat

Aynı makine, pil, ~70 Mbit/sn hat; 100 MB dosya, sırayla:

| Sunucu | curl, tek bağlantı | Akış 8 / 16 bağlantı | MDM 8 / 16 bağlantı |
|---|---|---|---|
| download.thinkbroadband.com | 3,1 MB/s | 8,6 / 8,4 MB/s | 8,6 / 0,9 MB/s (16'da bir koşu 115 sn) |
| proof.ovh.net | 10,2 MB/s | bitmedi | bitmedi |
| fsn1-speed.hetzner.com | 2,9 MB/s | bitmedi | bitmedi |

thinkbroadband'da ikisi de hattı dolduruyor. OVH ve Hetzner fazla bağlantıyı kabul etmiyor (Hetzner IP başına 2 bağlantı, gerisine 429; OVH gerisini yanıtsız bırakıyor); iki araç da bitiremedi. Akış'taki takılma bu ölçümde bulunup düzeltildi (`ENGINE.md` "Sınırlı sunucular"), yerel benzetimlerle sınandı. Düzeltmeden sonra gerçek sunucularla tekrar denenemedi: denemeler sırasındaki çoklu bağlantılar yüzünden OVH IP'yi, Hetzner rustls'in TLS el sıkışmasını geçici olarak engelledi (curl geçiyor, Akış ve MDM geçemiyor). Prize takılı makinede ve engeller kalkınca tekrarlanmalı.

OVH engeli kalkınca düzeltilmiş Akış ile (temiz veritabanı, 8 bağlantı) yeniden denendi: fazla 5 bağlantı 5 sn içinde bırakıldı, indirme 3 bağlantıyla ~5 MB/s sürdü, ama OVH ~12. saniyede (30 MB) IP'yi yine kapattı. Engel, aynı anda açılan 8 bağlantıyla tetikleniyor; sınırı sonradan öğrenmek yetmiyor. MDM aynı sunucuda aynı şekilde takılıyor. Bunun üzerine bilinmeyen sunucuda kademeli açılış eklendi (`ENGINE.md`). Yerel sunucuda (bağlantı başına 2 MB/s + 150 ms) ilk karşılaşmada maliyeti küçük, MDM'den yine hızlı:

| | Kademeli (ilk karşılaşma) | Tanınan sunucu | MDM |
|---|---|---|---|
| 16 bağlantı | 7,20–7,30 sn | 7,06–7,08 sn | 7,56–7,60 sn |
| 8 bağlantı | 13,7–14,0 sn | 13,6 sn | 14,05 sn |
| Sınırsız, 8 / 16 bağlantı | 0,44–0,50 / 0,45–0,51 sn | 0,43–0,55 / 0,45–0,52 sn | 0,54–0,60 / 0,54–0,57 sn |

OVH engeli kalkınca kademeli açılışla tekrar denendi: sunucu yalnızca 1–2 bağlantıya yanıt verdi, indirme %62,5'e kadar ~5–6 MB/s sürdü, sonra IP yine kapandı. Önceki engellerden sonra OVH paralel isteklere çok daha sert davranıyor; aynı gün tekrar denemek engeli uzatıyor. Temiz bir IP'den ya da ertesi gün denenmeli.

**İnternette sıralı karşılaştırma (100 MB, 3 tur).** Her turda aynı sunucuda curl, Akış ve MDM 8 / 16 bağlantıyla art arda koştu; Akış her koşuda ilk karşılaşma (kademeli açılış). Hat çok dalgalı (curl tek bağlantı aynı sunucuda 1,5–12 MB/s), bu yüzden tek koşular yanıltıcı; aynı turdaki çiftler karşılaştırılmalı. thinkbroadband'ın 2. turunda ağ koptu (hepsi hata), sayılmadı.

| Sunucu | Akış 8 (ortanca) | MDM 8 | Akış 16 | MDM 16 | Akış'ın önde olduğu çift |
|---|---|---|---|---|---|
| Vultr | 18,0 sn | 36,6 sn | 17,6 sn | 20,6 sn | 4 / 6 |
| nforce | 10,9 sn | 15,6 sn | 11,6 sn | 17,6 sn | 6 / 6 |
| thinkbroadband | 10,6 / 16,3 sn | 11,6 / 21,1 sn | 11,6 / 94,7 sn | 108,6 / 116,6 sn | 4 / 4 |

16 çiftin 14'ünde Akış önde. thinkbroadband 16 bağlantıyı sert yavaşlatıyor (MDM her seferinde ~110 sn); Akış bir turda kurtuldu, bir turda hat da kötüyken (curl zaman aşımı) 94,7 sn sürdü. Bu ölçümde Akış'a özgü bir yavaşlık görülmedi.

**Gerçekçi yerel sunucu.** İnternet ölçümleri dalgalı olduğu için tekrarlanabilir bir sunucuyla karşılaştırıldı (100 MB, 3 tekrar, Akış her seferinde sunucuyu ilk kez görüyor):

- *Dalgalı hat:* 12 MB/s ortak hat, bağlantı başına 2,5 MB/s × [0,1 … 1,5], 1,5 sn'de bir yeniden çekilir.
- *Ceza:* 8'den fazla bağlantı aynı anda veri alırsa hepsi 100 KB/s'e düşer.
- *Bağlantı sınırlı:* bağlantı başına 2 MB/s, 150 ms gecikme.

| | Akış önce | Akış şimdi | MDM |
|---|---|---|---|
| Dalgalı, 8 bağlantı | 9,9–11,2 sn | 9,4–10,3 sn | 9,1–9,6 sn |
| Dalgalı, 16 bağlantı | 9,6–10,4 sn | 9,7 sn | 9,05 sn |
| Ceza, 8 bağlantı | 9,1 sn | 9,0 sn | 9,05 sn |
| Ceza, 16 bağlantı | 65,4 sn | **9,6 sn** | 65,6 sn |
| Bağlantı sınırlı, 8 / 16 | 7,1 / 4,1 sn | 7,15 / 4,13 sn | 7,1–7,5 / 4,05 sn |

Dalgalı hatta kayıp sondaydı: son 1–2 sn tek tük yavaş bağlantı bekleniyordu (kesim ortadan, en küçük parça 1 MB, eşik 1,5 sn), son işçi bitince de 150 ms yoklama bekleniyordu. Orantılı kesim ve uyandırmayla bu kayıp ~0,2 sn'ye indi. Kademe ölçümü (her adımda 200 ms) dalgalı hatta ~0,3 sn tutuyor; karşılığında çok bağlantıyı cezalandıran sunucuda 16 bağlantı 7 kat hızlı.

**İnternette (aynı gün, art arda, 100 MB):**

| | Akış 8 | MDM 8 | Akış 16 | MDM 16 |
|---|---|---|---|---|
| Vultr | 20,0 sn | 26,6 sn | 22,9 sn | 36,1 sn |
| nforce | 21,5 sn | 26,1 sn | 14,2 sn | 17,6 sn |
| thinkbroadband | 11,3 sn | 13,1 sn | **24,7 sn** | 120 sn'de bitmedi |

thinkbroadband çok bağlantıyı gerçekten cezalandırıyor: MDM 16 bağlantıda her denemede ~110 sn ya da zaman aşımı.

**Sonraki ayar (ucuz kademe, sonda küçük parçalar).** Kademe yalnızca ilk 4 bağlantıda ölçer, sonra beklemeden 16'ya çıkar; çalmada en küçük parça yerelde 32 KiB. Yerel (3 tekrar): bağlantı sınırlı 16 bağlantı 3,92–4,05 sn (MDM 4,05), ceza 16 bağlantı 9,9 sn (MDM 65,6), dalgalı 16 bağlantı 9,24–9,54 sn (MDM 9,06–9,49).

İnternette küçük parçalar zarar verdi: nforce'ta bir turda Akış 52–53 sn, MDM 27–28 sn (hat sıkışıktı). Her kesim işi kesilen bağlantıya yeniden bağlanma (TCP + TLS + yavaş başlangıç) demek; yerelde bedava, internette 0,3–1 sn. Bu yüzden eşikler yoklamanın ilk yanıt süresine bağlandı (`ENGINE.md`). Sonraki ölçümde (hat açık, art arda):

| | Akış 8 | MDM 8 | Akış 16 | MDM 16 |
|---|---|---|---|---|
| Vultr | 15,9 sn | 11,6 sn | 10,8 sn | 10,6 sn |
| nforce | 11,4 sn | 12,1 sn | 11,8 sn | 12,1 sn |
| nforce, 3 tur daha (16) | 11 / 13 / 12 sn | | | 12 / 11 / 12 sn |

Sıkışık hattaki 2 katlık fark yeniden görülmedi ama hat sıkışmadığı için doğrulanamadı. Bilinen kayıp: yeni işçiler kendi TCP + TLS bağlantısını kurduğu için kademede 4 → 8 adımı internette 0,8–1,3 sn sürüyor; MDM 16 bağlantıyı baştan açıyor.

Bunun için tanınan sunucuda basamaksız açılış eklendi (sunucu 16 bağlantıyı daha önce sınırsız kaldırdıysa 4 → 16). 16 bağlantı, 100 MB, 2 tur (hat ~8–9 MB/s ile sınırlıydı, 4 bağlantı hattı dolduruyordu; kazanç bu yüzden küçük):

| | Akış ilk karşılaşma | Akış tanıdık | MDM |
|---|---|---|---|
| Vultr | 12,05 / 12,06 sn | 13,13 / 11,94 sn | 12,12 / 11,11 sn |
| nforce | 13,35 / 12,06 sn | 12,06 / 12,08 sn | 13,12 / 11,13 sn |
| thinkbroadband | 11,55 / 14,10 sn | 10,77 / 12,12 sn | 61,1 / 82,2 sn |

Küçük ve orta dosyalar (art arda ayrı komutlar, süreç açılışı dahil). Yoklama dosyanın ilk 2 MB'ını da getirdiği için küçük dosya tek istekte iner:

| | Akış önce | Akış sonra | MDM |
|---|---|---|---|
| 20 × 2 MB, yerel (50 ms gecikme) | 4,42 sn | 4,76 sn | 10,51 sn |
| 20 × 200 KB, yerel | 4,19 sn | 4,24 sn | 10,50 sn |
| 8 × 10 MB, nforce | 26,16 sn | 19,22 sn | 20,25 sn |
| 5 × 1 MB, OVH | — | 5,10 sn | 7,64 sn |

Bağlantı başına 2 MB/s sınırlı yerel sunucu, 200 MB, 150 ms gecikme (32'nin üstü için `--allow-more on`):

| Bağlantı | Akış | MDM |
|---|---|---|
| 16 | 7,64 sn | 7,56 sn |
| 32 | 4,35–4,63 sn | 4,02–4,07 sn |
| 64 | 2,71–2,75 sn | 2,57 sn |

Kalan fark kademenin ilk ölçümü (~0,2 sn) ve son parçanın tek bağlantıda bitmesi. Bitmeye yakın daha cesur çalma denendi, kazandırmadı.

## Ölçüm

```bash
python3 scripts/perf.py
```

```bash
python3 scripts/perf.py --phases scroll --json sonuc.json
```

Seçenekler: `--app` (varsayılan `target/release/bundle/macos/Akış.app`), `--items` (başlangıç ve kaydırma, 10.000), `--idle-items` (boşta bütçe, 1.000), `--runs` (5), `--settle` (30 sn), `--idle` (60 sn), `--phases` (`start,idle,scroll`), `--json`.

Betik geçici bir klasörde `cargo run -p akis-core --release --example seed` ile sahte kayıtlı veritabanları kurar (bitmiş ya da başarısız kayıtlar, ağa çıkmaz), uygulamayı `AKIS_DB`, `AKIS_DOWNLOADS` ve `AKIS_PERF` ile başlatır, sonunda klasörü siler. Kullanıcının veritabanına ve ayarlarına dokunmaz. Akış zaten çalışıyorsa durur, çünkü tek örnek eklentisi yeni süreci çalışana devreder. Bütçelerden biri aşılırsa çıkış kodu 1'dir.

`AKIS_PERF` tanımlı değilken ölçüm kodu hiçbir şey yapmaz ve hiçbir şey yazmaz (`src-tauri/src/perf.rs`, `src/lib/perf.ts`). Tanımlıyken işaretler standart hataya `AKIS_PERF {"name":…,"at_ms":…}` biçiminde yazılır.

### İlk anlamlı çizim

- Başlangıç anı: betiğin süreci başlatmasından hemen önceki saat (`exec`, dyld ve Rust `main` dahil).
- Bitiş: ilk kayıt listesi geldikten sonra iki animasyon karesi geçmiş, yani satırlar boyanmış. Zamanı arayüz `performance.timeOrigin + performance.now()` ile verir; IPC gecikmesi ölçüme karışmaz.
- `--runs` kez ölçülür (varsayılan 5); bütçe ortancaya uygulanır, ilk çalıştırma ayrıca raporlanır. Dosya önbelleği boşaltılmaz (`purge` yönetici ister); derlemeden sonraki ilk çalıştırma soğuğa en yakın olanıdır.

### Pencere önde olmalı

macOS arka plandaki ya da örtülü WebView'de animasyon karesi üretmez; macOS 14'ten beri kullanıcı başka bir uygulamadayken yeni açılan uygulama kendiliğinden öne de geçemez. Betik her süreci başlatınca penceresini System Events ile öne getirir (Terminal'in Otomasyon izni gerekir). Kaydırma sırasında kullanıcı başka pencereye geçerse arayüz "pencere arka planda kaldı" diye biter ve betik en çok üç kez yeniden dener. Ölçüm sürerken bilgisayarı kullanmamak en temiz sonucu verir.

### Boşta bellek

`--idle-items` (1.000) kayıtla, ilk çizimden ve pencere öne alındıktan sonra `--settle` (30 sn) beklenir; açılıştaki tek seferlik işler (ör. 10–15. saniyedeki toparlanma) ölçüme girmez. Aynı ölçüm `--items` kayıtla bilgi olarak da yapılır. Bellek, Etkinlik Monitörü'nün "Bellek" sütunuyla aynı değer olan fiziksel ayak izidir (`footprint -p PID`); RSS kullanılmaz. WebView yardımcıları (`com.apple.WebKit.WebContent`, `Networking`, `GPU`) launchd'nin çocuğu olduğu için, uygulama başlatılmadan önce var olmayıp sonra beliren WebKit süreçleri Akış'ınki sayılır. Ölçüm sırasında başka bir uygulama WebView açarsa sonuç şişebilir.

### Boşta CPU

Aynı süreçlerin `ps -o cputime` farkı `--idle` (60 sn) süresine bölünür; tek çekirdeğin yüzdesidir. Pencere öndedir, çünkü en pahalı boşta durum odur (odaktaki öğeler çizim isteyebilir).

### Kaydırma

`AKIS_PERF=scroll` ile arayüz, ilk çizimden 30 kare sonra listeyi 6 sn boyunca her karede 96 px kaydırır (uca gelince yön değiştirir) ve `requestAnimationFrame` aralıklarını toplar. Rapor: kare hızı, ortanca (ekranın kare aralığı), p95, p99, en uzun kare, ekran aralığının 1,5 katını aşan ve 33 ms'yi aşan kare sayısı. Bütçe: ortalama ≥ 58 fps ve 33 ms'yi aşan kare ≤ %1. 120 Hz ekranda kare hızı 120'ye yaklaşır; bütçe 60 fps'yi aşağıdan sınar.
