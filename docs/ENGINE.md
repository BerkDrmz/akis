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
- **Büyük aktarımlarda işçiler ayrı istemci kullanır.** Ortak `reqwest::Client` HTTP/2'de bütün aralıkları tek TCP bağlantısında çokluyordu. kernel.org (Fastly) üzerinde 134,7 MB: ortak istemci 60,4 sn, işçi başına istemci 51,9 sn; aynı hatta curl 60 sn'de 104,6 MB.
- **İlk yanıtı ilk işçi kullanır.** Yeni otomatik HTTPS indirmelerinde ölçüm yapılabiliyorsa ilk aralık açık uçludur (`bytes=0-`). Tek bağlantı yeterliyse aynı yanıt dosyayı bitirebilir. Diğer otomatik indirmelerde ilk aralık 4 MiB (`AUTO_HEAD`), elle ayarlanan, sürdürülmekte olan, sıralı veya aynalı indirmelerde 2 MiB (`PROBE_HEAD`). Tek kullanımlık olabilecek yeni bağlantıların açık uçlu isteği korunur. Büyük dosyalarda planlayıcı başı ilk işçiye ayırır (`Planner::reserve_head`), kalan aralığı yalnız boş işçiler arasında böler.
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

Tercih `auto_connections` (varsayılan açık). İndirmeye ya da siteye sayı verilmişse veya varsayılan sayı 8'den küçükse çalışmaz. Sunucunun öğrenilen sınırı aşılmaz. Kademe denetimi geçince `ramp` içinde `Phase::Base` ile `Phase::Trial` devreye girer.

1. Süren sayının hızı 1 sn ölçülür (önce 0,5–2 sn yerleşme payı). Kalan süre 4 sn'den azsa ya da hız sınırı açıksa denenmez.
2. Bağlantı sayısı iki katına, en çok 16'ya çıkarılır (`AUTO_MAX_CONNECTIONS`). Yeni bağlantılar işi sürenlerden böler (`Planner::grow`).
3. Hız en az 1,25 katına çıktıysa sayı kalır. Çıkmadıysa eklenenler çekilir. Hız yarının altına düştüyse sunucu sınırı da öğrenilir; çöküş 400 ms'de görülür, ölçümün bitmesi beklenmez.
4. Bulunan sayı `hosts.best_connections`'a yazılır (şema 11). Yeni indirmelerde ilk yanıttan bağlantı seçimi de bu değeri kullanır.

Yerel ölçüm: 200 MB, bağlantı başına 2 MB/sn, 150 ms gecikme: sabit 8 ile 13,0 sn; otomatikte ilk indirme 8,0 sn, aynı siteden sonraki 6,7 sn. Hattın toplamı 12 MB/sn ile sınırlıysa fark yok (10,3 sn). 8'den fazlasını cezalandıran sunucuda 150 MB'lık ilk indirme ~1,3 sn uzar, sonrakiler uzamaz. Testler: `auto_adds_connections_while_they_help`, `auto_goes_back_when_more_connections_hurt`.

Kademede sonradan açılan bağlantılar da artık eşit parça almaz, işi sürenlerden gecikmeyi sayarak böler: geç açılan ötekilerle birlikte biter (16 bağlantıda 3,76 → 3,65 sn). Daha önce 16'yı kaldırmış uzak sunucuda bağlantıların hepsi birden açılır.

### Dosya bilgisi penceresinden indirmeye geçiş

Yöneticinin aynı ağ ayarında, son başarılı aralık sorgusundaki istemci 15 saniye içinde aynı URL için bir kez kullanılabilir. Pencere kapanır veya adres değişirse arka planda dosya indirilmez. Adres eşleştirmesi için bellekte SHA-256 özeti tutulur. Özel başlıklar (User-Agent dışında), adres içinde kullanıcı bilgileri, özel sertifikalar, aynalar, elle seçilen proxy veya PAC varsa bu adım atlanır. Proxy veya arayüz için türetilmiş ağ ayarına istemci taşınmaz.

İndirme güncel boyut ve sürüm bilgilerini sunucudan yeniden alır. Önceki çerez deposu ve giriş durumu devredilmez. HTTP/1.1 sunucusunun tam bir baytlık 206 yanıtı için bağlantının serbest kalmasına en fazla 20 ms ayrılır. Yeni işçileri planlarken ilk bağlantının kurulum süresi hesaba katılır. Ölçülen ilk bayt süresi ise yeni isteğe aittir.

### İlk istek ve aynı sunucudan sonraki indirmeler

macOS'ta tarayıcı kimliği seçiliyse yönetici açılırken yerel tarayıcı sürümü arka planda okunur. Bu işlem bir sunucuya bağlanmaz. TLS 1.3 için ilk anahtar paylaşımı X25519 ile yapılır. İstemci diğer grupları da sunar ve aynı sertifika doğrulamasını kullanır.

Başarılı ve doğrudan bir indirmeden sonra bağlantı istemcisi en fazla 60 saniyeliğine aynı ağ ayarının havuzuna bırakılabilir. Havuz en fazla sekiz köken tutar. Eşleşme için protokol, sunucu ve port aynı olmalıdır. Aynı istemci bir kez alınabilir. Yeni indirme kendi çerez deposunu ve kimlik doğrulama durumunu oluşturur, güncel yanıtı tekrar ister. Gövde ve URL sorgusu havuzda saklanmaz.

Boşta kalmış HTTP/2 bağlantısında yanıt başlıkları hızla gelse bile ilk veri aktarımı yavaşlayabilir. Otomatik HTTPS indirmesinde dosya en az 4 MiB, ilk yanıt maliyeti en çok 120 ms ve ortalama hız en az 4 MiB/sn ise HTTP/2 istemcisinin havuzdaki süresi 10 saniyedir. Böylece peş peşe indirmeler aynı bağlantıyı kullanabilir. Az önce en az 16 MB taşımış bağlantıda süre 1 saniyedir (0.8.9; nedeni aşağıda). Sürenin dolması yeni bir istek başlatmaz.

Özel başlık, kullanıcı bilgisi, özel sertifika, ayna, elle seçilen proxy, PAC veya tek kullanımlık adres varsa kökenler arası karışmayı önlemek için bu aktarım yapılmaz. Ağ ayarı değişince yeni bir havuz kurulur. Tam adrese özel önizleme devri önceliklidir. Açık bağlantıda kısa süren ilk yanıtın yeni işçilerin bağlantı maliyetini olduğundan düşük göstermemesi için önceki kurulum süresi planlayıcıya aktarılır.

Boştaki TCP istemcisiyle ilk GET sırasında bağlantı yanıt gelmeden kesilirse motor, mevcut yeniden deneme hakkının ilkini 2 saniyelik bekleme olmadan kullanır. Bu davranış tek kullanımlık adresler, yeni istemciler, HTTP/3, zaman aşımı veya HTTP durum kodları için geçerli değildir. Tekrar kopma durumunda bekleme 2 saniyeden başlar. Sunucunun `Retry-After` süresi ve toplam deneme sınırı korunur.

Son hızlı otomatik HTTP/2 indirmesinin kökeni ve ortalama hızı aynı ağ ayarında en fazla 60 saniye hatırlanır. Daha yavaş bir sonuç bu sürenin dolmasını ertelemez. Tam bir ölçüm penceresinden sonra son hız örnekleri bu hızın %64'ünün altında kalıyorsa ve en az 4 MiB/sn geliyorsa ikinci bağlantı denenebilir. Bunun için ilk yanıt maliyeti en çok 120 ms olmalı, en az 4 saniyelik iş kalmalı ve önceki hıza dönebilmek deneme maliyetinden fazla süre kazandırmalıdır. Hız sınırı veya önceden öğrenilmiş tek bağlantı tercihi bu ek denemeyi engeller. Deneme hız kazandırmazsa tek işçiye dönülür.

### İlk yanıttan bağlantı seçimi

Otomatik HTTPS indirmesinde 1–4 MiB arası, sıkıştırılmamış bir HTTP/1.1 tam yanıtı çok yavaş ilerliyorsa ilk iki saniyeden sonra bir kez daha değerlendirilir. Ortalama en çok 256 KiB/sn, kalan en az 1 MiB ve tahmini süre en az 8 saniye olmalıdır. Doğrudan gelen tek bir güçlü ETag gerekir. Hız sınırı, aktif kota, beklenen özet, tek kullanımlık adres veya öğrenilmiş tek bağlantı tercihi varsa bu deneme yapılmaz.

İlk akış sürerken kalan kısım en fazla dört saniyeliğine `If-Range` ile istenir. İkinci yanıt 206 olmalı ve adres, ETag, başlangıç, bitiş, toplam boyut ve gövde uzunluğu eşleşmelidir. Yalnız eksik baytlar diske eklenir. Deneme reddedilirse ya da asıl yanıt önce biterse ikinci yanıt bırakılır. İki akışta ortak baytlar gelebilir. Bunlar ağ sayacına girer, diskte doğrulanan uzunluk ayrı tutulur. Geçici tampon en fazla 4 MiB tutar.

HTTP/1.1 üzerinde daha önce 4 MiB'a kadar sıkıştırılmamış tam yanıt dönen adresin parmak izi bağlantıyla birlikte bellekte tutulabilir. Önizleme de aynı bilgiyi sağlayabilir. Yalnızca aynı tam adreste otomatik HTTPS isteği ilk 4 MiB için açık bir bitiş gönderir. Bazı sunucular bu biçimde aralık sunarken `bytes=0-` için tüm gövdeyi döndürür. Boyut ve aralık desteği her seferinde yeni yanıttan okunur. Dosya büyüdüyse kalan aralıklar normal planlayıcıya gider.

Masaüstü ve tarayıcı uzantısı aynı `Manager` üzerinden indirme başlatır. Uzantı yakalama kararında okuduğu ayarları ve seçilen hedefi devir boyunca kullanır. Tarayıcının bildirdiği boyut, devri doğrulamak içindir. Bağlantı kararı sunucunun gerçek yanıtına dayanır. Bu seçim için ek istek yapılmaz ve kullanıcıya soru sorulmaz.

Otomatik kipte 4 MiB'a kadar tek işçi yeterlidir. Sunucu aralığı yok sayarsa gövde tek akışta okunur. Daha büyük dosyalarda aralık istenebiliyorsa `Startup` ilk işçi diske yazarken hızı ölçer. İlk HTTPS yanıtı tüm dosyayı kapsıyorsa uzantı gerçek ilerleme görülünce devri tamamlayabilir. Motor, ek aralık kabul edilene kadar ilk akıştan devam etme olanağını ayrıca korur. Sürdürme, aynalar, sıralı indirme, tek kullanımlık adresler, açıkça seçilmiş bağlantı sayıları ve öğrenilmiş sunucu sınırları mevcut yollarını kullanır.

İlk 75 ms içinde bağlantı hâlâ hızlanıyorsa bu bölüm ölçüm dışında kalabilir. İlk hız örneği 200 ms sürer veya ilk parça daha erken biterse o anda alınır. HTTPS, HTTP/2 ve HTTP/3 aktarımlarında ikinci ölçüm ilk işçi indirmeye devam ederken yapılır. Hız kararlı ve düşükse bu ölçüm en az 400 ms, diğer durumlarda en az 1 saniye sürer. Yüksek gecikmede ölçüm 2 saniyeye kadar uzayabilir. Dosya bitince zamanlayıcı beklenmez.

Bağlantı karşılaştırmasında ilk yanıt tüm dosyayı kapsıyorsa, sıralı parça düzeni dışında dosya baştan ikiye bölünmez. İkinci işçi gerektiğinde planlayıcı o anda kalan işi ölçülen hız ve bağlantı maliyetine göre paylaştırır.

Karşılaştırma için en az iki hız örneği gerekir. Akış pencereler arasında hâlâ belirgin biçimde hızlanıyorsa ilk işçi yazmaya devam eder ve karar bir sonraki ölçüme kalır. Geçici düşüşlerde erken bölmeyi önlemek için son üç örneğin en yüksek hızı kullanılır. Düşüş sürerse önceki yüksek hız hesaptan çıkar.

Akış ayrıca aynı indirmedeki iki ardışık tam pencerenin düşük olan hızını referans olarak tutar. İlk hızlanma sırasında görülen kısa sıçramalar bu hesaba girmez. Son üç örneğin en yüksek hızı bu referansın %64’ünün altına düştüyse, hız en az 4 MiB/sn ise ve kazanılabilecek süre deneme maliyetini karşılıyorsa ikinci bağlantı denenebilir. Öğrenilmiş tek bağlantı tercihi korunur. Hız sınırı açılırsa o dosyanın referansı sıfırlanır.

Saniyede en az 4 MiB gelen akışta, ek bağlantının işe yaramaması hâlinde yarım aralıkları yeniden isteme maliyeti hesaba katılır. Bu durumda veya önceki denemede tek işçi yeterliyse ek bağlantı denemek için gereken kalan süre iki katına çıkar. İkisi birlikte geçerliyse üç katına çıkar. İkinci bağlantı kurulurken birincinin tek başına ulaştığı hız, karşılaştırma için alt sınır olarak kullanılır. Bir MiB'tan az iş kaldığında veya kullanıcının hız sınırına zaten yaklaşıldığında yeni bağlantı açılmaz.

Sunucu aralıkları yok sayıyorsa ilk veri hemen bildirilir. Ara ilerleme güncellemeleri en fazla 100 ms'de bir gönderilir. Hız sınırı ve kota her veri diliminde uygulanır. Tamamlanma bildirimi bekletilmez.

- HTTPS, HTTP/2 ve HTTP/3 için tahmini kazanç, bağlantı kurma ve ölçüm maliyetini karşılamıyorsa tek işçi devam eder. Yavaşlama olursa karar yeniden değerlendirilir. Deneme anlamlıysa ikinci işçi dosyanın ayrı bir bölümünü indirir. Toplam hız en az %25 artarsa diğer kademeler denenebilir. Kazanç yoksa sayı bire geri iner. Geçici bir hız düşüşü tek başına kalıcı sunucu sınırı oluşturmaz.
- Düz HTTP/1.1 için kısa dosyalarda kalan süre, ilk yanıt süresinin üç katı veya en az yarım saniyeyle karşılaştırılır. Daha uzun işlerde mevcut kademeli açılış kullanılır. Yakın yerel kaynaklardaki 64 MiB ve üzeri aktarımlarda, hız sınırı yoksa doğrudan kademeli açılış korunur.
- `hosts.best_connections` tek işçinin yeterli olduğunu gösteriyorsa aynı sunucuda yeni denemeye başlamak için daha uzun bir kalan süre aranır. Bu tercih sunucunun reddettiği bağlantı sayısından ayrı tutulur.

HTTP/2 istemcisinin akış ve bağlantı pencereleri 8 MiB'tır. Tek işçi aynı bağlantıda art arda birden fazla aralık isteyebilir. HTTP/3'te birden fazla işçi aynı QUIC bağlantısında akış açabilir. Sayı, eşzamanlı indirme işçisi sayısıdır.

128 MiB ve üzeri aktarımlarda ilk iki bağlantı denemesi kazanç sağlamazsa, tek bağlantının hızı izlenebilir. Önceki denemede hız yarıdan fazla düştüyse tekrar denenmez. İkişer saniyelik iki ölçüm boyunca hız, önceki kararlı hızın %60’ının altında kaldığında en az 64 MiB ve tahminen 12 saniyelik iş varsa motor bir kez daha deneyebilir. Bağlantı sınırı, kullanıcı hız sınırı, kopma veya öğrenilmiş tek bağlantı tercihi bu denemeyi engeller. Ek bağlantıların yararı tekrar ölçülür.

Karar testleri `adaptive_start_uses_actual_rate_cost_and_caps`, `automatic_tls_download_uses_one_connection_when_already_fast` ve `automatic_tls_download_can_expand_or_fall_back_to_one` içindedir.

### Büyük dosyada SHA-256 ve devam kaydı

Disk yazması bir MiB sınırını geçtiğinde veya bir parça bittiğinde işçi özet okuyucusunu uyandırır. Bildirimler birleşebilir. Okuyucu her seferinde kesintisiz yazılmış kısmın sonunu planlayıcıdan veya tek akışta yazma sayacından alır. Böylece sıradaki veriyi beklerken düzenli zamanlayıcıya ihtiyaç duymaz.

Otomatik HTTPS isteğine gelen 1 MiB üzerindeki bilinen uzunlukta, sıkıştırılmamış tam yanıtta da beklenen özet yoksa bu işlem ilk denemede yapılır. Yeniden denemeden önce okuyucu durdurulur ve önceki hesap atılır. Yeni denemenin dosyası bitişte baştan doğrulanır.

Yeni aralıklı indirmelerde SHA-256, 64 MiB ve üzerindeki dosyalarda aktarım sırasında hesaplanır. Bu işlem otomatik bağlantı karşılaştırmasına uygun akışlarda ve ilk otomatik HTTPS yanıtına sığan 1 MiB üzerindeki dosyalarda da yapılır. Kullanıcı veya sunucu beklenen özeti verdiyse dosyanın tamamı bitişte okunur. Her yazma önce planlayıcıda ayrılır. Disk yazması başarılı oluncaya kadar bu alan hem özetin ilerlemesini engeller hem de devam kaydının dışında kalır. Başarısız yazma yeniden dağıtılabilir. İlerideki parçaları bellekte biriktirmeye gerek yoktur.

Kalan kısım 1 MiB veya daha küçükse özet okuyucusu aynı tampon ve imleçle bitirir. Baştan doğrulanan 1 MiB ve altı dosyalarda 64 KiB tamponla sonuna kadar okunur. İki durumda da ayrı bir okuyucu iş parçacığı açılmaz.

64 MiB ve üzerindeki dosyalarda otomatik kipte ilk yanıt 10 ms'den kısa sürüyorsa 32 MiB parçalar sırayla dağıtılır. 512 MiB ve üzerindeki dosyalarda güçlü ETag içeren HTTP/2 önbellek yanıtları ve otomatik bağlantı karşılaştırmasına uygun güçlü ETag içeren HTTPS yanıtları için parçalar 64 MiB olarak dağıtılır. Önbellek dışındaki ek istekler If-Range doğrulamasını korur. Birden fazla işçi aynı anda farklı parçaları alabilir. İkinci işçi hız kazandırmazsa kalan her kesintisiz boşluk tek istekte alınır. Kullanıcının seçtiği sıralı indirme düzeni korunur.

Özet okuyucusu 1 MiB arabellekle çalışır. Başlangıçta okuma hatası alırsa indirme sonunda dosya baştan okunur. Aktarım bitince kalan bölüm aynı dosya imlecinden okunur. Diske aktarım ve özet bitmeden dosya yayımlanmaz. Kullanıcı veya sunucu doğrulama özeti verdiyse ya da indirme sürdürülüyorsa özet son dosya üzerinden hesaplanır.

**Devam kaydı saniyede bir** arkada yazılır (`Checkpoint`). macOS'ta önce veri dosyasına yazma sırası bariyeri konur (`PartFile::order_writes`, `F_BARRIERFSYNC`): elektrik kesilirse kayıt, diske inmemiş aralığı tamam saymaz. Önceden kayıt 2 sn'de bir ve bariyersiz yazılıyordu; 2 sn'den sık kesilen indirme hiç ilerlemiyordu. Dört `kill -9` ile 1,5 GB'ta sunucudan inen toplam 2,6–3,9 kattan 1,3–1,9 kata indi; 1,5 GB/sn'de ölçülebilir maliyeti yok. Linux ve Windows'ta bariyer yoktur; orada kayıttan önce `sync_data` beklenir (aktarım beklemez, yalnız kayıt gecikir).

**Elektrik kesintisi denemeleri (2026-12-26/27).** macOS'ta kesinti benzetimdir: süren indirmenin klasörü ve kaydı APFS'te anlık kopyalanır, kopyadan devam edilir, SHA-256 karşılaştırılır.

| | Kesinti | Bozuk dosya |
|---|---:|---:|
| macOS, 0.8.4 | 6 | **4** (devam edip "tamamlandı" diyordu) |
| macOS, 0.8.5 geliştirme | 30 | 0 |
| macOS, 0.8.5 son ikili | 8 | 0 |
| Windows 11 sanal makinesi, fişi çekilir gibi kapatma, düzeltmeden önce (bitiş anında) | 2 | **2** |
| Windows, düzeltmeden sonra (ortada ve bitişte) | 6 | 0 |

Kesintiden sonra kayıttaki son noktaya dönülür; bazı turlarda 340 MB'a kadar veri yeniden indi. İçerik doğruydu. Gerçek Mac'in fişi çekilmedi.

### Önbellekten gelen parçaların sürüm denetimi

Bazı CDN'lerde ilk aralığa önbellekten yanıt gelirken `If-Range` gönderilince her parça daha uzun sürüyor. OpenCode dosyasında aynı aralığın ilk baytı koşullu istekte 462 ms, doğrudan istekte 159 ms sürdü. Akış yeni indirmelerde bu gecikmeyi azaltmak için belirli koşullarda sürümü yanıt başlıklarından denetliyor.

- İlk parça yanıtında sayısal `Age` veya `CF-Cache-Status: HIT` ve tek bir güçlü `ETag` aranır. Devam ettirilen, aynalı, tek kullanımlık olabilecek veya özel `If-Range` başlıklı indirmelerde mevcut yöntem korunur.
- Uygun sonraki parçalarda Akış yalnızca aralığı ister. Gövdeyi yazmadan önce 206 durumunu, son adresi, etiketi, toplam boyutu, tam bayt aralığını, bildirildiyse uzunluğu ve paketlemeyi denetler. Uyuşmayan parça dosyaya yazılmaz.
- Etiket eksikse yanıttan veri alınmaz. İlgili aralık yeniden dağıtılır, sonraki isteklerde `If-Range` kullanılır. Önceden yola çıkan isteklerin yanıtları ilk kurala göre denetlenmeye devam eder.

`cargo test -p akis-core --test like_browser cached_range` ile önbellek isabeti, olağan sunucu, zayıf etiket, etiketsiz yanıt, sürüm değişimi ve yanlış parça sınırı sınanır.

### Otomatik kipte erken artırma (2026-12-25)

- Hız bağlantı sayısıyla birlikte artıyorsa sunucu bağlantı başına sınırlıyordur. Bu, ilk 200 ms'lik ölçümde anlaşılır ve 16 bağlantı hemen denenir (`EARLY_CHECK`, `EARLY_SCALE`); eskiden ~1,5 sn beklenirdi. 100 MB, bağlantı başına 2 MB/sn: 4,5 → 3,6 sn.
- Deneme yalnızca en az 4 saniyesi kalan indirmede yapılır (`AUTO_MIN_LEFT`). Çok bağlantıyı cezalandıran sunucuda toparlanmak ~1 sn sürer ve kısa indirmede geri kazanılamaz (50 MB: 4,3 sn yerine 3,4 sn).
- **Windows'ta yazma:** `.part` dosyası seyrek açılır; NTFS ileri konuma yazarken aradaki boşluğu sıfırla doldurmaz, dosya iki kez yazılmaz. Dolunca seyrek işareti kalkar.
- **Windows'ta bitiş (0.8.5):** içerik diske inmeden dosya asıl adını almaz (`PartFile::finish`). 0.8.4 önce yayımlayıp yazdırmayı arkada yapıyordu; elektrik o sırada kesilince adı doğru, içi bozuk dosya kalıyordu (2/2). Bedeli: sınırsız hızda 200 MB'ta bitiş ~1 sn uzar; hızı ağın belirlediği indirmelerde fark ~0,05 sn. "Bitti" kaydı arkadan hemen kalıcılaşır (`manager/settle.rs`, `Store::settle`); o ana dek duran işaret sonraki açılışta dosyayı SHA-256 ile denetletir.
- Denendi, geri alındı: indirme sürerken arkadan diske yazdırmak. NTFS o sırada yeni yazmaları bekletir; bağlantı başına sınırlı 100 MB 5,3 sn'den 6,8 sn'ye çıktı, öbür testlerde kazanç olmadı.

### Tarayıcının indirdiği her şeyi indirmek (2026-12-25)

Chrome ile 22 alışılmadık yerel sunucuda yan yana denendi; Akış'ın takıldıkları kapatıldı (`tests/like_browser.rs`):

- **Aralıklı isteği reddeden sunucu ve boş dosya:** yoklama 400, 403, 405, 406, 416, 500 ya da 501 alırsa bir kez de aralıksız istenir.
- **Yönlendirmede verilen çerez:** yönlendirmeler `Req::send` içinde adım adım izlenir; çerez yalnızca kendi sitesine geri gider ve indirme bitince silinir (`cookies.rs`).
- **Yolda sıkıştırılan yanıt:** gzip ve deflate inerken açılır. `.gz`, `.tgz`, `.svgz` dosyalarına dokunulmaz; başlık yanlışsa içerik olduğu gibi yazılır.
- **Adlar:** cp1254, yüzde kodlu ve RFC 2047 biçimindeki `filename` değerleri okunur.
- **Tek kullanımlık adres:** sunucu ikinci isteği kabul edene kadar uzantı tarayıcıdaki kopyayı bırakmaz. Elle yapıştırılan, 2 MB'tan büyük ve ikinci isteği reddeden adres hâlâ inmez; çok bağlantıdan vazgeçmek gerekirdi.
- **İstemci hazırlığı:** Yeni, doğrudan başlatılan HTTPS indirmelerinde boş istemcinin TLS ve proxy yapılandırması ekleme kaydı yazılırken hazırlanabilir. Bu görev URL almaz ve istek göndermez. İlk anonim istek hazır istemciyi bir saniye içinde, aynı ağ ayarları altında, yalnızca bir kez alabilir. Hazırlık bitmediyse beklemez. Boştaki bağlantı ve önizleme önceliğini korur.
- **İlk akışın durması:** Otomatik kipte güçlü ETag içeren bir önbellek yanıtı en az 4 MiB veri aktardıktan sonra tek işçiyle en az 4 MiB/sn hızdan tamamen durursa ilk yeniden açma daha erken yapılabilir. Sessizlik eşiği 750 ms, ilk yanıtın sekiz katı ve daha önce görülen en uzun blok aralığının sekiz katından en büyüğüdür. Normal takılma sınırı uzatılmaz. Hız sınırı, bağlantı reddi veya önceki yeniden deneme varsa standart davranış korunur. Kalan aralık yine sürüm, adres ve boyut kontrollerinden geçer.
- **Boştaki HTTP/1.1 bağlantısı:** Aynı adresteki 4 MiB ve altındaki sıkıştırılmamış, sunucu özeti taşımayan dosyanın kayıtlı istemcisi varsa ve önceki kurulum en çok bir saniye sürmüşse sadece ilk isteğin başlıkları için 2 saniye veya önceki sürenin beş katından büyük olanı beklenir. Sorgu, tek kullanımlık adres, özel kimlik bilgileri, önizleme ve HTTP/3 devre dışıdır. Süre aşılırsa eski istemci bırakılır. Normal deneme hakkından birini kullanarak yeni istemciyle istek yenilenir. Yeni istemcide normal zaman aşımı uygulanır. Bu kısa bekleme sonraki yönlendirmelere veya gövdeye uygulanmaz.
- **İlk bağlantı:** Paylaşılabilir anonim HTTPS indirmesi boşta bir istemci bulamazsa ilk DNS/TCP/TLS kurulumuna 2 saniye tanır. Bu tek seferlik sınır isteğin gönderilmesinden önce sona erer. İlk bağlantı kurulmadan bu süre dolarsa, iki saniye zaten beklendiğinden ilk tekrar hemen yapılır. Okuma zaman aşımında ve HTTP yanıtında bu kural uygulanmaz. Sonraki bağlantıların 20 saniyelik sınırı, başlık ve veri okuma süreleri, sunucu bekleme talimatları ve deneme sayısı korunur. Tarayıcıdan gelen başlıklar (Referer, çerez) ve kullanıcının onayladığı sertifika bu yolu kapatmaz: istemci yenidir, kimlik yalnız isteğin kendisinde gider. Tek kullanımlık adres, aynalı indirme, HTTP/3 ve önizleme istekleri bu yolu kullanmaz.
- **Küçük HTTP indirmelerinde bitiş (macOS):** Yerel APFS üzerinde 16 MiB ve altındaki dosyanın verisi için önce `F_BARRIERFSYNC` çağrılır. Kalıcı yazma sırası bu sayede içerik, ardından yeni ad şeklindedir. Özet doğrulanınca geçici dosya aynı dizinde yeniden adlandırılır. Aynı aygıttaki açık dizin üzerinde `F_FULLFSYNC` tamamlanmadan başarı bildirilmez. Bariyer tek başına kalıcılık sağlamaz. Son yazma hatası indirmeye yansır. Bariyer desteklenmiyorsa veya hızlı yolun koşulları sağlanmıyorsa normal tam eşitleme yolu kullanılır. Fjall kayıtlarının `SyncAll` ayarı değişmez (0.8.8'de iki tam eşitleme örtüştürüldü: aşağıda "Eşitlemeleri örtüştürme"). Yoklama tüm dosyayı getirmişse başka bağlantı açılmaz.

Tıklamadan dosyanın hazır olmasına kadar (Chrome tek başına / uzantı ve Akış; ortanca, 5 deneme): 0,1 MB 0,22 / 0,17 sn; 2 MB 0,21 / 0,18 sn; 20 MB 0,24 / 0,24 sn; 200 MB 0,41 / 0,39 sn. Bağlantı başına 2 MB/sn sınırında 20 MB, tek deneme: 10,2 / 1,6 sn.

### Uzak sunucu: yavaş başlangıç ve kayıp (2026-12-26)

124 gerçek indirmede Akış ile Chrome arasında istatistiksel fark yoktu (67–57, iki yönlü işaret testi p = 0,42). Büyük dosyalar hattı zaten dolduruyordu. Uzak sunucudaki küçük dosyanın süresini ise bant genişliği değil, TCP'nin her gidiş dönüşte ikiye katlanan penceresi belirler; ara sıra görülen saniyelik farklar da kayıptan sonra tek paketten yeniden başlayan göndericidendir.

- **Hazır bağlantılar (`Fan`):** adres çözüldüğü hâlde ilk bağlantı 50 ms içinde kurulmazsa en çok üç boş bağlantı (yalnız TCP + TLS) daha açılır. İstek ancak boyut, güçlü ETag ve aralık desteği öğrenilince gider; gerekmezse kapanırlar. Yakın sunucuda hiç açılmaz.
- **Paylaşım kuralı (`Fan::shares`, `fan_plan`):** dosya, ölçülen hat hızı × gidiş dönüşün üç katından küçükse (`FAN_LINES`, 0.8.12'ye dek bir katı) ve bağlantı kurulumu en az 120 ms sürmüşse yavaş başlangıç bağlantılara bölünür. İlk bağlantı bir tur önde olduğu için payı daha büyüktür. Daha büyük dosyada bağlantılar son turda birlikte hattı taşırır; kayıp, kazanılan turdan pahalıdır (ripgrep, 40 ms: 0,70 → 0,96 sn olmuş, kural bu yüzden kondu).
- **Sıcak bağlantı ve dizi:** az önce bitmiş indirmeden devralınan bağlantının TCP penceresi açıktır; dosya soğuk bağlantılarla paylaşılmaz (paylaşınca art arda zlib 0,49 → 1,09 sn olmuştu). Sıcaklık yanıt süresinden anlaşılır: ilk kurulumdaki sürenin %60'ından kısa değilse sunucu bağlantıyı kapatmıştır ve dosya yine paylaşılır. 1 sn'den uzun boş kalan bağlantı açık olsa da sıcak sayılmaz (0.8.9). Aynı sunucudan süren ya da bekleyen başka indirme varsa (`DownloadOptions::series`) ilki de paylaşılmaz: paylaşılan ilk yanıt yarıda bırakıldığından HTTP/1.1'de en hızlanmış bağlantı kapanıyordu. Hazır bağlantılar iki durumda da yalnız sigortadır. Kuyruğa birlikte eklenen 8 zlib: ortanca 4,51 → 4,46, en kötü 8,88 → 4,77 sn (n=6). Bilinen bedel: aynı sunucudan 60 sn içinde tek tek eklenen küçük dosyalarda ikinci ve sonrakiler yaklaşık 0,1 sn geride (zlib 0,78 → 0,89 sn, n=12).
- **Ret:** ek istek reddedilirse kalanı açık duran ilk yanıt getirir. O yanıt bırakılmışsa indirme tek bağlantıyla baştan başlar (`fan_refused`).
- **Kuyruk sigortası (`hedge_tail`):** atanacak iş kalmadıysa ve 512 KiB'tan kısa son parça 1,25 gidiş dönüşten, 200 ms'den ve o bağlantının kendi en uzun aralığının 1,5 katından uzun susarsa boştaki açık bağlantı aynı aralığı ister. Yanıt bellekte toplanır, eksiksizse yazılır; önce bitiren kazanır.
- **Hız çökmesi (`Flow`, `race_tail`):** tek akışta tur başına yüzlerce KB'dan birkaç KB'a düşüş ayrıca izlenir; kısa kuyruğu hazır bağlantılar parça parça yarışır. Baştan beri yavaş olan sunucu çökme sayılmaz.
- **200 yanıtında kuyruk (`TailWatch`):** açık aralığa dosyanın tamamını gönderen sunucuda (SQLite) da çökme izlenir. Kalanı ikinci bağlantı ister; o da kayba uğrarsa 1,5 sn sonra bir daha (aynı anda en çok iki, toplam üç). Yineleme, o sürede bütün bağlantılardan gelen veri bir zamanlar tek turda gelenden azsa yapılır; hattı yavaş olan kullanıcıya boşa trafik üretilmez. Önceden 2. saniyede tek deneme yapılıp 4 sn sonra vazgeçiliyordu; 16 sn'lik indirmeler bundandı.
- **Susan tek akış (`guard_single`):** 3 gidiş dönüş (en az 400 ms) susan ya da 2 sn sonra hâlâ 256 KB/sn altında kalan (`slow_tail`) akışın kalanını hazır bağlantı alır.
- **Bitiş:** bütün baytlar yazılınca geri çekilme uykusundaki ya da susan işçiler beklenmez.

| Dosya | Önce | Sonra |
|---|---|---|
| zlib 1,5 MB, 210 ms (n=7) | 2,007 sn | 1,792 sn |
| Debian 63 KB, 80 ms (n=6) | 0,436 sn | 0,413 sn |
| geos 6,8 MB (n=14), en kötü deneme | 5,08 sn | 4,02 sn (ortanca aynı) |
| SQLite 2,8 MB (n=7), ortalama / en kötü | 3,71 / 8,53 sn | 2,13 / 2,53 sn (curl 2,58 / 5,56) |

- **Bodur akış (`Growth`, `stunted`):** ilk pencerede kayba uğrayan gönderici hızlanmayı erken bırakır ve saniyelerce 100–400 KB/sn'de kalır. Uzak sunucuda (ilk yanıt ≥ 60 ms) art arda üç turda hız artmıyorsa, hattın sekizde birinin altındaysa ve kalan iş 1,2 sn'den uzunsa kalanı yeni bağlantılar paylaşır. Yavaş hatta yineleme sınırlıdır: gönderilen toplam, dosyanın 1,1 katını geçmez (`a_slow_line_is_not_flooded_with_rescues`). İlk pencerede kayıp benzetimi, n=6, sn: curl kaynak kodu 1,84 4,55 1,82 4,09 3,23 1,84 → 1,12 1,81 1,68 2,37 1,82 1,76; xz 7,10 1,34 11,17 1,32 7,78 1,49 → 2,01 2,75 3,66 2,21 1,44 3,08. SQLite ve geos'ta fark yok; SQLite bir kez 5,16 sn sürdü.

Denendi, iki kez geri alındı: açık aralığa 200 dönen sunucuda (SQLite, 2,8 MB, gidiş dönüş ~155 ms) tam yanıtı paylaşmak. Üç bağlantıyla ortanca 1,83 → 2,21 sn (n=10). İzde nedeni: 684 KB'lık pay, dosyanın tamamından yalnız ~0,16 sn önce biter (yavaş başlangıçta bir tur); üç bağlantıdan biri kayba uğrayınca kazanç geri gider. Büyük `SO_RCVBUF` da fark yaratmadı.

**Tam yanıtta kurtarma (`recover_tail`):** 200 dönen sunucuda akış çökünce kalan kısım, ilk yanıt beklenirken kurulmuş boş bağlantıdan istenir. Önceden yeni bağlantı kuruluyordu; uzak sunucuda bu ~0,47 sn sürer. Test: `trickling_whole_response_is_rescued` (yeni bağlantı açılmadığını da denetler).

Testler: `tests/far_server.rs`, `planner` ve `download` birim testleri. `akis-lab`: `accept_delay` (uzak sunucu), `collapse_after` (kayıptan sonraki gönderici).

### Eşitlemeleri örtüştürme (0.8.8, macOS)

0.8.7 ile koşulan 124 karşılaştırmada kayıpların 16'sı 20 ms'nin altındaydı. İzde her indirmede yaklaşık 12 ms diske gidiyordu: kayıt eklenirken bir tam eşitleme (istek ondan sonra çıkıyordu), bitişte klasör için bir, kayıt için bir daha. Güvence aynı kaldı, bekleyiş ~4 ms'ye indi:

- **Ekleme (`Store::insert_soon`, `Store::confirm`):** kayıt işletim sistemine verilir, indirme başlar, `add` ise kayıt diske inince döner. Çağıran "eklendi" yanıtını aldığında kayıt eskisi gibi kalıcıdır. Eşitleme başarısızsa indirme durdurulur ve hata döner. Bekleyiş çalışma zamanının iş parçacığını tutmaz (`off_worker`), yoksa az önce başlatılan görev de beklerdi.
- **Bitiş (`publish_synced`, `record_device`):** dosya ile veritabanı aynı APFS aygıtındaysa klasöre yalnız `F_BARRIERFSYNC` konur. Hemen ardından "bitti" kaydının `F_FULLFSYNC`'i gelir; fcntl(2)'ye göre bu, aynı aygıtta daha önce eşitlenmiş her şeyi kalıcı yapar. "Bitti" olayı bundan önce yayımlanmaz. Başka diske inen dosyada, Yönetici dışından yapılan indirmede ve APFS olmayan yerde klasör eskisi gibi tam eşitlenir.

Debian torrent dosyası (57 KB, sıcak bağlantı, dönüşümlü): ortanca 130,8 → 120,3 ms, 30 turun 30'unda önde.

### Tam yanıtta bodur akış (0.8.8)

Açık aralığa dosyanın tamamını gönderen uzak sunucuda (SQLite) çöken akış kurtarılıyordu ama hiç hızlanmayan akış yalnız kalıyordu (4,7 sn, tek bağlantı). `Growth` artık orada da izler. Akış bodursa kalanın sonunu hazır bağlantı ister (`split_stunted`: ikisi birlikte bitecek yerden). İlk akış oraya varınca yardım akıyorsa ilk yanıt bırakılır, aynı veri ikinci kez inmez; yardım düşerse kalan kısım yeniden istenir. Sağlıklı 24 gerçek SQLite indirmesinde hiç tetiklenmedi. Testler: `a_whole_response_that_never_speeds_up_gets_help`, `a_helper_that_drops_does_not_hurt_the_file`, `a_slow_line_is_not_flooded_with_rescues`.

Denendi, geri alındı: aynı sunucuda kuyruğu (1/3, sonra 2/5) baştan, her indirmede ikinci bağlantıdan istemek. n=12+12+14: ortanca 1,81–1,84 / 1,80–1,86 sn, fark yok. İzde ikinci akış ilkinin payını yiyor: bu boyda sınır artık hattır. SQLite sunucusunun el sıkışması ayrıca bir tur uzundur (yanıtı 4096 + 98 bayt; son parça bizden onay bekler). Bu Chrome'da da böyledir, istemciden giderilemez.

### Aynı sunucudan sonraki indirme (0.8.9)

0.8.8 ile koşulan 124 karşılaştırmanın kayıplarında dört motor kusuru bulundu. Dördü de ikinci ve sonraki indirmelerdeydi:

- **Yanlış süreyle karar:** `Fan::shares`'e bu isteğin yanıt süresi değil, onun eski kurulum süresiyle büyütülmüş hâli (`ttfb`) gidiyordu. "Bağlantı sıcak mı" denetimi bu yüzden hiç tutmuyordu. Artık `answered` gidiyor.
- **Kapanmış bağlantı:** boştayken sunucunun kapattığı bağlantının ilk yanıtı üç turdur (TCP, TLS, istek); dörde bölünüyordu. Gidiş dönüş kısa sanıldığı için dosya paylaşılmıyordu.
- **Boş kalan bağlantı:** gönderici, gidiş dönüşten yaklaşık 200 ms uzun susunca penceresini küçültür (RFC 5681, 4.1). `IDLE_WINDOW` (200 ms) kadar boş kalan bağlantı hazır ama soğuk sayılır, dosya hazır bağlantılarla paylaşılır. Daha kısa boşlukta bölünmez: tek bağlantı her indirmede hızlanır, bölünen hızlanmaz.
- **Büyük aktarımdan sonra boşluk:** az önce en az 16 MB taşımış HTTP/2 bağlantısı 1 sn sonra bırakılır (`HEAVY_H2_IDLE_TTL`). Gönderici büyük penceresini boşluktan sonra birden yollayınca kayıp oluyor. Tek bir geç yanıt sunucuyu uzak gösterip bu kuralı kapatmasın diye kurulum süresi yalnız kısalır (`cold_setup`).

Dönüşümlü ölçüm, gerçek sunucular:

| Durum | 0.8.8 | 0.8.9 |
|---|---|---|
| zlib, sunucu bağlantıyı kapatmış (3,2 sn boş) | 1,97 sn | 1,76 sn |
| zlib, bağlantı açık, 0,6 sn boş | 1,51–1,91 sn | 1,32 sn |
| zlib, art arda (≤0,15 sn boş), 2. / 3. / 4. indirme | 1,51 / 1,52 / 1,60 sn | 1,71 / 1,28 / 1,07 sn |
| Node 47 MB, 3 sn boş | 4,45 sn | 4,20 sn |

Art arda indirmede ikinci dosya, oturumda hat hızı önceden öğrenilmişse 0,2 sn geç kalabilir; üçüncüden sonra toplam kısalır (dört indirme 5,98 sn, eskisi 6,56 sn).

Denendi, konmadı: küçük dosya taşımış HTTP/2 bağlantısını da 5 sn'de bırakmak (8,8 MB, 7 sn boş: 0,79 → 0,85 sn). Bölünmeyen bağlantıyı 1 sn'ye dek sıcak saymak (0,6 sn boş: 1,51 → 1,92 sn). Baştan 2 ya da 3 bağlantı (nodejs.org, curl): 8,8 MB'ta 0,858 / 0,865 / 0,891 sn, 47 MB'ta 4,17 / 4,19 / 4,23 sn; tek bağlantı en iyisi. Debian'ın 57 KB'lık dosyasında ikinci indirme 0,19 sn (Chrome 0,14): ilk indirme bağlantılara bölündüğü için hiçbirinin penceresi tam büyümüyor. Bölme ilk indirmede ~25 ms kazandırdığı için duruyor.

### Yedek bağlantı ve kayıplı yol (0.8.10)

- **Yedek bağlantı (`Network::reserve`):** uzak HTTP/1.1 sunucusunda (kurulum en az 240 ms) indirme bitince istek göndermeden tek bir bağlantı kurulur ve en çok 8 sn tutulur. Sunucu asıl bağlantıyı kapattıysa sıradaki indirme bununla başlar: üç tur yerine bir tur. zlib.net boş kalan bağlantıyı 3 sn'de, üzerinden istek geçmemiş olanı 6 ile 11 sn arasında kapatıyor. Hız sınırı açıkken, sunucu bağlantı sınırı koymuşken ya da aynı sunucudan başka indirme varken kurulmaz. Ölçülen: ilk yanıt ~645 → ~220 ms; 2,5 sn arayla inen zlib'de ortanca 3,62 → 3,21 sn (n=6, kayıplı yolda). İstemci ile yedeğin yeri birlikte taşınır (`Spare`), çünkü bölünen dosyada sıradaki indirmeye yardımcı bağlantı kalır. Test: `a_reserve_takes_over_when_the_kept_connection_is_gone`.
- **Kayıplı yolda 8 bağlantı (`REFRESH_TOTAL`, `Planner::relieve`):** 28 Aralık 2026 sabahı zlib.net'te her bağlantı ağır ama düzenli hızlanıyordu (tek bağlantı 1,5 MB'ı 6,9 sn'de getirdi; nedeni paket kaybı ya da sunucunun sınırı olabilir, ping yanıtları güvenilir ölçü çıkmadı). `curl` ile 1/2/4/8 bağlantı 6,9/5,5/5,2/2,8 sn sürdü. Akış bodur bağlantıları 1 sn'de fark ediyor ama açtığı üç taze bağlantıdan yalnız biri iş alabiliyordu, çünkü ilk yanıtı geç gelen sunucuda 256 KB'tan küçük parça bölünmüyordu. Yolun kayıplı olduğu ölçülünce sınır 64 KB'a iner ve toplam 8'e çıkılır. zlib 5,53 → 4,28 sn (n=3); SQLite, wget, Node başlıkları ve geos'ta fark yok. Test: `a_small_file_on_a_lossy_path_is_shared_by_eight`.
- **Temkinli kip artık açık bir işaret (`Planner::wary`):** önceden `steal_min >= min_split` koşulundan çıkarılıyordu. Paylaşılan küçük dosyada `min_split` 16 KB olduğundan planlayıcı kendini yanlışlıkla temkinli kipte sanıyor, boşta kalan açık bağlantılara iş bölmüyordu.
- **Kopan yardımcının yerine yenisi:** tam yanıt gönderen sunucuda (SQLite) bodur akışa yardım eden bağlantı yarıda koparsa, asıl akış yavaş ama düzenli sürdüğünde yeni yardım istenmiyordu; dosya tek yavaş akışa kalıyordu. Artık veri getirmiş bir yardımcı koparsa akış yeniden gözlenir ve gerekirse kalan bir daha bölünür (toplam en çok 3 istek; reddeden sunucuya yinelenmez). `a_helper_that_drops_does_not_hurt_the_file` tek başına 8 koşunun 5'inde 8 sn sınırını aşıyordu.
- **Öğrenilen paylaşım:** sunucunun sorunsuz kaldırdığı sayının iki katı, ikinin kuvvetine yuvarlanır (3 → 8; önceden 6). Tanınmayan sunucuda 4'te kalır: 8 hazır bağlantı SQLite'ı 1,85'ten 1,92 sn'ye çıkardı.

### Paylaşılan dosyadan sonra ısınmış bağlantılar (0.8.11)

124 karşılaştırmanın kayıpları koşula göre ayrılınca görüldü: aynı zlib dosyası hemen ardından yeniden inince Akış 1,70, Chrome 1,28 sn sürüyordu. Dosyayı 3–5 bağlantı paylaşıyor, bitince yalnız biri saklanıyordu; motor da "az önce kullanılan bağlantının penceresi büyüktür" deyip bütün dosyayı ona yüklüyordu. Oysa o bağlantı dosyanın yalnız kendi payı kadar ısınmıştı.

- **Saklama (`Finished`, `MATES_TTL`):** HTTP/1.1'de isteğini tam bitiren bütün yardımcı bağlantılar 2 sn tutulur, sonra kapatılır. Yeni bağlantı açılmaz; yalnız kullanılmış olanlar hemen kapatılmaz. Sınır, ret ya da 429 görülen sunucuda saklanmaz. Sıradaki ilk istek en çok veri taşımış olandan gider.
- **Paylaşma (`Fan::windows`, `fan_plan`, `cooled`):** dosya bir turda hatta sığan boydaysa (`Fan::shares`) hepsi birlikte taşır. Pencere, taşınan veri kadardır ve boş kalan her (gidiş dönüş + 0,2 sn) sürede yarıya iner. zlib.net'te 380 KB taşımış bağlantı 0,15 / 0,3 / 0,6 / 1,0 / 1,5 sn boşluktan sonra ilk turda 383 / 191 / 191 / 95 / 47 KB verdi. Soket tamponunu 2 MB yapmak bir şey değiştirmedi: sınırlayan alıcı değil, gönderici.
- **Ağır HTTP/2 bağlantısı (`renew_heavy`):** 16 MB'tan çok taşıyan bağlantı 1 sn sonra bırakılır. O ana dek yeni indirme gelmediyse yerine bir boş bağlantı kurulur ve 8 sn içinde kullanılmazsa bırakılır (`RENEWED_TTL`); Node dosyasında 4 sn sonraki indirmenin ilk yanıtı 80–174 yerine 22–32 ms.
- **Ölçüm** (zlib, hemen ardından, n=4): 1,70 → 0,89 sn. 3,5 sn boşluktan sonra fark yok (1,33 / 1,34): orada sunucu bağlantıları kapatmış oluyor ve altı gidiş dönüş gerekiyor; beşe inmek için sunucuda beş boş yedek tutmak gerekirdi, yapılmadı.

Testler: `mates_are_handed_over_briefly_then_dropped`, `sharing_follows_the_measured_line_and_round_trip`.

Denendi, alınmadı: 2–16 MB dosyayı baştan bölmek. n=6, ortanca / en kötü sn: wget 3,09 / 4,55 → 2,31 / 2,56, httpd 2,22 / 3,36 → 2,16 / 2,50, ama geos 3,43 / 5,11 → 4,10 / 4,77. Tek akış sorunsuzken (wget 1,76) bölmek de yavaşlatıyor (en iyisi 1,96).

**Boş bekleyen HTTP/2 bağlantısı ne kadar işe yarar?** nodejs.org, 47 MB, 28 Aralık 2026. İlk yanıt her boşlukta ~25 ms (yeni bağlantıda ~62–68), ama toplam süre başka türlü:

| Boşluk | Bekleyen bağlantı, ortanca | Yeni bağlantı, ortanca | n |
|---|---:|---:|---:|
| 5 sn | 4,14 sn | 4,24 sn | 8 |
| 8 sn | 4,12 sn | 4,24 sn | 8 |
| 11 sn | 4,34 sn | 4,16 sn | 8 |
| 12 sn, hat sessiz | 4,32 sn | 4,19 sn | 6 |
| 20 sn, hat sessiz | 4,63 sn | 4,19 sn | 6 |
| 35 sn, hat sessiz | 4,32 sn | 4,19 sn | 6 |

Süreyi 60 sn yapmak denendi, alınmadı. Hat hemen önce başka bir indirmeyle doluysa 14–33 sn beklemiş bağlantı da hızlı çıkıyor (4,11–4,20 sn); kullanıcının tıklamasından önce ise hat genelde sessizdir. Olası neden: BBR kullanan gönderici 10 sn'dir taze gecikme ölçümü yoksa 200 ms neredeyse durur (`tcp_bbr.c`). Sunucunun BBR kullandığı doğrulanmadı.

İncelendi, eklenmedi:

- **TLS 1.3 0-RTT:** 13 indirme sunucusundan ikisi (dl.google.com, download.mozilla.org) sunuyor; karşılaştırmadaki sunucuların hiçbiri sunmuyor.
- **HTTP/3:** nodejs.org ve opencode.ai bildirmiyor.
- **Hep tek bağlantı:** Node (n=14) ortalama 4,39, otomatik 4,32 sn; OpenCode (n=7) 16,53 ve 16,31 sn. Motor ek bağlantıyı hız düşünce açıyor.
- **Bitişteki ~4 ms:** dosyayı ve kaydı elektrik kesintisine karşı koruyan tek disk eşitlemesi. Dokunulmadı.

### Açık bağlantılar ve kalıcı hız düşüşü (0.8.13)

- Aynı kökene yapılan kimliksiz indirmelerde, paylaşımı başarıyla bitiren yardımcılar her birinin son veri aldığı andan itibaren iki saniyelik pencere içinde yeniden kullanılabilir. Boşta beklerken dosya verisi istenmez. Kullanıcının veya sunucunun bağlantı sınırı azalırsa en çok veri taşımış olanlar seçilir. Ana istek hazır bağlantıda önce ilerler. En az iki yardımcı son 200 ms içinde anlamlı miktarda veri taşımışsa planlayıcı önce bu bağlantıları kullanır ve gereksiz TLS kurulumlarını başlatmaz. Bu koşullar sağlanmazsa soğuk bağlantı planı korunur.
- Parça dağılımında kullanılmayacak bağlantı kurma görevleri iptal edilir. Seçilen istemciler hazır olanlardan başlayarak işçilere verilir. İstemciye ayrılmamış indirme verisi ve oturum bilgisi saklanmaz.
- `StartupRates::sustained_drop` aynı aktarımda iki tam pencerede doğrulanmış hızı esas alır. İki tam ölçüm daha bu hızın %64'ünün altında kalırsa üçüncü ölçümü beklemeden mevcut deneme maliyetini kontrol eder. Kısa duraksama, hızlanan akış, kullanıcı sınırı, öğrenilmiş tek bağlantı tercihi ve kalan sürenin kısa olması bu erken denemeyi engeller.
- Tek bağlantı baştan beri yavaşsa yalnız son iki dakikada ölçülmüş hat hızı kullanılır. İki tam pencerede de bu hızın %80’ine ulaşılamadıysa, akış hâlâ hızlanmıyorsa ve kalan süre denemeye yetiyorsa ikinci işçi denenir. Öğrenilmiş tek bağlantı tercihine ve kullanıcı sınırına uyulur. Hat hızının varsayılan tahmini bu kararı tetiklemez.
- Bu değişiklikler denetim toplamını, devam dosyasını, Fjall yazma güvencelerini ve tarayıcıdan devralma onayını değiştirmez.

### 200 dönen sunucuda paylaşma (0.8.12)

- **`Probe::whole_can_share`:** sqlite.org `bytes=0-` isteğine 200 döner, sınırlı aralığı ise verir; dosya bu yüzden hep tek akışla iniyordu. Uzak HTTP/1.1 sunucusunda tek ve güçlü ETag varsa, bağlantılar hazırsa ve paylaşmak tur kazandırıyorsa 200 yanıtı dosyanın başı sayılır. Ek istekler `If-Range` taşır; reddedilirse dosyayı ilk yanıt bitirir.
- **Devam desteği** ilk tam yanıttan çıkarılmaz. Ek istek geçerli bir 206 yanıtı verene kadar canlı durum ve sunucu kaydı desteği onaylamaz. İstenen aralık, toplam boyut, hedef ve varsa sürüm etiketi doğrulanır. Sınırlı isteğin kendisine 200 döndüyse aynı deneme tekrarlanmaz.
- **Geçici hız düşüşü** için `Growth` son üç ölçümü sabit bellekte tutar. Önceki tur hızlıysa tek bir yavaş turda ek işçi açılmaz. Kısa hız ölçümünün son yarısında hız eski zirvenin en az yarısına döndüyse dosya eski duraklama yüzünden bölünmez. Yeni veri beklenmez.
- **`FAN_EARLY`:** ötekiler ilk bağlantıdan en çok 0,4 tur önce biter. Birlikte bitince ilk yanıtın payından sonra gelen gereksiz veri onların son paketlerini düşürüyordu. Pay dosyanın hatta oranıyla ölçeklenir: hattı dolduramayan küçük dosyada (Debian, 57 KB) erken bitirmek sonraki indirmeye soğuk bağlantı bırakıyordu.
- **`fan_plan`:** kesirli tur sayısı doğrudan hesaplanır. Her olası bağlantı sayısı için 30 adımlı arama kaldırıldı. Fazladan bağlantı en az 0,2 tur kazandırmalı (`FAN_NEAR`).
- **`FAN_LINES`:** paylaşılan en büyük dosya bir gidiş dönüşte hatta sığanın üç katı (önceden bir katı). Sınırsız denendi: apache-ant'ta çok iyi, haproxy.org'da kötü (1,00 → 1,31 sn).

Ölçüm (29 Aralık 2026, 0.8.11 ile iç içe, asıl testin düzeni, Chrome'un önünde bitenler):

| | 0.8.11 | 0.8.12 |
|---|---:|---:|
| Etkilenen üç dosya, 216 çift | 165 | **180** (p = 0,03) |
| ... sqlite.org zip'i, ilk indirme | 20 / 36 | **33 / 36** |
| 124 çift, birinci yarış | **88** | 84 |
| 124 çift, ikinci yarış | 80 | **85** |

İki 124 yarışının toplamı eşit (168 / 169): etkilenen dosyalardaki kazanç, değişikliğin dokunmadığı Node ve OpenCode dosyalarındaki oynamanın içinde kayboluyor. O dosyalarda ayrıca yan etki arandı, kanıt bulunmadı (Node başlıkları, sqlite.org zip'inin ardından, 34 tur: 136 indirmenin 78'inde yeni motor yavaş, ortanca farklar birkaç ms).

**Bedeli:** sqlite.org zip'i aynı oturumda art arda inince ortanca 1,20 → 1,40 sn (216'lık ölçümde): paylaşılan ilk yanıtın bağlantısı kapanır, yalnız ötekiler kalır. Sırada aynı sunucudan başka indirme varken dosya bölünmez (`DownloadOptions::series`).

### Denendi, alınmadı (0.8.12)

**Payı biten ilk yanıtın kalanını okuyup bağlantıyı açık tutmak.** Paylaşılan ilk yanıt yarıda bırakıldığından HTTP/1.1'de penceresi en geniş bağlantı kapanıyor. Kalan (≤ 128 KB) okununca Debian'ın ikinci indirmesi 186 → 133 ms oldu, ama sonrakiler 121 → 124 ms'ye çıktı. Aynı test düzeninde, 60 çift: toplam süre %4 kısaldı, Chrome'un önünde bitenler 46'dan 43'e indi (fark gürültüden ayrılamaz). zlib'de (1 MB'a dek okununca) kazanç yok. Alınmadı.

İncelendi, eklenmedi:

- **TCP Fast Open:** altı test sunucusunda da çekirdek hiç çerez istemedi, hiç kullanılmadı.
- **TLS sertifika sıkıştırma:** sqlite.org'un el sıkışması 4.194 bayt; sunucu 4.096'sını yolluyor, kalan 98 bayt için onay bekliyor (bir tur, 155 ms). Sunucu sıkıştırmayı desteklemiyor, öteki sunucularda da tur azalmadı. TLS 1.2 aynı sayıda tur sürüyor.

### Kapanan sahibe bağlanma (0.8.12)

Akış kapanırken bağlanan ikinci süreç (tarayıcı köprüsü, `akis` komutu) iki durumda hata alıyordu; ikisi de macOS'a özgü:

- Karşı tarafı kapanmış sokette zaman aşımı ayarı `EINVAL` döner. İstek daha gönderilmediği için artık "sahibine ulaşmadı" sayılıp yeniden denenir.
- Dinleyen soket kapanırken bağlanan süreç ne yanıt ne kapanış görüyor, 10 sn bekliyordu. Artık önce soket dosyası kalkar, sıradakiler kapatılır, dinleme en son biter.

`reopening_while_the_owner_closes_never_fails` yük altında önce bazen yarı yarıya kalıyordu, düzeltmeden sonra 400 / 400 geçti.

### Tarayıcıdan devralma (0.8.6, uzantı 0.9.5)

Chrome, indirmeyi uzantıya ancak yanıt başlığını alınca bildirir. O ana dek kendi bağlantısını kurmuş, veriyi almaya başlamıştır; Akış sıfırdan bağlanır ve iki kopya kısa süre aynı hattı paylaşır.

- **Isıtma (`Manager::warm`, `Network::warm`):** dosya bağlantısına basılınca (`pointerdown`, yalnız gerçek fare olayı) sunucunun köküne TCP + TLS bağlantısı açılır, istek gönderilmez. Bağlantı 10 sn kullanılmazsa kapanır; sunucu başına 8 sn'de bir. Gizli pencerede, uzak kipte, proxy varken ve yakalama kuralından geçmeyen adreste yapılmaz. İçerik betiği site iznine bağlıdır.
- **Bekletilen indirme (`hold`, `manager/hold.rs`):** site izni varsa dosya bağlantısına tıklanınca Akış, Chrome'la aynı anda inmeye başlar; dosya asıl adını almaz. Chrome indirmeyi kendi denetiminden geçirip uzantıya bildirince (`onDeterminingFilename`) uzantı onaylar: dosya yayımlanır, Chrome'un kopyası bırakılır. Chrome engellerse, sayfa açarsa ya da 25 sn'de onay gelmezse kayıt ve yarım dosya silinir; uygulama yeniden açılınca da onaysız olan silinir. Gizli pencerede, sekmede açılabilen türlerde (PDF, video, ses) ve sayfanın kendisinin ele aldığı tıklamada başlatılmaz. Başka siteye sayfanın adresi gönderilmez. Test: `tests/hold.rs`.
- **İlk bayt haberi:** `download_state` ilk veri gelene kadar en çok 1 sn bekler (`wait_ms`); tarayıcının kopyası ~1,5 yerine ~0,9–1,0 sn'de bırakılır.

Gerçek Chrome, gerçek internet, 11 dosya × 2 tur, tıklamadan dosyanın hazır olmasına kadar. Her kol kendi oturumundaki düz Chrome ile ölçüldü:

| | Akış toplam | Chrome toplam | Akış ortanca | Chrome ortanca | Akış önde |
|---|---:|---:|---:|---:|---:|
| 0.8.4 + uzantı 0.9.3 | 122,4 sn | 77,9 sn | 4,73 | 2,05 | 2/22 |
| 0.8.5 + 0.9.4, site izni yok | 86,8 sn | 70,9 sn | 2,93 | 1,91 | 4/22 |
| 0.8.5 + 0.9.4, site izni var | 68,3 sn | 60,0 sn | 2,50 | 1,99 | 3/22 |
| 0.8.6 + 0.9.5, site izni yok (3 tur) | 104,5 sn | 84,2 sn | 2,61 | 1,95 | 7/33 |
| 0.8.6 + 0.9.5, site izni var | 57,7 sn | 84,1 sn | 2,21 | 1,86 | 12/22 |

**Önce tarayıcı (`browserFirst`, uzantı 0.9.6, Akış 0.8.7; Chromium).** Tıklamada başlatılmamış, boyu bilinen ve 32 MB'ı aşmayan dosyada hat önce yalnız Chrome'undur:

- Uzantı kaydı hemen serbest bırakır ve Chrome'un ilerleyişini izler. Chrome bitirirse dosya Akış'ın listesine alınır (`manager/adopt.rs`): özeti hesaplanır, Akış'ın klasörüne taşınır, kaydı olağan bir indirme gibi biter. Ağdan ikinci kez inmez.
- Chrome 2 sn sonra hâlâ 4 sn'den, 1 sn sonra 12 sn'den uzaksa (`stalled`) ya da bağlantısı koparsa Akış olağan yoldan devralır.
- Listeye yalnız son 2 dakikada yazılmış, boyu tutan, olağan bir dosya alınır; olmazsa dosya tarayıcıda, yerinde kalır. Test: `tests/adopt.rs`.
- Adres listede varsa Akış devralır. Chrome her indirmede kayıt yerini soruyorsa kullanıcının seçtiği dosyaya dokunulmaz ve 30 gün boyunca eski yol kullanılır.

Ölçüm (27 Aralık 2026, site izni yok, 11 dosya × 4 tur, sıra dengeli, iki sürüm dönüşümlü; Chrome 120 sn'de bitiremezse 120 sayıldı):

| | Akış toplam | Chrome toplam | Akış ortanca | Chrome ortanca | Akış önde | Ortanca fark |
|---|---:|---:|---:|---:|---:|---:|
| 0.8.6 + 0.9.5 | 197,3 sn | 665,9 sn | 2,66 | 2,05 | 18/44 | +0,33 |
| 0.8.7 + 0.9.6 | 196,0 sn | 731,1 sn | 2,80 | 2,29 | 24/44 | −0,02 |

Chrome'un 10 sn'den kısa sürdüğü 38 turda ortanca fark +0,53'ten 0,00 sn'ye indi: küçük dosyada Chrome ile eşitlik, üstünlük değil (işaret testi p = 0,65). Toplamdaki fark Chrome'un `geos`'ta (47–120 sn) takıldığı turlardandır. Bedeli: bağlantı başına hızı sınırlayan sunucuda (httpd) 0.8.6 daha hızlıydı, ortanca 2,64 / 5,89 sn; Chrome orada takılmış sayılmayacak kadar hızlıdır.

**Denendi, geri alındı: düz yarış.** İki taraf aynı anda baştan inince aynı hattı bölüşüp birbirini boğdu: SQLite 9,0 sn (düz Chrome 2,0), geos 10,0 (3,5), httpd 3,6 (1,8).

Denendi, geri alındı: tarayıcı kopyasını duraklatmak. `downloads.pause` soket tamponu (~4 MB) dolana kadar veriyi durdurmaz; HTTP/2'de iptal de yoldaki ~4 MB'ı geri çevirmez. Bilerek yapılmadı: tıklamayı Chrome'dan tümüyle almak; Güvenli Tarama denetimi atlanırdı. Bekletilen indirme bu denetimi korur.

## Hız sınırı altında (2026-12-17)

- **Sayım:** hyper okuma tamponu ~400 KB'a büyüyor. Sınır altında gelen parça saniyede ~20 dilimle, her dilim `TokenBucket`'tan geçtikten sonra sayılıp yazılır (`pace_step`). Önceden parça bütün sayılıyor, her bağlantı 400 KB önden alıyordu: 8 bağlantıda 200 KB/sn sınır 324–389 KB/sn tutuyordu. Gösterilen hız son 2 sn'den (`SpeedWindow`). Test: `tests/throttle_accuracy.rs`.
- **Ağ tarafında ilk dakikalar (çözülmedi, bilerek):** uygulama sınırı tutsa da sunucu, bağlantıların TCP alma tamponları dolana dek göndermeyi sürdürür. macOS tamponu bağlantı başına 4 MB'a kadar büyütür. Ekran denemesinde 8 bağlantıda ~12 MB birikti; sunucu tarafında dakikalık hız 367 → 260 → 198 → 232 KB/sn. Bu veri boşa gitmez, sonra kullanılır: toplam trafik artmaz, ağ birkaç MB önden gider.
  - **Denenip bırakılan:** sınır altında fazla bağlantıları bekletmek (200 KB/sn başına 2 bağlantı). Sınırdan sonraki 10 sn'de ağ tarafı bekletmeyle 902–993, bekletmesiz 1004–1121 KB/sn: fark yok. Fazlanın çoğu sınır anında yolda olan veri (ilk saniyede 5–6,5 MB). Kapanan bağlantının tamponundaki veri de çöpe gidip yeniden indiriliyor.
  - **Gerçek çözüm:** sınır varken açılan bağlantılarda küçük `SO_RCVBUF`. reqwest 0.12 ve 0.13 bunu sunmuyor; kendi bağlayıcısını (hyper-util `HttpConnector::set_recv_buffer_size`) kurmak gerekir.

## BitTorrent aktarımında beklemeler

Yeni bir eş bulunduğunda bağlantı döngüsü, son istenen parça doğrulandığında tamamlama denetimi hemen uyanır. Periyodik denetimler de sürer. İlk saniyede hızlı yanıt veren eşe gönderilen isteklerin sayısı kademeli olarak 128'e kadar çıkabilir. Eşin bildirdiği `reqq` sınırı her gönderimde geçerlidir. Son bloklar gerekirse birden çok eşten istenebilir. Tek bir eşe aynı gönderimde aynı blok iki kez atanmaz.

Her parça diske yazılmadan önce v1 veya v2 özetiyle doğrulanır. Hatalı parçaya katkıda bulunan eşleri belirlemek için blok özetleri yalnız hatalı parçada ve o parçanın karşılaştırılacak yeni kopyasında hesaplanır.

Eklenen ya da sürdürülen torrent motorun saniyelik turunu beklemez. Aynı anda 24 eş denenir (önce 8): yanıt vermeyen eş 10 sn yer tuttuğundan, listede çok ölü adres varken sağlam eşe geç sıra geliyordu.

WebSeed yanıtı geldikçe bloklara bölünür; biten parça istek sürerken doğrulanıp yazılır. Koşu 4 MiB ile başlar, 3 sn'den kısa sürerse 8 MiB'a çıkar, 12 sn'yi aşarsa 1 MiB'a kadar iner. 60 saniyelik sınır yalnız sunucunun beklettiği süreyi sayar; hız sınırı ve disk sayılmaz.

Ölçüm (2026-12-26): Debian torrenti, 20 sn'de önce 176–185 MB, sonra 204–208 MB; libtorrent 2.1.3 206 MB. İlk veri 4 sn yerine 1 sn'de. Yerelde tek eşten 1 GB: önce 2,9–3,1 sn, sonra 2,1 sn; libtorrent 3,0–3,2 sn.
