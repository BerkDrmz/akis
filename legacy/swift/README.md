# Akış

Akış, macOS 14 ve üzeri için SwiftUI ve URLSession ile yazılmış bir HTTPS indirme yöneticisi. Apple Silicon ve Intel için aynı uygulama paketi kullanılabilir.

## Kullanım

1. `dist/Akis.app` paketini Finder’dan açın.
2. **Bağlantı Ekle** düğmesine basın veya **⌘N** kullanın. Her satıra bir doğrudan HTTPS bağlantısı girin.
3. Hedef klasörü seçin. Tek dosya indiriyorsanız, yayıncının beklenen SHA‑256 değerini ekleyebilirsiniz.
4. Kuyruktan duraklatın, devam ettirin, tekrar deneyin ya da tamamlanan dosyayı Finder’da gösterin. Etkin aktarım sınırını pencerenin altından 1–5 arasında ayarlayın.

Akış 0.2.0’da dosya adı, kaynak sunucu veya hedef klasöre göre arama yapabilirsiniz. Bağlantıları pencereye bırakarak forma ekleyebilir, sıradaki bir işi öne alabilir ve etkin indirmeleri kesmeden yeni işlerin başlamasını bekletebilirsiniz. Alt çubuk toplam aktarım hızını gösterir.

16 MiB ve üzeri dosyalarda, sunucu bayt aralığı ve güçlü ETag sunuyorsa Akış dosya başına en çok dört isteği paralel yürütür. Her yanıt aynı ETag ve tam bayt aralığıyla doğrulanır. Kesinti sonrası yalnızca tamamlanmamış parçalar yeniden alınır. Dosya değişirse önceki parçalar atılır. Uyumsuz sunucularda Akış doğrudan aktarıma geçer. Doğrudan aktarımın kaldığı yerden sürebilmesi, URLSession’ın geçerli devam verisi üretebilmesine bağlıdır.

Uygulama açıldığında aktifken kesilen işler duraklatılır. Bekletilmiş bir kuyruk, sırasını ve bekleme durumunu korur. Bu sürüm doğrudan HTTPS ve yerel kuyruk yönetimi kapsamındadır.

**Aktarım Ayarları → Hız Sınırı** menüsünde 256 KiB/sn ile 25 MiB/sn arasında bir sınır seçebilirsiniz. Ayarı değiştirmek için etkin işleri duraklatın veya bitmelerini bekleyin. Hız sınırı açıkken Akış aynı anda bir dosya indirir ve macOS’un libcurl aktarım kütüphanesi ortalama hızı sınırlar. Bu modda yarıda kalan aktarım baştan başlar ve bağlantı doğrudan kurulur. Sınırı kapatınca önceki paralel aktarım ayarları tekrar kullanılır.

## Otomatik yeniden deneme

Akış geçici ağ hataları ve seçili HTTP hataları için 2, 8 ve 30 saniyelik aralıklarla en çok üç kez daha dener. Sunucu `Retry-After` ile daha uzun bir süre bildirirse o süre dikkate alınır. Beş dakikadan uzun bir sunucu beklemesi o adresteki otomatik denemeleri durdurur. Bekleyen işler indirme yuvası kullanmaz. Kuyruk bekletildiğinde hazır denemeler de bekler. Tamamlanan paralel parçalar, dosyanın sürümü aynı kaldığı sürece tekrar kullanılabilir. Uygulama kapatılırsa otomatik deneme bekleyen işler duraklatılır.

## Planlama, kategoriler ve GitHub

- **Daha sonra başlat** seçeneğiyle bir veya daha çok bağlantıya tarih ve saat verin. Planlar uygulama yeniden açıldığında korunur ve bekletilmiş kuyrukta çalışmaz. Mac uyuyorsa planlar uyandıktan sonra, Akış kapalıysa Akış açıldığında tekrar değerlendirilir. Akış Mac’i kendisi uyandırmaz.
- **Dosya Türü** filtresinde belgeleri, görselleri, sesleri, videoları, arşivleri ve uygulamaları süzün. İndirme formundaki alt klasör seçeneği, bu türleri yalnızca seçtiğiniz hedefin altında ayrı klasörlere kaydeder.
- **Dosya → GitHub Sürüm Dosyaları** (⇧⌘G) herkese açık bir deponun son sürümünü veya belirli bir sürümü listeler. Hangi dosyaların kuyruğa gireceğini siz seçersiniz. GitHub API’si bir varlık için SHA‑256 yayımlıyorsa Akış o dosyanın SHA‑256 değerini tamamlanınca karşılaştırır.

Geçmişte tamamlanan bir dosyanın menüsünde **Dosya Bütünlüğünü Yeniden Doğrula** seçeneği bulunur. Akış dosyayı ağ bağlantısı kurmadan okur ve indirme sırasında tuttuğu SHA‑256 ile karşılaştırır.

## Ayna bağlantıları, bağlantı yenileme ve arşivler

- **Aynı dosya için ayna bağlantıları** seçeneğiyle ilk satıra ana HTTPS adresini, sonraki satırlara en fazla sekiz ayna girin. Bir iş oluşturulur ve yayıncının SHA‑256 değeri gerekir. Akış erişim hatasında, bir kaynak için otomatik denemeler tükendiğinde veya SHA‑256 uyuşmadığında sıradaki onaylanmış kaynağı dener. Kaynaklar arasında parçalar taşınmaz. TLS hatası ve güvenli olmayan yönlendirme kullanıcı müdahalesi bekler.
- Duraklatılmış veya başarısız bir iş için **Bağlantıyı Yenile…** yeni bir HTTPS adresi kaydeder. Eski parçalar bırakılır, varsa beklenen SHA-256 korunur. Yeni aktarım **Devam Et** ile başlar.
- Tamamlanmış ZIP, 7z, RAR, RAR5, TAR, TAR.GZ, TAR.BZ2 veya TAR.XZ dosyasının menüsünden **Arşivi Klasöre Çıkar…** komutunu seçin. Akış arşivin SHA‑256 değerini geçmiş kaydıyla karşılaştırır ve içeriği seçtiğiniz hedefte yeni bir klasöre yazar. En çok 8 GiB ve 20.000 öğe açılabilir. Şifreli öğeler, dosya bağlantıları ve hedef dışına çıkan yollar reddedilir. Çıkarılan dosyalar macOS karantina işaretiyle, çalıştırma izni kapalı olarak kaydedilir.
- **Yeni İndirme → Liste Dosyası Aç…** seçilen TXT, M3U veya M3U8 dosyasındaki en fazla 500 doğrudan HTTPS bağlantısını düzenlenebilir forma ekler. Formu onaylamadan indirme başlamaz. HLS yayın listeleri bu içe aktarma biçiminin dışındadır.

## Chrome’dan bağlantı gönderme

Akış’ta **Yardım → Chrome Kurulumu** bölümünü açın. Finder’da gösterilen `register-chrome.command` dosyası, Chrome’un kullanıcı düzeyindeki `NativeMessagingHosts` dizinine yalnızca Akış’ın yerel bağlantı köprüsünü kaydeder. Ardından Chrome’da `chrome://extensions` sayfasından **Paketlenmemiş öğe yükle** seçeneğiyle paket içindeki `AkisChrome` klasörünü yükleyin. Akış uygulama paketini başka konuma taşırsanız bağlantı dosyasını yeniden kaydedin. Akış’ın yeni bir paketini kurduğunuzda aynı uzantı kartındaki **Yeniden yükle** düğmesi Chrome’a yeni dosyaları yükletir. Chrome’da Akış uzantısının panelini açarak sağ tık kaydının hazır olup olmadığını görebilirsiniz.

Bir HTTPS dosya bağlantısına sağ tıklayıp **Akış’a gönder** seçeneğini kullanın. Uzantı yalnızca o bağlantıyı gönderir. Akış açılan formda bağlantıyı ve hedefi gösterir, indirme onaydan sonra başlar. Uzantı `contextMenus` ve `nativeMessaging` izinleriyle çalışır. Çerez, gezinme geçmişi, indirme geçmişi ve site erişimi için izin istemez. Oturum gerektiren, sayfada üretilen veya HTTPS dışındaki indirmeler için tarayıcının kendi indirme işlevi kullanılabilir.

**Yardım → Tarayıcı Kurulumu** ayrıca Microsoft Edge, Brave ve Firefox için kurulum dosyalarını gösterir. Edge ve Brave, Chrome ile aynı paketlenmemiş uzantıyı kullanır. Firefox 140 ve sonrası için ayrı geliştirme uzantısı vardır. Mozilla imzalı dağıtım bulunmadığından bu paket Firefox’ta geçici olarak yüklenir ve tarayıcı kapanınca kaldırılır. Her tarayıcı için seçilen kurulum dosyası yalnızca ilgili yerel mesajlaşma kaydını yazar. [Edge yerel mesajlaşma](https://learn.microsoft.com/en-us/microsoft-edge/extensions/developer-guide/native-messaging), [Brave kaynak kodu](https://github.com/brave/brave-core/blob/master/app/brave_main_delegate.cc), [Firefox yerel mesajlaşma](https://developer.mozilla.org/en-US/docs/Mozilla/Add-ons/WebExtensions/Native_manifests)

## Dosya ve ağ erişimi

- Bağımlılık olarak macOS sistem çerçeveleri ile sistemin libarchive ve libcurl kütüphaneleri kullanılır. Paket App Sandbox içinde çalışır, giden bağlantı yapabilir ve kullanıcının sistem panelinden seçtiği klasöre yazabilir.
- Her aktarım HTTPS kullanır. HTTPS dışına yönlendirmeler reddedilir ve sertifika doğrulamasını macOS yapar. Oturum çerez veya kimlik bilgisi deposu kullanmaz. Akış telemetri veya otomatik güncelleyici içermez. Chrome köprüsü pakete dahildir ve ağ yetkisi olmayan ayrı bir App Sandbox içinde çalışır.
- Son dosya hedef klasöre taşınmadan önce SHA‑256 hesaplanır ve verilmişse beklenen değerle karşılaştırılır. macOS karantina işareti korunur. Aynı adlı dosya varsa numaralı bir ad seçilir.
- İndirme adresleri ve devam bilgisi yerel uygulama kapsayıcısında tutulur. Süreli erişim bağlantılarının sorgu parametreleri de yerel geçmişte kalır. Geçmişten bir kaydı kaldırmak, hedefteki dosyayı silmez.

## Derleme

Swift 6 içeren Xcode araçlarıyla:

```sh
swift test
./build-app.sh --universal
open dist/Akis.app
```

`--universal` olmadan yalnızca mevcut Mac mimarisi derlenir. Betik varsayılan olarak yerel ad hoc imza kullanır. Developer ID imzası için `AKIS_SIGNING_IDENTITY` ayarlanabilir. Oluşturulan yerel paket Apple noter onayından geçirilmemiştir.

## Mister Download Manager v0.5.2 incelemesi

İncelenen sürümün kaynak etiketi `605a0c74e50361afe77bf1721d7172636bd5c57e`. Apple Silicon DMG’nin SHA‑256 değeri `0217160ba08f56c5dad07642508828f259fcc283ed0b930514af712cf01aeea6`. Değer GitHub varlık metadatası ve yayımlanan checksum listesiyle eşleşti. Ayrık PGP imzası bağımsız olarak doğrulanmadı. [Sürüm ve varlıklar](https://github.com/anefzaoui/misterdownloadmanager/releases/tag/v0.5.2)

| Bulgu | Dayanak |
| --- | --- |
| Ana uygulama ad hoc imzalı. | `codesign` paket bütünlüğünü doğruladı, Team ID bulunmadı. Yerel `spctl` değerlendirmesi paketi reddetti. Uygulama ve DMG’de stapled noter bileti bulunmadı. Yayın notları macOS paketlerini deneysel olarak işaretliyor. [Yayın notları](https://github.com/anefzaoui/misterdownloadmanager/releases/tag/v0.5.2) |
| Safari uzantısı ile ayrı CLI, MCP ve native messaging yardımcıları bulunuyor. | DMG’deki paket envanteri ve imza bilgileri. Ana uygulamanın imzasında App Sandbox yetkisi bulunmadı. Safari uzantısında sandbox, giden bağlantı ve uygulamanın kendi destek dizinine yazma istisnası görüldü. [Paketleme betiği](https://github.com/anefzaoui/misterdownloadmanager/blob/605a0c74e50361afe77bf1721d7172636bd5c57e/tools/installer/build-macos.sh) |
| Tarayıcıdan aktarılan indirmeler oturum çerezlerini de içerebiliyor. | Uzantı kaynak kodunda geniş site erişimi, çerez izni ve native host mesajı var. Ghidra 12.1.4, DMG’deki arm64 `misterdownloadmanager-nmhost` içinde çerez ve native messaging dizgelerini, ayrıca `0x100025174` yordamındaki `127.0.0.1` adresine `connect` çağrısını gösterdi. Kaynak kodu loopback üzerinde belirteçli IPC kullanıyor. [Uzantı manifesti](https://github.com/anefzaoui/misterdownloadmanager/blob/605a0c74e50361afe77bf1721d7172636bd5c57e/extension/manifest.json), [Çerez aktarımı](https://github.com/anefzaoui/misterdownloadmanager/blob/605a0c74e50361afe77bf1721d7172636bd5c57e/extension/background.js#L975), [IPC](https://github.com/anefzaoui/misterdownloadmanager/blob/605a0c74e50361afe77bf1721d7172636bd5c57e/crates/ipc/src/lib.rs#L350) |
| yt-dlp kurulumu ek bir güven zinciri oluşturuyor. | macOS kaynak kodu harici yardımcı arşivinin imzalı checksum listesine göre kontrol edilmesini, ardından açılan yardımcı dosyalardan karantina işaretinin kaldırılmasını tarif ediyor. [macOS yardımcı kurulumu](https://github.com/anefzaoui/misterdownloadmanager/blob/605a0c74e50361afe77bf1721d7172636bd5c57e/crates/tools/src/macos.rs#L1-L14) |

Ghidra’da incelenen yardımcı SHA‑256 değeri `58efda631d2490df3e90ba8ba7ff362760a306919e4d74599de310f36e9e8035`. Ghidra üzerinden REA inceleme kayıtları `ev_c82cb10c665b69d15acc808a3c3e9c221257ed96e4407ff6de0efdd2a74dfed3` (Mach-O), `ev_4df0ac8ae4068de73e87869c07f6597f06555b210389bc6ea0b841b1d6910884` (dizgeler) ve `ev_1dade2463a0ac10202bfc39819fd5b02aafe264c039e2189b27049036c656645` (decompile).

İkinci statik geçişte GitHub üzerinden 202 uygulama, uzantı ve paketleme dosyası yaygın madenci adları ve protokol işaretleri için tarandı. Bu sınırlı aramada madenci göstergesi eşleşmedi. macOS `LaunchAgents` referansı, varsayılanı kapalı olan oturum açılışında başlatma ayarına bağlanıyor. [Başlangıç ayarı](https://github.com/anefzaoui/misterdownloadmanager/blob/605a0c74e50361afe77bf1721d7172636bd5c57e/crates/app/src/settings.rs#L376), [Ayarın uygulanması](https://github.com/anefzaoui/misterdownloadmanager/blob/605a0c74e50361afe77bf1721d7172636bd5c57e/crates/app/src/app.rs#L4705)

İnceleme, kaynak kodu ve Apple Silicon paketinin statik kanıtıyla sınırlı. Üçüncü taraf uygulama çalıştırılmadı. Çalışma zamanı ağ trafiği, bağımlılıkların tamamı ve kaynakla paket arasında yeniden üretilebilir derleme eşitliği doğrulanmadı.


### Ana macOS ikilisi

REA, DMG envanterinde ana Mach-O, CLI, MCP, native messaging yardımcısı ve Safari uzantısını doğruladı. Paket envanteri kaydı `ev_5fac38dd96ca626e9f30da3fda24e52d71096626f8a9c5fe91c31278e10d259a`. Ana ikilinin SHA-256 değeri `e1f2c91c34002c359c4b1c0370f0507644d1979241788f709d20ee485711cf26`.

Ghidra 12.1.4 ile ana ikilinin ARM64 Mach-O belleğinde `scheduler` (`0x1011ff07d`), `yt-dlp` (`0x1012034be`), `gallery-dl` (`0x1013922ea`), `magnet:` (`0x10189fa1a`) ve `remote_on` (`0x1011ffb9c`) dizgeleri bulundu. Ana ikilinin REA üzerinden tam Ghidra analizi zaman aşımına uğradı. Doğrudan Ghidra testi, bu dizgilerin yüklü imajda bulunduğunu gösterir. İşlevlerin macOS çalışma zamanı davranışı ölçülmedi.

### macOS özellik karşılaştırması

Akış 0.7.0, doğrudan HTTPS indirmeleri, parçalı aktarım ve kesinti kurtarma, hız sınırı, kullanıcı onaylı sağ tık aktarımı, bir seferlik indirme planları, dosya kategorileri, GitHub sürüm dosyası seçimi, ayna adresleri, bağlantı yenileme, arşiv çıkarma ve yerel bağlantı listelerini açma özelliklerini sunuyor. Kapsam farkları arasında web sayfalarından medya ve galeri çıkarma, HLS, torrent, Safari, otomatik yakalama, uyandırma zamanlaması, uzaktan yönetim ve CLI/MCP bulunuyor. Aynı koşullarda iki uygulamanın hız karşılaştırması yapılmadı. [Mister Download Manager özellikleri](https://github.com/anefzaoui/misterdownloadmanager#what-it-does)
