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

- `reqwest` (hyper tabanlı) + `rustls`; HTTP/1.1 ve HTTP/2 ALPN ile seçilir. HTTP/3 (`quinn` + `h3`) M4'te.
- Sunucu profili (bağlantı sınırı, TTFB, protokol, range desteği) `state` içinde saklanır; 10 dakikada sönümlenir.
- `429` / `503` ve `Retry-After` uyulur; site başına üstel geri çekilme.
- Şifresiz `http://` ve HTTPS'ten HTTP'ye yönlendirme **varsayılan kapalı** (ürün kararı); açıldığında indirme kaydında işaretlenir.

## Depolama (`akis_core::storage`)

- Geçici dosya: hedef klasörde `<ad>.akis.part`; durum SQLite'ta.
- Konumlu yazma (`pwrite` / `seek_write`); önceden ayırma: macOS `F_PREALLOCATE`, Linux `fallocate`, Windows `SetEndOfFile` (+ isteğe bağlı `SetFileValidData`).
- Devam ederken `If-Range` + ETag/Last-Modified; uyuşmazlıkta tamamlanan parçalar atılır.
- Yayımlama: SHA-256 doğrulaması → aynı ad varsa numaralı ad → atomik `rename` → kaynak etiketi.

## Ölçüm

Benchmark senaryoları `MDM-GELISTIRME-PROMPTU.md` §11'deki 7 senaryodur; `crates/akis-lab` test sunucusu hata enjeksiyonuyla bunları üretir (M1).

## İlk uygulamadan çıkan dersler (0.8.0-dev)

- **Hızı ölçülmemiş segment bölünmez.** İlk sürümde yanıtı henüz gelmemiş segmentler "sonsuz süre" sayılıp bölündü; yolda olan veri boşa gitti (yerel testte %7–10 fazla indirme). Artık hız ilk bayttan itibaren en az 250 ms ölçülür, ölçülmemiş segment aday olmaz; boştaki bağlantı 150 ms aralıkla yeniden bakar.
- **Koruma payı hıza bağlıdır:** `max(256 KiB, hız × 0,3 sn)`. Kalan süresi 1,5 sn'den kısa segment bölünmez.
- **Her işçinin kendi istemcisi var.** Ortak `reqwest::Client` HTTP/2'de bütün aralıkları tek TCP bağlantısında çokluyordu. kernel.org (Fastly) üzerinde 134,7 MB: ortak istemci 60,4 sn, işçi başına istemci 51,9 sn; aynı hatta curl 60 sn'de 104,6 MB.
- **Aralık desteklemeyen sunucuda yoklama yanıtı atılmaz;** 200 dönen yoklamanın gövdesi tek akış olarak okunur, ikinci istek açılmaz.
- Ölçümler: `crates/akis-core/tests/engine.rs` (yerel `akis-lab`), fazla indirme hızlı hatta %0, eşit olmayan hızlarda %0,1.
