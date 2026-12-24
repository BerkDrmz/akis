# Sorun giderme

Akış'ta karşılaşabileceğiniz sorunlar ve ne yapabileceğiniz. Bu metin uygulamada da gösterilir; `akis:` ile başlayan bağlantılar orada ilgili pencereyi açan düğmelerdir.

## İndirme hata verdi {#hata}

Bir indirme durunca listede kırmızı simgeyle görünür. Seçince sağdaki panelde **Ne oldu** kartı nedenini sade bir dille yazar ve düzeltme düğmeleri sunar: yeniden deneme, yeni bağlantı verme, site girişi, sertifikaya bakma gibi.

1. Kartın önerdiği ilk düğmeyi deneyin; çoğu sorun orada biter.
2. Sorun ağdaysa (site adı bulunamadı, zaman aşımı, bağlantı kesildi) **Bağlantıyı sına** her adımı ayrı dener: ad çözme, bağlantı, şifreli bağlantı, sunucunun yanıtı. Hangi adımın düştüğünü gösterir.
3. Kartın altındaki **Ayrıntı** sunucunun ya da sistemin verdiği özgün iletiyi gösterir; yardım isterken bunu paylaşın.
4. Adres şifresizse (`http://`) Akış onu kullanmaz. Siteye güveniyorsanız kartta **Bu siteye izin ver** yalnızca o site için izin verir ve indirmeyi yeniden dener; genel ayar kapalı kalır. Ekleme penceresinde de aynı düğme var. İzni **Ayarlar → Bağlantılar**'daki site kuralından geri alırsınız.
5. Akış'ın kendisi beklenmedik bir şey yaptıysa günlük dosyasına bakın. Günlükte adreslerin yalnızca sunucu adı yazılır; parola ve dosya adı yazılmaz.

[Bağlantıyı sına](akis:diagnose) [Günlüğü göster](akis:logs)

### Akış çöktü ya da dondu

Akış çöktüğünde, kendi içinde bir hataya düştüğünde ya da 8 saniye yanıt vermediğinde bir rapor yazar ve bir sonraki açılışta size gösterir. Rapor yalnızca bu bilgisayarda durur; içeriğini görüp isterseniz gönderirsiniz. Eski raporlar **Genel → Günlük ve sorun raporları**nda durur.

[Genel ayarlar](akis:general)

## Video inmiyor {#video}

1. **Araçları güncelleyin.** Video siteleri sık değişir; eski yt-dlp çalışmaz olur. **Video araçları**nda **Hepsini güncelle**'ye basıp yeniden deneyin.
2. **Site oturum istiyorsa** (gizli, yaş sınırlı ya da üyelere özel video, "bot olmadığınızı doğrulayın" uyarısı) indirmede **Video seçenekleri**ni açın ve o sitede oturumunuzun açık olduğu tarayıcıyı seçin. Çerezler yalnızca indirirken okunur, Akış'ta saklanmaz.
3. **Yalnızca düşük kalite görünüyorsa** FFmpeg ya da Deno eksiktir: siteler yüksek kalitede görüntüyle sesi ayrı verir, FFmpeg bunları birleştirir.
4. **Video açık değil** yazıyorsa sayfayı tarayıcıda açın. Orada da oynamıyorsa video kaldırılmış ya da bulunduğunuz yerde kapatılmıştır.
5. DRM ile korunan içerikler (Netflix, Disney+ gibi) indirilmez.

[Video araçları](akis:tools)

## Resim galerisi inmiyor {#galeri}

1. **Site oturum istiyorsa** (Pixiv, Instagram, X ve gizli albümler) indirmede **Galeri seçenekleri**ni açın, **Daha fazla seçenek**ten o sitede oturumunuzun açık olduğu tarayıcıyı seçin. Çerezler yalnızca indirirken okunur, Akış'ta saklanmaz.
2. **Resim bulunamadıysa** adresin albüm, profil ya da gönderi sayfası olduğuna bakın. Sayfa tarayıcıda da açılmıyorsa galeri kaldırılmış ya da gizlenmiştir.
3. **Bazı resimler alınamadıysa** yeniden deneyin; inenler yeniden indirilmez, yalnızca eksikler istenir.
4. **"Site dinleniyor" yazıyorsa** bir şey yapmanız gerekmez. Site çok sık istek aldığını söylemiştir (Wikimedia Commons gibi); Akış sitenin istediği kadar bekler, sonra resimleri tek tek alarak kendiliğinden sürer.
5. **Site eskiden çalışıyordu, artık çalışmıyorsa** gallery-dl'i güncelleyin: **Araçlar** sekmesinde **Hepsini güncelle**.

[Araçlar](akis:tools)

## İnen dosya bozuk ya da açılmıyor {#hasarli}

1. Dosyanın üzerinde sağ tıklayıp **Sağlamayı doğrula…** seçin. Sunucu bir özet (MD5, SHA-256…) bildirdiyse Akış indirme bitince kendiliğinden karşılaştırır; **Özet uyuşmuyor** yazıyorsa dosya bozuk inmiştir. Sitede yayımlanan özeti de oraya yapıştırıp karşılaştırabilirsiniz.
2. Özet tutmuyorsa açmadan önce **Baştan indir** ile yeniden indirin.
3. Dosya çok küçükse ya da açılınca bir web sayfası görünüyorsa site dosya yerine bir giriş sayfası göndermiş olabilir. Site girişi ekleyin ya da sayfadan yeni bir bağlantı kopyalayın.
4. Antivirüs dosyayı indirilirken ya da hemen sonra değiştirmiş veya karantinaya almış olabilir; antivirüsün geçmişine bakın.
5. Dış diskte ya da ağ sürücüsündeyse dosyayı bilgisayarın kendi diskine taşıyıp yeniden deneyin.

## İndirme baştan başladı ya da kaldığı yerden sürmüyor {#bastan}

Akış bir indirmeyi kendiliğinden baştan başlatmaz; eldeki kısmı silmek her zaman sizin **Baştan indir** demenizle olur. Kaldığı yerden süremediğinde nedenini yazar:

- **Dosya sunucuda değişmiş:** İndirme sürerken sunucudaki dosya yenilenmiş. Eski parçalarla yenisini birleştirmek bozuk dosya verir. Akış eldeki kısmı saklar ve durur; yeni sürümü istiyorsanız baştan indirin.
- **Bağlantının süresi dolmuş:** Bazı siteler indirme bağlantısını birkaç saatte geçersiz kılar. Sayfaya dönüp bağlantıyı yeniden kopyalayın ve **Yeni bağlantı ver** ile yapıştırın. Akış yeni bağlantının aynı dosyayı verdiğini doğrular ve kaldığı yerden sürer.
- **Sunucu parça göndermiyor:** Bazı sunucular dosyayı yalnızca baştan sona tek parça verir. Böyle bir indirme duraklatılırsa ya da bağlantı koparsa kaldığı yerden süremez. **Bağlantılar ve site kuralları** penceresi bu sunucuları "parça göndermiyor" diye gösterir. Bu tür indirmeleri duraklatmayın.
- **Sunucu parçalı indirmeyi bozuyor:** İndirmenin bağlantı ayarlarında bağlantı sayısını 1'e indirin.

Sunucudaki dosyanın yalnızca tarihi değişip içeriği aynı kalıyorsa (bazı aynalar böyledir), **Bağlantılar ve site kuralları**ndaki "Sürdürürken yalnızca değişiklik tarihi farklıysa dosyayı aynı say" seçeneği yardımcı olur.

[Bağlantılar ve site kuralları](akis:connections)

## İndirme yavaş {#yavas}

1. Aynı dosyayı tarayıcıda da deneyin. Orada da yavaşsa sınır büyük olasılıkla sunucuda ya da bağlantınızdadır.
2. Akış bir dosyayı aynı anda birden çok bağlantıyla indirir (varsayılan 8). Bazı sunucular kişi başına bağlantıyı sınırlar; Akış bunu fark edince kendiliğinden azaltır. Sürekli kopan ya da "çok fazla istek" diyen bir sitede bağlantı sayısını site kuralıyla düşürün; tek tek hızlı ama toplamda yavaş bir sitede artırmayı deneyin.
3. VPN ya da proxy kullanıyorsanız hızı onlar belirler. **Ağ ayarları**ndan hangi proxy'nin ve hangi ağ bağdaştırıcısının kullanıldığına bakın.
4. Kablosuz ağda modeme yaklaşın ya da kablo kullanın.
5. Hedef klasör yavaş bir USB bellekte ya da ağ sürücüsündeyse disk yetişemeyebilir; önce bilgisayarın kendi diskine indirin.
6. Antivirüs her yazılan parçayı tarıyorsa hız düşer.
7. Aynı anda çok indirme varsa bant genişliğini paylaşırlar; kuyruğun **Aynı anda** sayısını azaltın.

[Bağlantılar ve site kuralları](akis:connections) [Ağ ayarları](akis:network) [Bağlantıyı sına](akis:diagnose)

## Tarayıcıdaki indirmeleri yakalamıyor {#tarayici}

Uzantı Chromium tarayıcılarında (Chrome, Edge, Brave, Opera, Vivaldi…), Firefox'ta ve Safari'de çalışır. Firefox kapanınca uzantı kalkar; Safari'de **Safari → Ayarlar → Uzantılar**'da Akış işaretli ve bütün sitelere izinli olmalıdır. Yakalama çalışmıyorsa:

1. **Ayarlar → Tarayıcı ve video → Tarayıcı uzantısı** sayfasında tarayıcınızın yanında **Bağlı** yazdığına bakın. **Uzantı bekleniyor** yazıyorsa ekrandaki adımları tamamlayın; sorun sürerse **Test ve Onarım** sekmesindeki denetimi çalıştırın.
2. Uzantı panelinde **Ayarlar → Dosyaları Akış indirsin** ve **Bu sayfa** altındaki site anahtarının açık olduğunu kontrol edin.
3. Dosya uzantısı yakalama listesinde değilse, boyut en küçük sınırın altındaysa ya da tıklarken **Alt/Option** basılı tuttuysanız Akış indirmeyi bilinçli olarak tarayıcıda bırakır (nedeni uzantı panelindeki **Son kararlar**da yazar).
4. Oturum açılan sitelerdeki dosyalar tarayıcıda kalıyorsa uzantı panelinde **Ayarlar → Oturum açtığım sitelerden de indir**'i açın.
5. Linux'ta Snap/Flatpak tarayıcıları sanal alan kısıtı nedeniyle yerel sokete erişemeyebilir; bu durumda **Genel → Panoyu izle** veya sürükle-bırak kullanabilirsiniz.

[Genel ayarlar](akis:general)

## Zamanlanmış kuyruk çalışmadı {#zamanlayici}

1. Akış o saatte açık olmalı. Pencereyi kapatınca Akış'ın sürmesi için **Genel → Pencere kapatılınca menü çubuğunda sürsün** (Windows ve Linux'ta bildirim alanı) açık olsun. Bilgisayar her açıldığında çalışması için **Oturum açılınca başlat**ı da açın.
2. Bilgisayar o saatte uykudaysa kuyruk başlamaz. macOS'ta kuyruk penceresindeki **Uykudan uyandır → Ayarla…** ile bilgisayar kuyruktan 1 dakika önce uyanır (başlama saati kaydedildikten sonra görünür; yönetici onayı ister). Windows'ta onay istenmez, ama uyandırma için Akış açık kalmalı (tepside de olur) ve güç seçeneklerinde "Uyandırma zamanlayıcılarına izin ver" açık olmalıdır. Kuyruk sürerken ise bilgisayarı uyanık tutar.
3. Kuyruğun zamanlamasında günlerin ve saatin doğru seçildiğine, kuyrukta bekleyen indirme olduğuna bakın.
4. Bilgisayarın saati ve saat dilimi doğru olmalı.
5. macOS'ta oturum açılışında başlatma için Sistem Ayarları'nda Akış'a izin verilmiş olmalı; Genel penceresi izin bekliyorsa bunu söyler.

[Genel ayarlar](akis:general) [Saat ayarları](akis:clock)

## Magnet ve torrent {#magnet}

Akış, `magnet:?` bağlantıları ve `.torrent` dosyalarını **BitTorrent ve RSS** penceresinden indirir (gelişmiş görünümde **Araçlar → BitTorrent, Magnet ve RSS** ya da adres kutusuna `magnet:?` yapıştırma). Magnet yavaş kalıyorsa:

1. **BitTorrent → Ayarlar ve Güvenlik** sekmesinde **DHT** ve **gelen bağlantı** seçeneklerinin gereksiz yere kapalı olmadığını kontrol edin. Magnet uzun süre "Üst veri aranıyor" diyorsa henüz dosya listesini verecek bir eş bulunamamıştır; DHT açık değilse yalnızca tracker'lara bakılır.
2. Torrent için SOCKS5 proxy girdiyseniz (ya da genel proxy SOCKS ise) eşlere yalnızca proxy üzerinden bağlanılır; gerçek adresiniz sızmasın diye DHT, UDP tracker ve gelen bağlantılar kapanır. Bu, bulunan eş sayısını azaltır.
3. **Tracker'lar** sekmesinden güncel bir tracker ekleyin veya **Yeniden duyur** düğmesine basın.
4. IP engel listesi (blocklist) etkinse hedefin yanlışlıkla engellenmediğinden emin olun.
5. Video dosyasını indirilirken izlemek için **Sıralı indirme**yi açın (ilk ve son parça önceliklendirilir).
6. Debrid hesabınız varsa magnet'i **Hesaplar → Debrid** üzerinden bulut sunucuya da gönderebilirsiniz.

## Akış çok bellek kullanıyor {#bellek}

- Akış'ın arayüzü ayrı süreçlerde çalışır (macOS'ta adı "Web" ile başlayan WebKit süreçleri, Windows'ta "WebView2"). Etkinlik Monitörü ya da Görev Yöneticisi bunları ayrı satırlarda gösterir; toplamı birlikte değerlendirin. Akış ayrıca çökme izleyicisi için ~10 MB'lık küçük bir süreç çalıştırır.
- Pencere 5 dakika gizli kalırsa Akış arayüzü kapatıp belleğini sisteme geri verir; indirmeler, kuyruklar ve zamanlayıcı sürer. Pencereyi açınca kaldığınız yerden gelir.
- Listede on binlerce bitmiş indirme varsa **Bitenleri kaldır** listeyi hafifletir; dosyalar diskte kalır.
- Çok sayıda indirme aynı anda sürüyorsa her biri bellek kullanır; kuyruğun **Aynı anda** sayısını azaltın.

## Pencere boş, titriyor ya da yazılar bulanık {#cizim}

- **Boş ya da titreyen pencere (Windows, Linux):** Bazı ekran kartı sürücüleri arayüzün çizimini bozar. **Genel → Çizim → Grafik hızlandırmayı kullan** kutusunu kaldırıp Akış'ı yeniden başlatın. Art arda iki açılış arayüz çizilemeden kapanırsa Akış bunu kendisi yapar. Ekran kartı olmayan bilgisayarlarda (sanal makine, uzak masaüstü) arayüz yazılımsal çizilir; Akış saydamlığı ve canlandırmaları azaltarak işlemciyi korur.
- **Bulanık yazılar (Windows):** Ayarlar → Sistem → Ekran'da ölçeği değiştirdikten sonra bulanıklık kalırsa oturumu kapatıp yeniden açın. Akış'ın uyumluluk ayarlarında "yüksek DPI" ayarını değiştirmeyin.
- **Bulanık yazılar (Linux):** Kesirli ölçeklemede (%125, %150) bazı masaüstleri X11 uygulamalarını büyütürken bulanıklaştırır. Wayland oturumunda Akış'ı `GDK_BACKEND=wayland` ile başlatmayı deneyin.
- **macOS:** Çizimi sistem yönetir. Pencere boş kalırsa Akış'tan çıkıp yeniden açın; sürerse sorun raporu gönderin.

[Genel ayarlar](akis:general)

## Antivirüs ya da sistem uyarısı {#antivirus}

### Kurarken ya da ilk açılışta

Bu Akış sürümü henüz bir geliştirici sertifikasıyla imzalanmadı; sistemler bu yüzden uyarır.

- **Windows:** "Windows kişisel bilgisayarınızı korudu" (SmartScreen) penceresi çıkar.
- **macOS:** "geliştiricisi doğrulanamıyor" uyarısı çıkar; Sistem Ayarları → Gizlilik ve Güvenlik'ten açılabilir.

Uyarıyı geçmeden önce dosyayı yalnızca Akış'ın kendi yayın sayfasından indirdiğinizden emin olun ve özetini yayındaki `SHA256SUMS.txt` ile karşılaştırın. Özet tutmuyorsa dosyayı açmayın.

### İndirirken

- Antivirüs HTTPS bağlantılarını inceliyorsa "Sitenin kimliği doğrulanamadı" ya da "Bağlantı yarıda kesildi" hataları görülebilir. Antivirüsün "şifreli bağlantı tarama" ayarı bunun nedenidir; antivirüsü kapatmayın, gerekirse yalnızca o özelliği ya da o siteyi ayarlayın.
- Antivirüs inen bir dosyayı silerse ya da karantinaya alırsa Akış dosyayı "diskte yok" diye gösterir. Antivirüsün uyarısını ciddiye alın; dosyanın güvenli olduğundan emin değilseniz geri yüklemeyin.

## Sertifika hataları {#sertifika}

Akış her sitenin kimliğini sistemin güvendiği sertifikalarla doğrular ve bu denetimi hiçbir zaman toptan kapatmaz.

1. **"Sertifikanın süresi dolmuş ya da henüz geçerli değil":** Çoğu zaman bilgisayarın saati yanlıştır. Tarih, saat ve saat dilimini düzeltin.
2. **"Sitenin kimliği doğrulanamadı":** **Bağlantıyı sına** nedenini gösterir. Sertifikayı bilinen bir HTTPS inceleme yazılımı (antivirüs, kurum güvenlik aygıtı) verdiyse adını söyler.
   - Şirket ya da okul ağında bir güvenlik aygıtı trafiği inceliyor olabilir. Kurumun kök sertifikasını sistemin sertifika deposuna kurun; Akış onu kullanır.
   - Antivirüsün şifreli bağlantı taraması da aynı hatayı verir; bkz. [Antivirüs ya da sistem uyarısı](#antivirus).
   - Linux'ta sistemin sertifika paketi (`ca-certificates`) kurulu ve güncel olmalı.
3. Siteye güvendiğinizden eminseniz hata kartındaki **Sertifikaya bak** penceresinde yalnızca bu sertifikaya, SHA-256 parmak iziyle güvenebilirsiniz. Bu güven yalnızca o site ve o sertifika içindir; sertifika değişirse Akış yeniden sorar. Onaylı sertifikalar **Bağlantılar ve site kuralları**nda listelenir ve oradan kaldırılır. Parmak izini güvenilir bir yoldan doğrulayamıyorsanız, hele herkese açık bir ağdaysanız (kafe, otel), bunu yapmayın.

[Bağlantıyı sına](akis:diagnose) [Saat ayarları](akis:clock)
