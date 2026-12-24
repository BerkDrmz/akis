# Arayüzü sadeleştirme yol haritası

Taslak, 2026-12-16. Uçtan uca denemede Akış ekranda, yeni bir kullanıcının gözüyle kullanıldı: ilk açılış, ekleme, kuyruk, zamanlama, hız sınırı ve hatalar. Aşağıdaki gözlemlerin hepsi o denemeden; adımlar ve sayılar ekranda sayıldı.

## Amaç

Akış'ı ilk kez açan biri, yardım okumadan şu işleri yapabilmeli:

- bir dosyayı indirmek,
- yarım kalanı sürdürmek,
- "gece indirsin" demek,
- "indirirken internetim yavaşlamasın" demek,
- inen dosyayı bulmak.

**İlkeler**

1. **Hiçbir özellik silinmez.** Gelişmiş özellikler yerinde kalır, yalnızca öne çıkmaz.
2. **Sık yapılan iş en çok 3 tıkta biter.** Seyrek yapılan iş en çok bir pencere derinde olur.
3. **Teknik terim ilk ekranda yer almaz.** "HTTP/1.0", "8 bağlantı", "KB/sn", "yt-dlp" gibi şeyler ancak kullanıcı "Ayrıntılar"ı açınca görünür.
4. **Ayarlar görevle anlatılır.** "Bant genişliği sınırlayıcı" yerine "İndirirken internetim yavaşlamasın" denir.

## Bugünkü durum: gözlemler

| Yer | Gözlem | Yeni kullanıcıya etkisi |
|---|---|---|
| Üst araç çubuğu | Ekle'nin yanında 9 yazısız simge var: bağlantı toplayıcı, torrent/RSS, bırakma kutusu, bağlantılar, ayarlar, ağ, yardım… Denemede doğru simgeyi bulmak için iki kez yanlış simgeye basıldı. | Hangi simgenin ne işe yaradığı bilinmiyor. |
| Ayarlar menüsü (dişli) | 19 öğe: Genel ayarlar, Hesaplar, Otomasyon/aria2/MCP, Video araçları, Uzaktan kontrol, Kural motoru, İstatistikler, Komut paleti, Tarayıcı, Bağlantılar, Ağ ve proxy, Hız sınırlayıcı, Şifreli eşitleme, WASM eklentileri, Sunucu haritası (3D), Kategoriler, Sütunlar, Zamanlayıcı, Bırakma hedefi. Pencere ekranın alt yarısındayken menü ekrana sığmıyor. | Aranan ayar bulunamıyor. |
| Ayarların dağınıklığı | Ayarlar en az 5 ayrı pencerede: Genel, Bağlantılar ve site kuralları, Ağ ve proxy, Hız sınırlayıcı, kuyruk düzenleme. | "Şu ayar nerede?" sorusu çok sık sorulur. |
| İlk açılış penceresi | Dil seçiminin hemen altında yt-dlp, FFmpeg, gallery-dl ve JavaScript çalışma zamanı soruluyor; bilgisayardaki bir program yolu da gösteriliyor. | Daha ilk ekranda teknik bir karar istendiği için kullanıcı korkuyor. |
| Kenar çubuğu | 3 süzgeç, 2 kuyruk ve 12 kategori var (Disk kalıpları, 3D ve CAD, Yapay zekâ modelleri, Torrent…); boş olanlar da hep görünüyor. | Uzun bir liste; asıl indirmeler göze girmiyor. |
| İlerleme penceresi | HTTP sürümü, sunucu gecikmesi, bağlantı haritası ve bağlantı tablosu ilk bakışta görünüyor. Kuyruk başlayınca her indirme için ayrı pencere açılıyor; denemede 3 pencere üst üste bindi. | Ekran doluyor; önemli bilgiler (kalan süre, Duraklat) kayboluyor. |
| "İndirme tamamlandı" penceresi | Sağ altta kalıyor, bitenler birikiyor ("6 indirme tamamlandı"). Tıklanınca klavye odağını alıyor: ⌘K gibi kısayollar ana pencereye gitmiyor. | Kapanmayan pencere, çalışmayan kısayol. |
| Pencere boyutu | Kuyruk düzenleme ve toplu ekleme pencereleri yarım ekran yüksekliğine sığmıyor; Kaydet ve Ekle düğmeleri ekran dışında kalıyor, kaydırma yok. | Küçük ekranda işi bitiremiyor. |
| Zamanlama | Saat, kuyruğun düzenleme penceresinde gizli. "Sonra" ile kuyruğa eklerken saat sorulmuyor. Saat kutusuna "2205" yazınca 05:00 oluyor; saat ve dakika ayrı ayrı girilmeli. | "Gece indirsin" 8 adım sürüyor. |
| Hız sınırı | Ayarlar menüsü → 12. öğe → onay kutusu → KB/sn cinsinden sayı → Kaydet. Sınır altında hız göstergesi 1,7 MB/sn ile "—" arasında gidip geliyor, kalan süre olduğundan kısa görünüyor. | Birim yabancı ve gösterge yanıltıcı; "sınır çalışmıyor" sanılıyor. |
| Hata iletileri | Toplu eklemede HTTP kapalıyken pencere uyarmadan "4 indirme ekle" diyor; ardından aynı uzun ileti üst şeritte 4 kez yan yana basılıyor. | Hata anlaşılmıyor. |
| İyi olanlar | Dosya bilgisi penceresi (ad, boyut, klasör, kategori, Sonra/Başlat), "Aynı bağlantı listede var" sorusu (açık seçenekli), "Baştan indir" düğmesi, ⌘K komut paleti ("hız" yazınca hız sınırlayıcıyı buluyor), kılavuzdaki tek tıkla ayar açan bağlantılar (`akis:general` vb.). | Bunlar korunmalı, örnek alınmalı. |

## "Ne yapmak istiyorsun?" tarifleri

Bugünkü adımlar ekranda izlendi. "Hedef" sütunu, yol haritası bittikten sonraki hâli gösteriyor.

| Ne yapmak istiyorsun? | Bugün | Hedef |
|---|---|---|
| Bir dosya indirmek | Bağlantıyı üstteki kutuya yapıştır → Enter → açılan pencerede **Başlat**. (3 adım) | Aynı. |
| Birden çok dosya indirmek | Bağlantıları boşlukla ayırıp yapıştır → **Ekle** → pencerede **N indirme ekle**. (3) | Aynı. Toplu pencere, eklenemeyecek bağlantıları eklemeden önce göstersin. |
| Gece indirsin, sabah hazır olsun | **Ne zaman** → "Sonra: Ana kuyruk" → **Ekle** → **Sonra** → kenar çubuğunda Ana kuyruğun kalemi → **Başlat**'ı işaretle → saati ve dakikayı ayrı ayrı gir → pencereyi büyüt → **Kaydet**. (8+) | Dosya bilgisi penceresinde **Ne zaman: Şimdi / Bu gece / Saat seç…** (2) |
| İndirirken internetim yavaşlamasın | Ayarlar menüsü (dişli) → **Hız sınırlayıcı ve veri kotası** → **Genel hız sınırlayıcıyı etkinleştir** → MB/sn yaz → **Kaydet ve uygula**. (5) | Alt şeritteki hız düğmesi → **Sınırsız / 1 MB/sn / 5 MB/sn / Özel…** (2) |
| Yalnızca bu indirmeyi yavaşlatmak | İlerleme penceresi → **Hız sınırı** sekmesi → MB/sn yaz → **Uygula**. (4) Sınır, f8f39d8 ile pencere açıkken de uygulanıyor. | Aynı yer, MB/sn seçenekleriyle. (2) |
| Duraklatıp sonra sürdürmek | Listede satırı seç → **Durdur**, sonra **Sürdür**; ya da ilerleme penceresinde **Duraklat**. (2) | Aynı. |
| "Dosya sunucuda değişmiş" hatası | İlerleme penceresinde **Baştan indir**. (1) | Aynı. |
| Aynı anda kaç dosya insin | Ana kuyruğun kalemi → **Aynı anda** → **Kaydet**. (3) | Kuyruk başlığında küçük sayı seçici. (2) |
| Hepsi bitince bilgisayar kapansın | Ana kuyruğun kalemi → **Kuyruk bitince** → seç → **Kaydet**. (3) | Kuyruk ▶ düğmesinin menüsünde **Bitince kapat**. (2) |
| Şifresiz (http://) bir siteden indirmek | Araç çubuğunda yazısız **Bağlantılar** simgesi → **Şifresiz HTTP ve FTP bağlantılarına izin ver**. (2, ama simgeyi bulmak zor) | Hata iletisinde **Bu siteye izin ver** düğmesi. (1) |
| Dili değiştirmek | Akış menüsü → **Ayarlar…** → **Dil**. (3) | Aynı. |
| Bitenleri listeden temizlemek | **Bitenleri kaldır**. Dosyalar diskte kalır. (1) | Aynı. |
| İnen dosyayı bulmak | "İndirme tamamlandı" penceresinde **Klasörde göster**; ya da satıra sağ tık. (1–2) | Aynı. |

## Yol haritası

Her aşama tek başına yayınlanabilir; sıra etki ve risk dengesine göre. Süreler kaba tahmin.

### Aşama 0: Yeni kullanıcıyı ilk gün yakan hatalar (1–2 gün)

- [x] Sınır altında hız ve kalan süre göstergesi son 2 sn'nin ortalaması; "—" ile gidip gelmiyor. Menü çubuğu, ilerleme penceresi ve bağlantı tablosu aynı değeri kullanıyor (2026-12-17).
- [x] Süren indirmeye sonradan verilen sınır aşılıyordu (200 KB/sn'de 358 KB/sn). Neden: hyper ~400 KB'lık parçalar veriyor, parça sınırdan önce bütün sayılıyordu; her bağlantı 400 KB önden alıyordu, bağlantı çoğaldıkça aşım büyüyordu (8 bağlantıda baştan verilen sınır da 324 KB/sn). Parça artık saniyede ~20 dilimle, her dilim sınırdan geçtikten sonra sayılıyor: 1 ve 8 bağlantıda 200–202 KB/sn (`tests/throttle_accuracy.rs`, 2026-12-17).
- [x] Toplu ekleme penceresi şifresiz (http://) bağlantıları eklemeden önce "şifresiz" etiketiyle gösteriyor, eklemeye katmıyor ve "Şifresiz bağlantılara izin ver" düğmesi sunuyor. Hata şeridi aynı nedenle düşenleri tek satırda topluyor ("4 bağlantı: …").
- [x] Uzun pencereler küçük pencerede kendi içinde kayar; kuyruk düzenleme, hız sınırlayıcı ve toplu ekleme pencerelerinin düğme satırı altta sabit kalır (yarım ekranda denendi). Başka pencerelerin düğme satırına `data-dialog-footer` eklemek yeter. Ayarlar (dişli) menüsünün taşması ayrı iş: menü bileşeni, pencere değil.
- [x] "İndirme tamamlandı" penceresi klavye odağını almıyor (klavye alamaz pencere; imleç üstüne gelince alabilir) ve imleç üstünde değilse 10 saniye sonra kendiliğinden kapanıyor. Ekranda denendi. Biten indirmeler listede kalıyor; Bildirim merkezine taşıma yapılmadı.
- [x] Dosya bilgisi penceresinde bilgi gelince odak Başlat'a geçiyor; Boşluk tuşu artık "Bir daha gösterme"yi işaretlemiyor, indirmeyi başlatıyor (ekranda denendi).
- [x] Kılavuzla PARITY E04 çelişkisi giderildi: macOS'ta uyandırma var (kuyruk penceresi → Uykudan uyandır, yönetici onayıyla), kılavuz ve sorun giderme (TR+EN) buna göre düzeltildi. Windows'ta `WakeTimerGuard` yazılı ama bağlı değil; PARITY'ye eksik olarak not edildi.

### Aşama 1: Hızlı kazanımlar (2–3 gün)

- [x] **Araç çubuğu:** Üst çubukta yalnızca bağlantı kutusu, Ekle, yazılı **Araçlar ▾** (toplu ekleme, bağlantı toplayıcı, video, BitTorrent/RSS, bırakma hedefi), yazılı **Ayarlar ▾** ve yardım kaldı; 9 yazısız simge gitti. Bağlantılar ve Ağ zaten Ayarlar menüsündeydi. Sürdür/Durdur ve Kuyruğu başlat ikinci satırda zaten yazılı. Kısayollar ve ⌘K aynı.
- [x] **İlk açılış:** Yalnızca dil, indirme klasörü (yeni; seçilen klasör hemen uygulanır ve saklanır) ve tarayıcı uzantısı (seçilen tarayıcılara Başla'da kurulur) soruluyor. Video araçları ve pano sorusu kalktı; video penceresi yt-dlp eksikse uyarıp Yardımcı Araçlar'a götürüyor.
- [x] **İlerleme penceresi:** Sade görünüm varsayılan: dosya adı, ilerleme çubuğu, inen, hız, kalan süre, Duraklat/İptal/Tepsiye gizle; sürdürülemeyen indirmede "Devam edemez" uyarısı. Bağlantı tablosu, HTTP sürümü, sunucu, Hız sınırı/Bitince sekmeleri ve "Simge durumunda başlat" katlanan **Ayrıntılar**'da (tercih hatırlanır; eski `show_tabs` bilerek okunmaz).
- [x] **Kuyruktaki indirmeler:** Çalışan bir kuyruğun başlattığı indirmeler için ilerleme penceresi kendiliğinden açılmıyor; ilerleme ana listede, istenirse satır menüsünden ya da yan panelden açılıyor. Tek indirmede "başlayınca aç" ayarı geçerli (3 indirmelik kuyrukla ekranda denendi).
- [x] **Birimler:** Hızlar her yerde MB/sn (liste, alt şerit, ilerleme penceresi, menü çubuğu, panel, istatistikler, torrent): 1'in altında iki basamak ("0,35 MB/sn"), 100 ve üstünde basamaksız. Genel sınır, saat pencereleri ve indirme başına sınır MB/sn soruyor ("1,5" ya da "1.5"); 1 MB = 1 000 000 bayt, gösterilen hızla aynı birim. KB/sn yalnızca torrent gönderme sınırında (gelişmiş) kaldı.

### Aşama 2: Ayarlar tek pencerede (3–5 gün)

- [x] Ayarlar menüsündeki 19 öğe ve ayrı pencereler, tek bir **Ayarlar** penceresinde birleşti (⌘, ya da Ayarlar ▾ → Ayarlar…). Solda bölümler ve sayfalar, sağda seçilen sayfa; eski pencereler `DialogEmbed` ile katmansız sayfa olarak çiziliyor, sayfalar tembel yükleniyor. Komut paleti, yardım bağlantıları, hata kartı ve alt şeritteki hız düğmesi ilgili sayfayı açıyor. Bölümler:
  - **Genel:** dil, görünüm, başlangıç.
  - **İndirmeler:** klasör, kategoriler, aynı anda kaç dosya, aynı bağlantı yeniden eklenince ne olacağı.
  - **Hız ve zamanlama:** hız sınırı, saat pencereleri, kota, zamanlayıcı.
  - **Tarayıcı ve video:** uzantı, yt-dlp ve diğer araçlar.
  - **Ağ ve güvenlik:** proxy, şifresiz HTTP, sertifikalar, site kuralları.
  - **Gelişmiş:** otomasyon/aria2/MCP, uzaktan kontrol, WASM, kural motoru, şifreli eşitleme, sunucu haritası, istatistikler.
- [x] Ayarlar penceresinin sol üstünde arama kutusu: sayfa adı, bölüm ve anahtar sözcüklerle (TR+EN) sayfaları süzer, açık sayfa eşleşmiyorsa ilk eşleşene geçer; sayfadaki eşleşen satırlar amber zeminle işaretlenir, ilki görünür alana kaydırılır. Eşleştirme ⌘K ile ortak (`lib/search.ts`) ve Türkçe harfleri katlar: "hiz" "Hız"ı, "baglanti" "Bağlantı"yı bulur.
- [x] Dişli menüsü kısaldı: Ayarlar…, Kategoriler…, Sütunlar…, Bırakma hedefi penceresi. Video ve BitTorrent Araçlar ▾ menüsünde, zamanlayıcı Kuyruklar menüsünde, istatistikler ve sunucu haritası Ayarlar → Gelişmiş ile ⌘K'da.

### Aşama 3: Görevden başlayan kısayollar (3–4 gün)

- [x] Dosya bilgisi ve toplu ekleme pencerelerinde **Ne zaman: Şimdi / Bu gece (02:00) / Saat seç…** seçeneği olsun; arkasında yine kuyruk zamanlaması çalışır. (2026-12-18: dosya bilgisinde bölümlü seçim, toplu eklemede "ne zaman" listesinde iki yeni seçenek; altında "Başlama: yarın 02:00" yazar. Seçilen saat için "Saat 02:00" adlı kuyruk bulunur ya da açılır, başlatma tetikleyicisi o güne kurulur; sonraki gecelerde aynı kuyruk yeniden kullanılır. `lib/when.ts`, `add/WhenPicker.tsx`.)
- [x] Alt şeritte hız düğmesi olsun: Sınırsız / 1 MB/sn / 5 MB/sn / Özel…; etkin bir sınır varsa düğme renklensin. (2026-12-18: `SpeedLimitButton`; genel sınırı değiştirir, saat pencereleri ve kota olduğu gibi kalır. Etkin sınır çekirdekteki gibi genel sınırla o saatin pencerelerinin en sıkısı; varsa düğme "En çok … MB/sn" yazar ve amber renklenir. "Saat pencereleri ve kota…" ayrıntılı pencereyi açar.)
- [x] Kuyruğun ▶ düğmesinin menüsünde "Bitince: hiçbir şey / uygulamadan çık / bilgisayarı uyut / kapat" seçilebilsin. (2026-12-18: araç çubuğundaki ▾ menüsünde ve kenar çubuğunda kuyruğa sağ tıklayınca "<kuyruk> bitince: …" alt menüsü; destekleniyorsa hazırda beklet de var, dosya açma kuyruk penceresinde kalır. Seçim yapılmışsa ▶ düğmelerinin yanında simge ve açıklama görünür. Ekranda denendi.)
- [x] Kenar çubuğunda boş kategoriler katlansın ("Diğer kategoriler (9)"). (2026-12-18: indirmesi olmayan kategoriler "Diğer kategoriler (N)" altında katlı; hiçbirinde indirme yoksa "Boş kategoriler (N)". Açık/katlı durumu hatırlanır. Seçili boş kategori, bölüm katlıyken yukarıda görünür kalır; açıkken yerinde durur, tıklanınca satır kaymaz. Ekranda denendi.)
- [x] Hata iletilerinde çözüm düğmesi olsun: HTTP reddinde "Bu siteye izin ver", 404'te "Yeni bağlantı yapıştır". (2026-12-18: hata kartında ve ekleme penceresinde "Bu siteye izin ver" yalnızca o siteye site kuralıyla izin verir, genel ayar kapalı kalır; `tests/site_http.rs`. 404'te kart zaten "Yeni bağlantı ver" sunuyordu.)

### Aşama 4: "Ne yapmak istiyorsun?" yardımı (2 gün)

- [x] Yukarıdaki tarif tablosu, kılavuzun başına ayrı bir bölüm olarak eklensin (`help/kilavuz.md`, `help/en/kilavuz.md`). (2026-12-18: "Ne yapmak istiyorsun?" `{#tarifler}`, 13 tarif, iki dilde; tablo bugünkü düğme adlarına göre güncellendi.)
- [x] Her tarifin sonunda "Bunu aç" bağlantısı olsun; `akis:` bağlantıları zaten var, tarif o ayarı ya da pencereyi doğrudan açar. (2026-12-18: paragraf sonunda "… →" bağlantısı; yeni `akis:throttle` hız sınırı sayfasını, `akis:queue` ana kuyruk penceresini açar. Ekranda denendi.)
- [x] ⌘K komut paleti tarifleri de bulsun: "gece" yazınca "Gece indirsin" tarifi, "yavaş" yazınca hız sınırı çıksın. (2026-12-18: `lib/recipes.ts`, "Nasıl yapılır" grubu; seçilince yardım o tarifin başlığına kayar ve başlığı kısa süre vurgular. Ekranda denendi.)
- [x] Yardım menüsünün en üstünde **Ne yapmak istiyorsun?** yer alsın. (2026-12-18: hem uygulama içindeki ? menüsünde hem macOS menü çubuğundaki Yardım menüsünde. Ekranda denendi.)

### Aşama 5: Sade ve gelişmiş kip (2–3 gün)

- [x] Genel ayarlarda **Gelişmiş özellikleri göster** seçeneği olsun; varsayılanı kapalı. Kapalıyken torrent/RSS, otomasyon, uzaktan kontrol, WASM, kural motoru, şifreli eşitleme, sunucu haritası ve istatistikler menülerde görünmez; açık kayıtları ve kuralları çalışmaya devam eder. (2026-12-18: `Preferences.show_advanced`, `tests/show_advanced_pref.rs`; Genel → **Menüler**. Kapalıyken Araçlar menüsünde BitTorrent, ⌘K'da 8 komut, Ayarlar'da Gelişmiş sayfaları ve satırdaki "Cihaza gönder" gizli; Ayarlar'ın altında "N gelişmiş sayfa gizli · Göster", ⌘K'da "Gelişmiş özellikleri göster". Yalnızca arayüz; arka plandaki hiçbir şey kapanmaz. Ekranda denendi.)
- [x] Bir özellik kullanıldığında (ör. torrent dosyası bırakıldığında) ilgili bölüm kendiliğinden görünür olsun. (2026-12-18: `lib/advanced.ts` açılışta, pencere öne gelince ve ilgili pencere kapanınca durum çağrılarıyla bakar: torrent ya da RSS beslemesi, açık API/aria2, eşli cihaz, kural/bildirim/antivirüs, kurulu eklenti, yapılmış eşitleme. Bırakılan .torrent dosyası artık liste dosyası sanılmıyor, BitTorrent penceresinde "Ekle" onayına sunuluyor. Ekranda denendi: eşitleme yapılınca yalnızca o sayfa göründü.)

### Aşama 6: Sade ana ekran

- [x] Varsayılan ana ekranda yalnızca bağlantı kutusu, **İndir**, **Video indir**, **Menü** ve liste var; satırdaki düğme ne yapılacağını söyler. Kenar çubuğu, kuyruklar, sütunlar ve ayrıntı paneli **Gelişmiş görünüm**'de (aynı tercih, `show_advanced`). (2026-12-24)
- [x] Boş liste ve ilk açılış penceresi Akış'ın ne işe yaradığını ve indirmenin üç yolunu anlatır; tarayıcı seçildiyse **Başla**'dan sonra kalan adımların sayfası açılır. (2026-12-24)

### Başarı ölçütü

Her aşamanın sonunda aynı uçtan uca deneme tekrarlanır ve şu işler ölçülür:

- yukarıdaki 13 tarifin adım sayısı,
- ilk açılıştan ilk indirmeye kadar geçen tık sayısı,
- yarım ekran pencerede her düğmeye ulaşılıp ulaşılamadığı.

Hedef: tariflerin hepsi en çok 3 adım; sık işlerde ayar penceresi açmak gerekmez.

**Ölçüm (2026-12-18, Aşama 0–5 sonrası, macOS hata ayıklama paketi, geçici veritabanı):**

- Tarifler: 13 tariften 12'si en çok 3 adım. "Bir dosya" 3, "Birden çok dosya" 3, "Gece indirsin" 4 (yapıştır → Enter → **Bu gece** → **Zamanla**; pencere içinde 2, hedefteki gibi), hız sınırı 2, tek indirmeyi yavaşlatmak 3 (**Ayrıntılar** → **Hız sınırı** → **1 MB/sn**), duraklat 2, "Baştan indir" 1, "Aynı anda" 2 (kuyruğa sağ tık ya da ▾ → **Aynı anda** → sayı; eskiden kuyruk penceresinde 3), "Bitince kapat" 2, şifresiz site 1, dil 3, bitenleri kaldır 1, dosyayı bulmak 1–2. Hiçbirinde ayar penceresi gerekmiyor (dil dışında).
- İlk açılıştan ilk indirmeye: 2 tık (ilk açılış penceresinde **Başla**, dosya bilgisi penceresinde **Başlat**) ve bağlantıyı yapıştırıp Enter. Bilgi alınamayan bağlantıda odak artık "Bir daha gösterme" yerine **Başlat**'ta.
- Yarım ekran: sol yarıda (~860 pt genişlik) üst şerit, araç çubuğu, **Kuyruğu başlat** ve ▾ görünüyor; üst yarıda (~500 pt yükseklik) kuyruk düzenleme (**Kaydet**), 8 bağlantılı toplu ekleme (**8 indirme ekle**, liste kayıyor) ve Ayarlar (**Kaydet ve uygula**) düğmelerine ulaşılıyor. Araç çubuğu en dar pencerede (820 pt) de taşmıyor (87c9dbd).

## Karar bekleyenler

1. ~~Yeni kurulumda varsayılan sade kip mi olsun, yoksa ilk açılışta mı sorulsun?~~ Varsayılan sade (Aşama 6).
2. Hangi özellikler "Gelişmiş" sayılsın? Önerilen liste Aşama 5'te.
3. Kuyruktaki indirmeler için ilerleme penceresi hiç açılmasın mı, yoksa yalnızca ilk indirmede mi açılsın?
4. ~~"Bu gece" kaçta başlasın? Öneri: 02:00.~~ 02:00 olarak uygulandı (25f6ef6); "Saat seç…" ile başka saat seçilebiliyor.
