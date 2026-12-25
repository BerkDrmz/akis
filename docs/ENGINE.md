# Akış indirme motoru

Kapsam: `MDM-GELISTIRME-PROMPTU.md` §4.2–§4.4 ve PARITY C06–C12.

## Planlayıcı (`akis_core::planner`)

Durum: dosya `[0, boyut)` aralığı; her bayt şu üç kümeden **tam olarak birine** aittir: *tamam*, *atanmış* (bir bağlantıda, `[başlangıç, bitiş)`), *atanmamış*.

Kurallar:
1. **Her istek sınırlıdır.** Bir bağlantıya verilen iş her zaman `bytes=a-b` biçimindedir. Böylece bir HTTP/1.1 yanıtı kesim noktasını aşamaz; fazla indirme yalnızca iptal edilen isteğin yolda kalan verisiyle sınırlı kalır.
2. **İlk dağıtım:** dosya, bağlantı sayısı kadar eşit ve hizalı (4 KiB) parçaya bölünür; küçük dosyalarda parça en az `MIN_SPLIT` (1 MiB) olur.
3. **İş çalma:** boşalan bağlantı önce atanmamış aralığı alır. Yoksa kalan süresi en uzun segmentin **kalan kısmının arkadaki yarısını** alır. Kesim noktası, sahibinin o ana kadar indirdiği konumdan en az bir `GUARD` (256 KiB, yolda olan veri için) ilerisindedir. Sahibinin bitişi kesim noktasına çekilir; sahip bu bitişe ulaşınca bağlantıyı kapatmadan bir sonraki işi ister. HTTP/1.1'de bu, sahibin isteği yeniden gönderilmeden yapılamadığı için sahibe yeni bir *sınırlı* istek olarak yansır (bkz. "Kesim").
4. **Yavaş bağlantı:** en yavaş bağlantının hızı ortancanın 1/8'inin altındaysa ve kalan süresi diğerlerinin iki katından uzunsa işi bölünür. Bağlantı en az `STALL` süresi (bağlantının en uzun boşluğunun 4 katı, en az 2 sn) hiç veri almazsa iptal edilir, aralığı atanmamışa döner.
5. **Sıralı kip** (önizleme): atanmamış aralıklar baştan verilir; parça 4–64 MiB.

### Kesim

Bir segment kısaltıldığında sahibine ait istek zaten `bytes=a-b` ile gönderilmiştir. İki yol vardır:
- **HTTP/2:** sahip stream `RST_STREAM` ile kapatılır ve yeni sınırla tekrar istenir; maliyet düşüktür.
- **HTTP/1.1:** sahip yeni bitişe ulaşınca okumayı bırakır ve bağlantıyı kapatır. Yolda kalan veri en çok TCP alım penceresi kadardır. Bu yüzden kesim noktası `GUARD` kadar ileride seçilir ve sahibin yeni bitişinden sonraki baytlar diske yazılmaz.

**Fazla indirme bütçesi:** toplam alınan bayt / dosya boyutu − 1 ≤ %1. `proptest` değişmezleri:
- hiçbir bayt iki kez *tamam* olarak yazılmaz;
- hiçbir bayt atlanmaz (bitince *tamam* kümesi `[0, boyut)`);
- atanmış aralıklar kesişmez;
- simülasyonda (rastgele hızlar, kopmalar, gecikme) fazla indirme bütçeyi aşmaz.

## Taşıma (`akis_core::transport`)

- `reqwest` (hyper tabanlı) + `rustls`; HTTP/1.1 ve HTTP/2 ALPN ile seçilir. HTTP/3 `quinn` + `h3` ile (`manager/http3.rs`): sunucu `Alt-Svc` ile aynı portta `h3` bildirdiyse yoklama ve parça istekleri tek QUIC bağlantısında ayrı akışlarla gider, yanıt `reqwest::Response`'a çevrilir; hata ya da yönlendirmede istek TCP'den yinelenir. Proxy ya da bağdaştırıcı seçiliyse kullanılmaz.
- Sunucu profili (bağlantı sınırı, TTFB, protokol, range desteği) `state` içinde saklanır; 10 dakikada sönümlenir.
- `429` / `503` ve `Retry-After` uyulur; site başına üstel geri çekilme.
- Şifresiz `http://` ve HTTPS'ten HTTP'ye yönlendirme **varsayılan kapalı** (ürün kararı); açıldığında indirme kaydında işaretlenir.

## Depolama (`akis_core::storage`)

- Geçici dosya: hedef klasörde `<ad>.akis.part`; durum SQLite'ta.
- Geçici dosya indirmeye özeldir (`PartFile::claim`): aynı klasörde aynı adı süren başka indirme varsa (süreç içinde kayıt, Unix'te ayrıca dosya kilidi) numaralı ad (`ad (1).uzantı`) seçilir ve ilk ilerlemeyle yöneticiye bildirilir. Eskiden aynı adı alan eşzamanlı indirmeler tek geçici dosyaya yazıyordu (içerik karışıyor, biri yayımlanamıyordu).
- Konumlu yazma (`pwrite` / `seek_write`); önceden ayırma: macOS `F_PREALLOCATE`, Linux `fallocate`, Windows `SetEndOfFile` (+ isteğe bağlı `SetFileValidData`).
- Devam ederken `If-Range` + ETag/Last-Modified; uyuşmazlıkta tamamlanan parçalar atılır.
- Yayımlama: SHA-256 doğrulaması → aynı ad varsa numaralı ad → atomik `rename` → kaynak etiketi.

## Ölçüm

Benchmark senaryoları `MDM-GELISTIRME-PROMPTU.md` §11'deki 7 senaryodur; `crates/akis-lab` test sunucusu hata enjeksiyonuyla bunları üretir (M1).

## İlk uygulamadan çıkan dersler (0.8.0-dev)

- **Hızı ölçülmemiş segment bölünmez.** İlk sürümde yanıtı henüz gelmemiş segmentler "sonsuz süre" sayılıp bölündü; yolda olan veri boşa gitti (yerel testte %7–10 fazla indirme). Artık hız ilk bayttan itibaren en az 250 ms ölçülür, ölçülmemiş segment aday olmaz; boştaki bağlantı 150 ms aralıkla yeniden bakar.
- **Koruma payı hıza bağlıdır:** `max(32 KiB, hız × 0,1 sn)`. Kalan süresi 0,3 sn'den kısa segment bölünmez; çalan işçinin bağlantısı açık (keep-alive), yeni istek bir gidiş-dönüş tutar.
- **Kesim hızlarla orantılı:** sahip kalanın `sahip / (sahip + çalan)` kadarını tutar; çalanın hızı diğer bağlantıların ortalaması sayılır. Yavaş sahip az tutar, iki taraf aynı anda biter. Çalmada her parça en az 32 KiB (`steal_min`); sondaki küçük kalanlar da paylaşılır, son yavaş bağlantı beklenmez. Eskiden kesim ortadan, en küçük parça 1 MB, eşik 1,5 sn idi: dalgalı hatta son 1–2 sn tek bağlantı bekleniyordu.
- **Eşikler sunucuya uzaklığa bağlı** (`plan_for`): kesilen bağlantı yeniden bağlanır (TCP + TLS + istek) ve yavaş başlar. Yoklamanın ilk yanıt süresi `t` ise kalan süre eşiği `max(0,3 sn, min(3t, 2 sn))`, koruma payı süresi `max(0,1 sn, min(t, 0,5 sn))`, uzak sunucuda (`t > 20 ms`) en küçük çalma parçası 256 KiB. Yerelde çalma sık ve küçük, internette seyrek ve iri. Sınır görülen indirmede (`hit_limit`) çalma temkinli olur (en küçük parça 1 MB, eşik 1,5 sn): yeniden bağlanırken sunucu eski bağlantıyı henüz kapatmamışsa yeni bağlantı sınırı aşıp askıda kalır.
- **Boştaki işçiler uyandırılır:** bir segment bitince ya da işi serbest kalınca (`Notify`); 150 ms'lik yoklamayı beklemeden iş çalar, son işçi bitince indirme hemen biter (eskiden ~0,15 sn bekleniyordu).
- **Her işçinin kendi istemcisi var.** Ortak `reqwest::Client` HTTP/2'de bütün aralıkları tek TCP bağlantısında çokluyordu. kernel.org (Fastly) üzerinde 134,7 MB: ortak istemci 60,4 sn, işçi başına istemci 51,9 sn; aynı hatta curl 60 sn'de 104,6 MB.
- **Yoklama dosyanın başını getirir** (`bytes=0-2097151`, `PROBE_HEAD`): 206 ve 0'dan başlayan yanıt atılmaz, `[0, n)` segmenti olarak ilk işçiye verilir (`Planner::reserve_head`); işçi sayısı değişmez, artan parça boşluğa döner. 2 MB'tan küçük dosya tek istekte iner, büyükte ilk veri ayrı bir istek beklemez. Kaldığı yerden sürdürülen indirmede baş zaten indiyse yanıt hemen bırakılır.
- **Aralık desteklemeyen sunucuda yoklama yanıtı atılmaz;** 200 dönen yoklamanın gövdesi tek akış olarak okunur, ikinci istek açılmaz.
- Ölçümler: `crates/akis-core/tests/engine.rs` (yerel `akis-lab`), fazla indirme hızlı hatta %0, eşit olmayan hızlarda %0,1.

## Kaynaklar, aynalar ve bağlantı yönetimi (0.8.0-dev, M1)

- **Kaynak listesi:** ana adres + doğrulanmış aynalar. İşçiler kaynakları sırayla paylaşır. Ayna doğrulaması: aralık yoklaması, aynı boyut, HTML değil, baştaki/ortadaki/sondaki 16 KiB ana adresle aynı. Aynaya site başlıkları, çerez ve Referer gitmez. Yanlış durum, HTML ya da 200 dönen ayna hemen; 3 ardışık hata veren ayna bırakılır (sayaç yalnızca segment bitince sıfırlanır).
- **`Fail` sınıfları:** `Reopen` (sessiz, çok yavaş ya da ilerledikten sonra kopan bağlantı, ayna sorunu: hata sayılmaz, hemen yeniden açılır, en çok bağlantı × 2 kez); `Limit` (429/503 ya da sunucu veri verdikten sonra 5 sn yanıtsız istek: işçi son işçi değilse çekilir, canlı akış zirvesi sunucu sınırı olarak öğrenilir); `Error` (2/8/30 sn yeniden deneme).
- **Durgun/yavaş bağlantı:** 500 ms'de bir bakılır. Diğerleri akarken 2 sn bayt gelmeyen, ilk bayt için 30 sn bekleyen ya da en az 3 sn yaşında olup diğerlerinin (son 10 sn'de bitenler dahil) ortancasından 8 kat yavaş bağlantı yeniden açılır.
- **Retry-After:** saniye veya HTTP tarihi; 300 sn'yi aşarsa beklemeden hata. Yönetici sitenin geri çekilme düzeyini artırır (30 sn × 2^düzey, ≤ 30 dk).
- **Devam:** `Resume::{Fresh, Same, Changed}`. `Changed` yarım dosyaya dokunmadan durur. `ignore_mtime` ETag yoksa farklı Last-Modified'ı kabul eder ve tarihe dayalı If-Range göndermez. Yeni bağlantı `check_new_link` ile doğrulanır: HTML değil, aynı boyut, ETag/Last-Modified tutarlı, aralık destekli.
- **RunReport:** protokol, ilk yanıt süresi, aralık desteği, öğrenilen sınır, Retry-After, yeniden açma sayısı, ayna sonuçları. Yönetici bunu `hosts` tablosuna ve olay günlüğüne yazar.
- Testler: `crates/akis-core/tests/sites.rs` (16 senaryo, yerel `akis-lab` hata enjeksiyonuyla: TLS, hız, kopma, takılma, 429 + Retry-After, iptal edilen adres).

## Başlatma ve durdurma gecikmesi (0.8.0-dev, M2)

- reqwest her istemci için sistem anahtarlığından kök sertifikaları yeniden okuyordu (~80 ms, 8 bağlantıda ~0,6 sn ve iş parçacığını kilitliyordu). Artık `tls::standard()` önbelleğe alınmış bir `ClientConfig` verir ve her istemci `use_preconfigured_tls` ile kurulur; `net::prewarm()` bunu `Manager::new` içinde ısıtır. İstemci kurma ~0,1 ms'ye indi.
- İptal: `or_cancel` iptali 50 ms'de bir yoklar; yeniden deneme, istek gönderme ve tek akış okuması buna sarılı. Akış döngüsü 100 ms'de bir uyanır. Sonuç: duraklatma ~15 ms, kaydedilen ilerleme doğru.

## İndirme hızı (0.8.0-dev, M2)

Mister Download Manager 0.5.2'nin komut satırıyla (`misterdownloadmanager-cli get`) aynı dosya, aynı yerel sunucuda karşılaştırıldı; sonuçlar `PERF.md` "İndirme hızı" bölümünde. Bulunup düzeltilenler:

- **Bitişteki özet yazılımla hesaplanıyordu.** `sha2` 0.10 burada işlemcinin SHA komutlarını kullanmıyordu (~500 MB/s); 200 MB'ta indirme sonrası ~400 ms bekleme. SHA-1/256/512 artık `ring` ile (ARMv8 / SHA-NI): 71 ms. Okuma ayrı iş parçacığında, hesapla üst üste biner (3 × 1 MB arabellek). MD5 ve CRC32 değişmedi.
- **Diske yazdırma ile özet aynı anda** ve `spawn_blocking` içinde; ikisi de eskiden async iş parçacığını kilitliyordu.
- **Bağlantılar aralıklı açılıyordu** (`30 ms × sıra`): 16 bağlantıda son bağlantı ~450 ms geç başlıyor, 16 bağlantı 8'den yavaş kalıyordu. Artık hepsi aynı anda açılır; işçi istemcileri de kendi görevlerinde paralel kurulur. Fazlasını istemeyen sunucuyu sınır öğrenmesi (C06) yakalar.
- **Hız tablosu kilidi:** her parçada ortak `rates` kilidi alınıyordu; artık bağlantı başına en çok 100 ms'de bir.
- **HTTP/2 uyarlanır pencere** (`http2_adaptive_window`): sabit 2 MB akış penceresi uzak ve hızlı sunucuda bağlantı başına hızı `pencere / RTT` ile sınırlıyordu.
- **Sınırlı sunucular (gerçek hatta bulundu):** Hetzner hız sunucuları IP başına 2 bağlantıya 206, gerisine ilk bayttan önce 429 veriyor; OVH sınırın üstündeki bağlantıları hiç yanıtlamıyor. Eskiden 429 ancak başka bağlantı veri alırken sınır sayılıyordu; bağlantılar aynı anda açılınca retler ilk veriden önce geldiği için işçiler çekilmek yerine 2/8/30 sn bekleyip yeniden deniyordu. Başlığı hiç gelmeyen isteğin de zaman sınırı yoktu: OVH'de indirme %37,5'te (3/8 parça) sonsuza dek kalıyordu. Şimdi:
  - 429/503 ya da sunucu bu indirmede veri verdiyse 5 sn yanıtsız kalan istek `Fail::Limit` olur. İşçi son işçi değilse çekilir (karşılaştırmalı azaltma: son işçi hiç çekilmez), işi diğerlerine kalır; sonuncusu Retry-After / geri çekilmeyle yeniden dener. Canlı akış zirvesi sınır olarak öğrenilir, sonraki tur ve sonraki indirmeler o kadar bağlantıyla başlar.
  - Başlığı gelmeyen istek en çok 30 sn bekler, sonra yeniden denenir.
- **Kademeli açılış:** sınırı öğrenilmemiş sunucuda ilk 4 bağlantının toplam hızı 100 ms ölçülür (dayanak), sonra bağlantılar beklemeden 8 → 16 açılır; yeni bağlantılar kurulurken ölçüm sürer ve dayanak en yüksek değere çekilir. Tam sayıda hız 400 ms denetlenir: dayanağın yarısının altındaysa (sunucu çok bağlantıyı cezalandırıyor) sayı yarıya iner (`cap`, fazla işçiler `Fail::Shed` ile çekilir), 300 ms sonra yeniden ölçülür; hız toparlanınca o sayı sınır olarak öğrenilir. İlk sayıya inildiği hâlde toparlanmazsa düşüş hattandır: bağlantılar geri açılır, sınır öğrenilmez. Sunucu bu sayıyı daha önce sınır görmeden kaldırdıysa (`hosts.proven_connections ≥ bağlantı`, sınırsız biten indirmenin canlı zirvesi) ilk ölçümden sonra basamaksız tam sayıya çıkılır; her yeni bağlantının TCP + TLS kurulumu internette ~1 sn, basamak başına bir kez beklenmez. İlk kez görülen sunucuda basamaklar korunur: 4 ile 16 arasında sınırı olup aşılınca IP'yi engelleyen sunucu 8'de yakalanır. Sınır öğrenilince `proven_connections` silinir. Dosya ilk açılan bağlantılara bölünür, sonrakiler işi onlardan böler (`Planner::grow`). Testler: `ramp_reaches_full_connections_quickly`, `ramp_backs_off_when_more_connections_slow_down`.
  - Testler: `sites.rs` `early_429s_retire_extra_connections_and_finish` (2 bağlantı + gecikmesiz 429), `hanging_extra_connections_retire_and_finish` (3 bağlantı, gerisi asılı). `akis-lab` `Faults`'a `limit_status`, `refuse_fast`, `hang_over_limit` eklendi.


### Bağlantı başına sınırlı sunucuda son kayıplar (2026-12-24)

100 MB, bağlantı başına 2 MB/sn, 150 ms ilk yanıt; ölçüm `scripts/compare_mdm.py`, sonuçlar `KARSILASTIRMA.md`.

- **Biten dosya ikinci kez okunuyordu.** İçerik dizini (#18) SHA-256'yı baştan hesaplıyordu; 100 MB'ta ~0,16 sn, büyük dosyada saniyeler. Artık indirmenin hesapladığı özet kullanılır; özet yoksa ya da boyut kayıtla uyuşmuyorsa yeniden hesaplanır.
- **Sonda dengesiz paylaşım (~0,25 sn).** Kesim noktası, çalan bağlantının ilk baytı beklediği süreyi saymıyordu. `PlanConfig::delay_secs` (yoklamanın ilk yanıt süresi) sahibin payına eklenir. Aynı anda boşalan birkaç bağlantı da artık aynı kuyruğu paylaşır: çalınmış ama yanıtı yolda olan parça ortalama hızla değerlendirilip yeniden bölünebilir. İlk dağıtımın ölçülmemiş parçaları yine bölünmez.
- **Kademe:** ilk ölçüm 200 → 100 ms, yoklama 50 → 25 ms.

İkinci tur (0.8.2):

- **İlk istek 80 ms erken.** Sistem sertifikaları (macOS'ta ~80 ms) istemci kurulurken bekleniyordu, düz HTTP'de bile. Artık doğrulayıcı ilk sertifikada kurulur (`net::tls::verifier`); okuma arka planda başlar ve bağlantı kurulurken biter. Kökler ve doğrulama kuralları aynıdır.
- **Uzak sunucuda kademe 8'den başlar** (`RAMP_START_FAR`, ilk yanıt ≥ 60 ms): her basamak orada bir ilk yanıt süresi bekletir. 16'ya yine 8'in hepsi veri alınca çıkılır. Dayanak, yoklama bağlantısının diğerleri kurulurken tek başına aldığı hızın altına inmez; 4'ten fazlasını cezalandıran sunucu da yakalanır ve 4'e kadar inilir. Test: `far_ramp_backs_off_below_its_first_step`.
- **İlk bağlantının payı eşit.** Dosyanın başını getiren bağlantı sonra bir tam parça daha alıyordu ve en son o bitiyordu. Artık baş, onun eşit payının içindedir; payın kalanı `Planner::follow` ile ona ayrılır, bağlantı koparsa ya da başka iş kalmazsa başkasına geçer. Test: `head_connection_gets_an_equal_share`, `every_byte_written_exactly_once`.
- **Geri çekilirken sabır** (`RAMP_PATIENCE`, 700 ms): sunucu kapanan bağlantıyı ancak sonraki yazmalarında fark eder. Ölçüm tam o ana denk gelince gereksizce bir basamak daha iniliyordu (8 yerine 4 bağlantı).

### Otomatik bağlantı sayısı (0.8.3)

Tercih `auto_connections` (varsayılan açık). İndirmeye ya da siteye sayı verilmişse, sunucunun sınırı öğrenilmişse veya varsayılan sayı 8'den küçükse çalışmaz. Kademe denetimi geçince (`ramp`, `Phase::Base` / `Phase::Trial`):

1. Süren sayının hızı 1 sn ölçülür (önce 0,5–2 sn yerleşme payı). Kalan süre 4 sn'den azsa ya da hız sınırı açıksa denenmez.
2. Bağlantı sayısı iki katına, en çok 16'ya çıkarılır (`AUTO_MAX_CONNECTIONS`). Yeni bağlantılar işi sürenlerden böler (`Planner::grow`).
3. Hız en az 1,25 katına çıktıysa sayı kalır. Çıkmadıysa eklenenler çekilir. Hız yarının altına düştüyse sunucu sınırı da öğrenilir; çöküş 400 ms'de görülür, ölçümün bitmesi beklenmez.
4. Bulunan sayı `hosts.best_connections`'a yazılır (şema 11); sonraki indirme onunla başlar.

Yerel ölçüm: 200 MB, bağlantı başına 2 MB/sn, 150 ms gecikme: sabit 8 ile 13,0 sn; otomatikte ilk indirme 8,0 sn, aynı siteden sonraki 6,7 sn. Hattın toplamı 12 MB/sn ile sınırlıysa fark yok (10,3 sn). 8'den fazlasını cezalandıran sunucuda 150 MB'lık ilk indirme ~1,3 sn uzar, sonrakiler uzamaz. Testler: `auto_adds_connections_while_they_help`, `auto_goes_back_when_more_connections_hurt`.

Kademede sonradan açılan bağlantılar da artık eşit parça almaz, işi sürenlerden gecikmeyi sayarak böler: geç açılan ötekilerle birlikte biter (16 bağlantıda 3,76 → 3,65 sn). Daha önce 16'yı kaldırmış uzak sunucuda bağlantıların hepsi birden açılır.

### Otomatik kipte erken artırma (2026-12-25)

- Hız bağlantı sayısıyla birlikte artıyorsa sunucu bağlantı başına sınırlıyordur. Bu, ilk 200 ms'lik ölçümde anlaşılır ve 16 bağlantı hemen denenir (`EARLY_CHECK`, `EARLY_SCALE`); eskiden ~1,5 sn beklenirdi. 100 MB, bağlantı başına 2 MB/sn: 4,5 → 3,6 sn.
- Deneme yalnızca en az 4 saniyesi kalan indirmede yapılır (`AUTO_MIN_LEFT`). Çok bağlantıyı cezalandıran sunucuda toparlanmak ~1 sn sürer ve kısa indirmede geri kazanılamaz (50 MB: 4,3 sn yerine 3,4 sn).
- **Windows'ta yazma:** `.part` dosyası seyrek açılır; NTFS ileri konuma yazarken aradaki boşluğu sıfırla doldurmaz, dosya iki kez yazılmaz. Dolunca seyrek işareti kalkar.
- **Windows'ta bitiş:** dosya yayımlanır, diske yazdırma arkadan sürer (`manager/settle.rs`); 200 MB'ta yavaş diskte ~3 sn kazandırır. Yazdırma bitene kadar kayıtta işaret durur. O birkaç saniyede elektrik giderse sonraki açılışta dosya SHA-256 özetiyle denetlenir, tutmayan "doğrulanamadı" olur ve baştan indirme önerilir. macOS'ta bitişte sıra güvencesi (`F_BARRIERFSYNC`) alınır, beklenmez.
- Denendi, geri alındı: indirme sürerken arkadan diske yazdırmak. NTFS o sırada yeni yazmaları bekletir; bağlantı başına sınırlı 100 MB 5,3 sn'den 6,8 sn'ye çıktı, öbür testlerde kazanç olmadı.

### Tarayıcının indirdiği her şeyi indirmek (2026-12-25)

Chrome ile 22 alışılmadık yerel sunucuda yan yana denendi; Akış'ın takıldıkları kapatıldı (`tests/like_browser.rs`):

- **Aralıklı isteği reddeden sunucu ve boş dosya:** yoklama 400, 403, 405, 406, 416, 500 ya da 501 alırsa bir kez de aralıksız istenir.
- **Yönlendirmede verilen çerez:** yönlendirmeler `Req::send` içinde adım adım izlenir; çerez yalnızca kendi sitesine geri gider ve indirme bitince silinir (`cookies.rs`).
- **Yolda sıkıştırılan yanıt:** gzip ve deflate inerken açılır. `.gz`, `.tgz`, `.svgz` dosyalarına dokunulmaz; başlık yanlışsa içerik olduğu gibi yazılır.
- **Adlar:** cp1254, yüzde kodlu ve RFC 2047 biçimindeki `filename` değerleri okunur.
- **Tek kullanımlık adres:** sunucu ikinci isteği kabul edene kadar uzantı tarayıcıdaki kopyayı bırakmaz. Elle yapıştırılan, 2 MB'tan büyük ve ikinci isteği reddeden adres hâlâ inmez; çok bağlantıdan vazgeçmek gerekirdi.
- **Bitiş:** macOS'ta `F_FULLFSYNC` yerine `F_BARRIERFSYNC`; yoklamanın tamamını getirdiği küçük dosyada başka bağlantı açılmaz.

Tıklamadan dosyanın hazır olmasına kadar (Chrome tek başına / uzantı ve Akış; ortanca, 5 deneme): 0,1 MB 0,22 / 0,17 sn; 2 MB 0,21 / 0,18 sn; 20 MB 0,24 / 0,24 sn; 200 MB 0,41 / 0,39 sn. Bağlantı başına 2 MB/sn sınırında 20 MB, tek deneme: 10,2 / 1,6 sn.

## Hız sınırı altında (2026-12-17)

- **Sayım:** hyper okuma tamponu ~400 KB'a büyüyor. Sınır altında gelen parça saniyede ~20 dilimle, her dilim `TokenBucket`'tan geçtikten sonra sayılıp yazılır (`pace_step`). Önceden parça bütün sayılıyor, her bağlantı 400 KB önden alıyordu: 8 bağlantıda 200 KB/sn sınır 324–389 KB/sn tutuyordu. Gösterilen hız son 2 sn'den (`SpeedWindow`). Test: `tests/throttle_accuracy.rs`.
- **Ağ tarafında ilk dakikalar (çözülmedi, bilerek):** uygulama sınırı tutsa da sunucu, bağlantıların TCP alma tamponları dolana dek göndermeyi sürdürür. macOS tamponu bağlantı başına 4 MB'a kadar büyütür. Ekran denemesinde 8 bağlantıda ~12 MB birikti; sunucu tarafında dakikalık hız 367 → 260 → 198 → 232 KB/sn. Bu veri boşa gitmez, sonra kullanılır: toplam trafik artmaz, ağ birkaç MB önden gider.
  - **Denenip bırakılan:** sınır altında fazla bağlantıları bekletmek (200 KB/sn başına 2 bağlantı). Sınırdan sonraki 10 sn'de ağ tarafı bekletmeyle 902–993, bekletmesiz 1004–1121 KB/sn: fark yok. Fazlanın çoğu sınır anında yolda olan veri (ilk saniyede 5–6,5 MB). Kapanan bağlantının tamponundaki veri de çöpe gidip yeniden indiriliyor.
  - **Gerçek çözüm:** sınır varken açılan bağlantılarda küçük `SO_RCVBUF`. reqwest 0.12 ve 0.13 bunu sunmuyor; kendi bağlayıcısını (hyper-util `HttpConnector::set_recv_buffer_size`) kurmak gerekir.
