# Akış ile Mister Download Manager: hız karşılaştırması

Ölçüm 25 Aralık 2026'da, Apple M4 işlemcili ve macOS 27.3 yüklü, prize takılı bir Mac'te yapıldı. Karşılaştırılanlar, Akış 0.8.3 ile o günkü son sürüm olan [Mister Download Manager 0.6.1](https://github.com/anefzaoui/misterdownloadmanager/releases/tag/v0.6.1) (resmî macOS arm64 paketi, SHA-256 özeti doğrulandı).

| Test | Koşullar | Akış ortanca (en az – en çok) | MDM ortanca (en az – en çok) |
| --- | --- | ---: | ---: |
| Çok bağlantıyı yavaşlatan site | 50 MB, 16 bağlantı; 8'den fazlası aynı anda veri alırsa hepsi 100 KB/sn'ye düşer | 4,87 sn (4,37 – 4,94) | 31,67 sn (31,65 – 31,67) |
| Art arda 10 küçük dosya | 10 × 2 MB, 8 bağlantı, 50 ms gecikme; her dosya ayrı komut | 1,12 sn (1,11 – 1,15) | 6,58 sn (6,57 – 6,59) |
| Sınırsız hız, 16 bağlantı | 200 MB, sınır yok | 0,20 sn (0,18 – 0,22) | 0,66 sn (0,66 – 0,67) |
| Sınırsız hız, 8 bağlantı | 200 MB, sınır yok | 0,20 sn (0,19 – 0,22) | 0,66 sn (0,66 – 2,34) |
| Bağlantı başına hız sınırı, 16 bağlantı | 100 MB, bağlantı başına 2 MB/sn, 150 ms gecikme | 3,65 sn (3,64 – 3,66) | 4,17 sn (4,16 – 4,17) |
| Bağlantı başına hız sınırı, 8 bağlantı | 100 MB, bağlantı başına 2 MB/sn, 150 ms gecikme | 6,69 sn (6,68 – 6,70) | 7,15 sn (7,15 – 7,17) |

Bağlantı başına hız sınırı olan testlerde fark sınırlı kalır, çünkü süreyi sunucu belirler: 100 MB, 2 MB/sn'lik 8 bağlantıyla en az 6,25 sn, 16 bağlantıyla en az 3,13 sn sürer. Bunun üstüne sunucunun yanıt gecikmesi eklenir. Hiçbir program bu sürenin altına inemez. Sınırsız 8 bağlantıda MDM'nin 2,34 sn'lik turu tek seferlik bir sapmaydı; ortanca bundan etkilenmez.

Önceki sürümler bu iki sınırlı testte daha yavaştı: Akış 0.8.0 MDM'nin gerisindeydi (7,46 ve 4,39 sn), 0.8.1 az farkla öndeydi (7,00 ve 4,01 sn), 0.8.2 farkı açtı (6,69 ve 3,76 sn). Nelerin değiştiği [ENGINE.md](ENGINE.md) dosyasındadır.

## Nasıl ölçüldü?

- İki aracın da komut satırı sürümü kullanıldı (`akis get` ve `misterdownloadmanager-cli get --direct`), bağlantı sayısı aynı verildi.
- Sunucu aynı Mac'te çalışır; internetin dalgalanması sonuca karışmaz.
- Her test beş tur koştu. Araçlar art arda çalıştı ve sıraları her turda değişti.
- Süre, komutun başlamasından bitmesine kadardır. İnen her dosyanın SHA-256 özeti denetlendi; hepsi doğruydu.
- Akış her koşuda boş listeyle başladı, yani sunucuyu ilk kez görüyordu.

## Neyi göstermez?

- Bunlar yerel benzetimlerdir. Gerçek internette sonuç siteye, hatta ve günün saatine göre değişir.
- Küçük dosya testinde her dosya ayrı komutla iner, programın açılıp kapanması da süreye girer. Uygulama penceresinden indirirken fark daha küçük olabilir.
- Yalnızca hız ölçüldü; özellikler ya da kullanım kolaylığı karşılaştırılmadı.
- Ölçümü Akış'ı geliştiren taraf yaptı. Betik açık, kendiniz de deneyebilirsiniz.

## Internet Download Manager (IDM) ile

25 Aralık 2026'da, bir Windows 11 ARM sanal makinesinde, IDM'nin 30 günlük deneme sürümüyle ölçüldü. İki program da kendi varsayılan ayarıyla çalıştı ve aynı yerel sunucudan indirdi.

| Test | Akış 0.8.4 | IDM | Tur |
| --- | ---: | ---: | ---: |
| 2 MB'lık küçük dosya | **0,07 sn** | 0,11 sn | 5 |
| 20 MB | **1,50 sn** | 2,16 sn | 5 |
| 200 MB, sınırsız hız | **0,55 sn** | 4,40 sn | 5 / 4 |
| 100 MB, bağlantı başına 2 MB/sn | **3,71 sn** | 7,93 sn | 4 |
| 50 MB, çok bağlantıyı yavaşlatan site | **3,40 sn** | 4,25 sn | 4 |

- Süre, programın sunucuya ilk isteğinden dosyanın yerine konmasına kadardır; ortancadır. Programın açılması sayılmaz: IDM x86 yazılımıdır, ARM'de öykünmeyle açılır ve bu ona haksızlık olurdu.
- 200 MB'ta IDM'nin süresi diskin o anki yüküne göre çok oynadı (1,7 – 8,1 sn). En iyi turu bile Akış'ın ortancasından uzundur. IDM bu testte tek başına, disk sakinken de ölçüldü; tablodaki sayı odur.
- 200 MB'ta Akış'ın bir turu 2,9 sn sürdü; ortanca bundan etkilenmez.
- Bu tablo 0.8.4 içindir: dosya, diske yazdırma bitmeden yerine konuyordu. Elektrik kesintisinde bozuk dosya bıraktığı görülünce 0.8.5'te değiştirildi; yeni sayılar aşağıdadır.
- IDM art arda uzun koşularda birkaç kez yanıt vermedi. O turlar sayılmadı, IDM yeniden başlatılıp test yinelendi.
- Ölçümü Akış'ı geliştiren taraf yaptı. Gerçek internette sonuç siteye ve hatta göre değişir.

### 0.8.5 ile yeniden (27 Aralık 2026)

Aynı sanal makine, 4 tur, ilk istekten dosyanın hazır olmasına kadar ortanca. Bu kez bağlantı sayısı elle verildi (8, cezalı sitede 16); IDM kendi ayarıyla çalıştı.

| Test | Akış 0.8.5 | IDM |
| --- | ---: | ---: |
| 2 MB | **0,070 sn** | 0,080 sn |
| 20 MB | **1,58 sn** | 2,31 sn |
| 100 MB, bağlantı başına 2 MB/sn | **6,62 sn** | 7,35 sn (3 tur) |
| 200 MB, sınırsız hız | 1,37 sn | **0,73 sn** |

- **Sınırsız 200 MB'ta IDM önde.** Akış dosyayı ancak içeriği diske inince "tamamlandı" sayar; verinin alınması 0,13–0,42 sn, gerisi diskin yazmayı bitirmesidir. IDM'nin bunu bekleyip beklemediği bilinmiyor. İnternet hattında bu fark görülmez.
- Cezalı site ve art arda 10 küçük dosya testlerinde IDM, deneme sürümü penceresi açıldığı için ölçülemedi.

## Gerçek internette (26–27 Aralık 2026)

~90 Mbit/s hat. Süreler sn; her dosyanın SHA-256 özeti denetlendi.

**Windows 11 ARM sanal makinesi**, ortanca, yaklaşık 3 tur:

| Dosya | Akış | IDM | MDM 0.6.1 |
| --- | ---: | ---: | ---: |
| zlib | **1,85** | 3,82 | 3,10 |
| SQLite | **2,03** | 3,16 | 3,10 |
| Node başlıkları | **0,94** | 1,26 | 1,60 |
| geos | **2,96** | 7,10 | 5,09 |
| httpd | **1,79** | 3,56 | 3,10 |
| wget | **1,95** | 3,75 | 2,83 |
| Python | **2,46** | 3,64 | 3,59 |
| Node | **4,24** | 4,65 | 4,57 |
| gcc | 14,11 | 19,36 | 14,11 |

IDM, 27 denemenin 4'ünde 150 sn içinde bitiremedi; bunlar ortancaya katılmadı. IDM'nin süresine x86 öykünmesiyle açılışı da dahildir, bu ona dezavantajdır.

**Aynı makine, Akış 0.8.6** (27 Aralık 2026), ortanca, 4–6 tur, araç sırası turlar arasında değişti:

| Dosya | Akış 0.8.6 | IDM | MDM 0.6.1 |
| --- | ---: | ---: | ---: |
| zlib | **2,41** | 3,62 | 2,83 |
| SQLite | **2,18** | 3,44 | 3,44 |
| Node başlıkları | **0,97** | 1,34 | 1,60 |
| geos | **3,18** | 6,44 | 5,59 |
| httpd | 3,25 | 4,24 | **3,11** |
| wget | **2,07** | 3,99 | 2,63 |
| Python | **2,66** | 4,50 | 4,06 |
| Node | **4,47** | 5,28 | 5,06 |

Üç aracın da bitirdiği 43 turun 34'ünde Akış, 6'sında MDM, 3'ünde IDM birinci oldu. Akış'ın en kötü turları SQLite'ta 12,47, wget'te 8,04 sn sürdü. İlk turlarda Windows güncelleme indiriyordu ve IDM üç denemede 150 sn içinde bitiremedi; bunlar ortancaya katılmadı. Sanal ağda kayıp yüksektir: aynı yerde `curl` SQLite'ı 1,9–17,2 sn arasında indirdi.

**Aynı makine, 28 Aralık 2026**, 3 tur, ortanca sn. IDM'nin süresine x86 öykünmesiyle açılışı dahildir. Aynı turlarda eski ve yeni Akış birlikte koştu:

| Dosya | Akış 0.8.10 | Akış 0.8.9 | IDM | MDM 0.6.1 |
| --- | ---: | ---: | ---: | ---: |
| SQLite | **2,02** | **2,02** | 3,26 | 3,08 |
| zlib | 2,05 | **1,92** | 3,55 | 3,09 |
| Node başlıkları | **0,97** | 0,98 | 1,21 | 1,60 |
| geos | 3,15 | **3,04** | 6,03 | 5,07 |
| httpd | **1,82** | 1,96 | 3,65 | 3,09 |
| wget | **1,91** | 2,02 | 3,65 | 2,58 |
| Python | **2,47** | 2,53 | 3,88 | 4,08 |
| Node | 4,24 | **4,22** | 4,68 | 4,57 |
| Debian | 0,50 | **0,48** | 0,92 | 1,07 |
| ripgrep | **0,79** | **0,79** | 1,31 | 1,06 |
| curl kaynağı | **0,80** | 0,81 | 1,62 | 1,08 |

**Akış 0.8.11 (aynı düzen, aynı gün akşam)**, 3 tur, ortanca sn:

| Dosya | Akış 0.8.11 | IDM | MDM 0.6.1 |
| --- | ---: | ---: | ---: |
| sqlite.org zip'i | **2,03** | 3,36 | 2,59 |
| zlib | **1,86** | 3,50 | 3,09 |
| Node başlıkları | **0,99** | 1,29 | 1,59 |
| geos | **3,40** | 6,12 | 5,09 |
| httpd | **1,95** | 3,98 | 2,58 |
| wget | **1,97** | 4,33 | 2,61 |
| Python | **3,22** | 4,18 | 3,58 |
| Node | **4,44** | 4,90 | 5,10 |
| Debian | **0,50** | 0,95 | 1,08 |
| ripgrep | **0,81** | 1,32 | 1,10 |
| curl kaynağı | **0,85** | 1,53 | 1,09 |

33 turda birincilik: **Akış 31, MDM 1, IDM 1**.

Akış 0.8.10, IDM ve MDM arasında 33 turda birincilik: **Akış 29, MDM 4, IDM 0** (aynı turlarda 0.8.9 ile 30/3/0). İki Akış sürümü arasındaki farklar tur içi oynamadan küçüktür. MDM'nin aldığı turlar, Akış'ın kayba uğradığı turlardır (en kötüleri: zlib 4,32, geos 3,39, httpd 3,26, SQLite 3,21 sn). Önceki akşam aynı düzende 0.8.9 ile 32/1/0 çıkmıştı; bu sabah zlib.net'te her bağlantı belirgin ağırdı (tek `curl` 6,9 sn). Bunun en ağır olduğu saatte 0.8.10'un ara hâli 23, MDM 7, IDM 3 tur aldı; zlib'de MDM 3,58, Akış 5,37 sn'ydi. Kayıplı yolda 8 bağlantı bunun üzerine eklendi: [ENGINE.md](ENGINE.md), "Yedek bağlantı ve kayıplı yol".

**macOS, komut satırı araçları** (çoğu 2 tur; küçük farklar anlamlı değildir):

| Dosya | Akış | MDM | aria2 | aria2 -x16 | curl |
| --- | ---: | ---: | ---: | ---: | ---: |
| zlib | **1,91** | 3,12 | 2,20 | 8,02 | 2,17 |
| Debian, 63 KB | 0,68 | 1,14 | 0,53 | 0,46 | **0,43** |
| SQLite | 2,04 | 2,64 | **1,89** | 3,68 | 2,19 |
| Node başlıkları | 1,00 | 1,63 | 0,94 | 1,10 | **0,86** |
| ripgrep | 0,96 | 1,65 | 0,84 | 0,75 | **0,68** |
| wget | 2,04 | 2,38 | 2,00 | 3,95 | **1,74** |
| geos | 3,49 | 5,14 | 3,94 | 5,55 | **2,95** |
| Python | **3,92** | 5,64 | – | 6,27 | 43,7 |
| Node | 4,29 | 4,89 | – | 4,84 | **4,17** |

**6,48 GB Ubuntu kalıbı** (1 tur): curl **587,5**, MDM 589,7, Akış 611,1 sn. Akış koşusu sırasında makinede başka yük vardı. Hattı tek bağlantı doldurduğundan hiçbir araç belirgin hızlanamaz.

**Chrome, 124 indirme, sürüm sürüm** (27–28 Aralık 2026, aynı plan, aynı MacBook; özetlerin hepsi eşit):

| Akış motoru | Önde | p (işaret testi) | Toplam sn Akış / Chrome | Ortanca sn | Ortanca fark |
|---|---|---|---|---|---|
| 0.8.6 | 65 / 124 | 0,65 | 476,0 / 529,5 | 2,002 / 1,987 | −7 ms |
| 0.8.7 | 74 / 124 | 0,038 | 390,8 / 415,5 | 1,834 / 1,820 | −20 ms |
| 0.8.8 (yalnız eşitlemeler) | 78 / 124 | 0,005 | 395,6 / 395,1 | 1,803 / 1,819 | −14 ms |
| 0.8.8 (son hâli) | 83 / 124 | < 0,001 | 384,7 / 399,3 | 1,755 / 1,855 | −25 ms |
| 0.8.9 (ara hâli, makine yüklü) | 83 / 124 | < 0,001 | 429,4 / 491,7 | 1,747 / 1,935 | −25 ms |
| 0.8.9 (son hâli, makine sakin) | **93 / 124** | < 0,001 | 377,5 / 394,3 | 1,803 / 1,840 | −27 ms |
| 0.8.10 | **93 / 124** | < 0,001 | 372,6 / 382,2 | 1,727 / 1,884 | −25 ms |
| 0.8.11 (ilk hâli, kurulmadı) | 84 / 124 | < 0,001 | 384,3 / 407,6 | | |
| 0.8.11 (önceki motor, hat dalgalı) | 88 / 124 | < 0,001 | 420,4 / 482,4 | 1,751 / 1,926 | −36 ms |
| 0.8.11 (kurulan) | **94 / 124** | < 0,001 | 371,1 / 385,2 | 1,490 / 1,853 | −39 ms |
| 0.8.12 (ilk hâli, kurulmadı) | 78 / 124 | 0,005 | 387,8 / 407,1 | 1,497 / 1,918 | |
| 0.8.12 | 88 / 124 | < 0,001 | 377,1 / 405,5 | 1,454 / 1,911 | −40 ms |
| 0.8.11 motoru, birinci yarış | 88 / 124 | < 0,001 | 376,7 / 402,9 | 1,511 / | |
| 0.8.12, birinci yarış | 84 / 124 | < 0,001 | 400,3 / 428,9 | 1,615 / | |
| 0.8.11 motoru, ikinci yarış | 80 / 124 | 0,002 | 385,0 / 417,3 | 1,743 / 1,870 | −26 ms |
| 0.8.12, ikinci yarış | 85 / 124 | < 0,001 | 395,5 / 411,9 | 1,619 / 1,857 | −46 ms |

**93 → 88 → 94 ne demek?** Motorun gerileyip düzelmesi değil. Dört koşu (0.8.9, 0.8.10, 0.8.11'in iki hâli) çift çift eşlenince 52 çift hep kazanılmış, 10 çift hiç kazanılmamış, kalan 62'si koşudan koşuya değişmiş. 0.8.10 ve 0.8.11 aynı dakikalarda dönüşümlü ölçülünce süreler eşitti. Tek koşunun sayısı ±5 oynar. Son iki motor arasındaki tek fark, ağır indirmeden sonra hazır tutulan bağlantının 10 yerine 8 sn'de bırakılmasıdır; aradaki 6 çiftin çoğu ona yazılamaz.

**Yarışlar (29 Aralık 2026):** 0.8.11 ve 0.8.12 aynı 124'lük planı iki kez iç içe koştu; her birinin kendi Chrome'u vardı. Birincisi 88 / 84, ikincisi 80 / 85 (0.8.11 / 0.8.12), toplam 168 / 169: fark yok. Akış'ın toplam süresi 376,7 / 400,3 ve 385,0 / 395,5 sn. Değişikliğin etkilediği üç dosyada (sqlite.org zip'i, zlib, Debian) 216'şar çiftte 165 / 180 (p = 0,03). Ayrıntı: ENGINE.md, "200 dönen sunucuda paylaşma".

**Gerçek seviye yaklaşık 89 / 124:** 0.8.9'dan beri kurulan motorların altı koşusu 93, 93, 88, 94, 88, 80. 94 iyi bir koşudur, ulaşılmış bir düzey değil.

**Denenen 0.8.12, dosya dosya (0.8.11 → denenen motor, ayrı koşular):** Debian 20 → 19 / 24, zlib 22 → 23 / 24, sqlite.org zip'i 14 → 17 / 24, Node başlıkları 12 → 10 / 20, Node 14 → 10 / 20, OpenCode 12 → 9 / 12. Son üçünde iki motor aynı dakikalarda dönüşümlü ölçüldü, ortanca sn (0.8.11 / 0.8.12): başlıklar 0,859 / 0,858, art arda ikinci ve üçüncü 0,787 / 0,790 ve 0,784 / 0,793 (n=13); Node 4,163 / 4,162 ve 4,096 / 4,093 (n=10); OpenCode 15,86 / 15,89 (n=5; yeni motorun iki indirmesi 17,7 ve 20,3 sn sürdü, bu kadar az ölçüm orada küçük bir gerilemeyi dışlamaz).

Aynı dosyanın art arda indiği turlarda belirleyen, bağlantısı sıcak kalan taraftır. Bu dört koşuda sqlite.org zip'inde Akış sıcakken 18/20, Chrome sıcakken 0/20 önde. Kurulan sürümün 30 kaybının 13'ü 30 ms'den küçük, 7'si 0,3 sn'den büyük (6'sı sqlite.org zip'i, 1'i zlib).

0.8.7'nin asıl değişikliği tarayıcıdan devralmaydı; bu ölçüm onu kullanmaz. 65 ile 74 arasındaki farkın çoğu büyük olasılıkla hattın o anki hâlidir: koşular ayrı saatlerdedir, tek koşunun sayısına değil yönüne bakın. 0.8.8'in son hâlinde dosya dosya: Debian 19/24, zlib 18/24, SQLite 11/24, Node başlıkları 14/20, Node 11/20, OpenCode 10/12. Son koşunun bitişine doğru Mac'te başka işler de çalışıyordu (iki tarafı da etkiler).

0.8.8'de kalan 41 kaybın 16'sı 0,3 sn'den büyük. Bunların 10'u açık bağlantıyla yinelenen zlib ve SQLite turları: önce koşan tarafın bağlantısı bir önceki turdan yeni çıktığı için hâlâ açık ve hızlı, ikinci koşanınki kapanmış ya da yavaşlamış oluyor. Bu 24 turda Akış önce koşunca 12/12, Chrome önce koşunca 1/12 önde; farklar da aynı boyda (zlib 0,87 / 2,15 sn). Yani belirleyen motor değil sıradır ve bu düzende 124'te 124 beklenmez.

0.8.9'un son hâlinde dosya dosya: Debian 21/24, zlib 19/24, SQLite 14/24, Node başlıkları 12/20, Node 15/20, OpenCode 12/12. Farklı dosyaların art arda indiği 62 turda 52, aynı dosyanın yinelendiği 62 turda 41 önde. Kalan 31 kaybın 17'si, yinelenen turda önce Chrome'un koştuğu durumdur; zlib ve SQLite'ın bu 24 turunda Akış önce koşunca 11/12, Chrome önce koşunca 2/12 önde. 10 kayıp 30 ms'nin altındadır. İki 0.8.9 koşusu arasındaki farkın bir kısmı kodun (`IDLE_WINDOW`, `cold_setup`), bir kısmı sakin makinenindir; ikisi ayrılamaz. Motor düzeltmeleri ayrıca dönüşümlü ölçüldü: [ENGINE.md](ENGINE.md), "Aynı sunucudan sonraki indirme".

0.8.10'da sayı değişmedi, süre kısaldı. Dosya dosya: Debian 21/24, zlib 22/24 (0.8.9'da 19), SQLite 12/24 (14), Node başlıkları 12/20, Node 14/20 (15), OpenCode 12/12. 31 kaybın 10'u 30 ms'den, 20'si 100 ms'den küçük. 100 ms'yi aşan 11 kaybın 6'sı yinelenen SQLite ve zlib turunda önce Chrome'un koştuğu durumdur: Chrome'un bağlantısı kendi bir önceki indirmesinden yeni çıkmış, Akış'ınki o sırada boş kalıp yavaşlamıştır. SQLite'taki düşüşün koddan gelip gelmediği ayrıca denetlendi (art arda dört indirme, üç tur, dönüşümlü): 1,5 sn arayla 0.8.9 1,63, 0.8.10 0,86 sn; 2,5 sn arayla 1,23 ve 1,20 sn. Yani düşüş koşular arası oynamadır.

Kurulan sürümde dosya dosya: Debian 20/24, zlib 22/24, sqlite.org zip'i 14/24, Node başlıkları 12/20, Node 14/20, OpenCode 12/12.

0.8.11'in önceki motorunda dosya dosya: Debian 18/24, zlib 17/24, sqlite.org zip'i 17/24, Node başlıkları 12/20, Node 15/20, OpenCode 9/12. Sayı 0.8.10'dan düşük. İki motor aynı dakikalarda dönüşümlü koşulunca fark çıkmadı (aynı oturumda art arda indirme, sonrakilerin ortancası, 0.8.10 / 0.8.11): Node 4,16 / 4,15, zlib 1,36 / 1,31, sqlite.org zip'i 0,98 / 0,98, Node başlıkları 0,87 / 0,92 sn. Yani 84–93 arası koşudan koşuya oynamadır; 0.8.11 motoru bu sayıyı yükseltmedi. 36 kaybın 8'i 30 ms'den küçük, 17'si 0,3 sn'den büyük. Koşunun ilk 14 çiftinde sanal makine boşta açıktı; bir çift, ölçümdeki Chrome 30 sn'de indirmeye başlamadığı için yeniden denendi.

**Chrome, 124 indirme, Akış 0.8.6** (masaüstü motoru, MacBook; 62'sinde önce Akış, 62'sinde önce Chrome): Akış 65, Chrome 59 (işaret testi p = 0,65: fark yok). Toplam 476,0 / 529,5 sn, ortanca 2,002 / 1,987, P95 16,84 / 16,71, P99 18,27 / 21,05. Dosya dosya önde olunan: zlib 19/24, SQLite 13/24, Debian 11/24, Node 10/20, Node başlıkları 7/20, OpenCode 5/12. İşlemci süresi 24,4 / 55,5 sn, bellek 20 / 753 MB. Koşunun ortasında hat dalgalandı, iki taraf da yavaşladı; Node başlıkları sakin hatta ayrıca ölçüldü: ortanca 0,86 / 0,88 sn (n=14). 0.8.5 öncesi motorla 26 Aralık'taki koşu 75–49'du. Tarayıcıdan devralınan indirmeler ayrıdır: [ENGINE.md](ENGINE.md), "Tarayıcıdan devralma".

**Free Download Manager 6.37 ve JDownloader 2** (macOS). Programlar açık duruyordu, iş dışarıdan verildi, sıra her turda değişti; ortanca. Akış da açık duran masaüstü uygulamasıyla ölçüldü. İki tablo ayrı oturumlardır:

| Dosya | Akış | FDM (4 tur) | | Akış | JDownloader (5 tur) |
| --- | ---: | ---: | --- | ---: | ---: |
| zlib | **1,79** | 3,46 | | **1,77** | 3,08 |
| SQLite | **1,74** | 3,92 | | **1,85** | 2,80 |
| Node başlıkları | **0,86** | 1,01 | | **0,80** | 0,88 |
| httpd | **1,61** | 3,87 | | 2,24 | **2,07** |
| geos | **3,63** | 5,96 | | **2,45** | 3,04 |
| Node | **4,16** | 4,88 | | 4,17 | 4,18 |

- JDownloader'ın bağlantıyı onaylamadan önceki varsayılan beklemesi (~15 sn) kapatıldı. Süresine dosya bilgisini sorması dahildir; yalnız veri aktarımına bakılırsa (dosyayı açtığı andan sonra) küçük dosyada Akış'ın toplam süresinden kısadır (zlib 1,47, SQLite 1,18 sn).
- FDM ayrı bir kullanıcı klasöründe, varsayılan bağlantı ayarıyla ve sessiz kipte çalıştı.
- qBittorrent uygulaması ölçülmedi: Mac paketi Apple onaylı olmadığı için macOS reddetti. Kullandığı motor (libtorrent 2.1.3) doğrudan ölçüldü: [ENGINE.md](ENGINE.md), "BitTorrent aktarımında beklemeler".

## Kendiniz deneyin

Yalnızca `127.0.0.1` üzerinde çalışır, yaklaşık altı dakika sürer:

```bash
cargo build --release -p akis-cli
```

```bash
python3 -I scripts/compare_mdm.py --akis target/release/akis --mdm "/Applications/Mister Download Manager.app/Contents/MacOS/misterdownloadmanager-cli"
```

MDM 0.5.2 ile yapılan daha eski ölçümler (9 Aralık 2026) [PERF.md](PERF.md) dosyasındadır.
