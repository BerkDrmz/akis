# Gizlilik

Akış'ın hesabı yoktur ve kullanım bilgisi toplamaz. Bu sayfa Akış'ın kendiliğinden nereye bağlandığını ve bilgisayarınızda ne tuttuğunu anlatır.

## Akış nereye bağlanır {#baglanti}

- **Eklediğiniz bağlantıların sunucuları**: dosya bilgisi ve indirme için. İstek, siz başka bir kimlik seçmediyseniz varsayılan tarayıcınızın kimliğiyle (User-Agent) gider. Site kurallarında verdiğiniz başlıklar (çerezler dahil) ve proxy yalnızca o siteye uygulanır.
- **Güncelleme denetimi**: Genel ayarlarda **Güncellemeleri denetle** açıkken açılışta ve günde bir kez Akış'ın güncelleme sunucusuna sorulur. İstek hangi sürümü ve hangi sistemi kullandığınızı içerir. Kapatabilirsiniz.
- **Neden indiremiyorum?**: yalnızca siz başlatınca. Bağlantıya tek küçük bir istek gönderilir; dosya indirilmez. Sistem DNS'i adı çözemezse, engel olup olmadığını ayırmak için ad Cloudflare'in şifreli DNS'ine sorulur.
- **Şifreli DNS**: Ağ ayarlarında seçtiyseniz adlar seçtiğiniz DNS sunucusuna sorulur.

Bunların dışında Akış kendiliğinden hiçbir yere bağlanmaz.

## Bilgisayarınızda ne kalır {#yerel}

- İndirme listesi, kuyruklar, kategoriler ve ayarlar Akış'ın veri klasöründe durur.
- Site parolaları macOS'ta Anahtar Zinciri'nde, Windows ve Linux'ta sistemin parola deposundadır. Taşınabilir kipte hiç kaydedilmez.
- Günlük, veri klasöründe `günlük` altında en çok 5 MB tutulur. Adreslerden yalnızca şema ve sunucu adı yazılır; yol, sorgu, kullanıcı adı, parola ve ev klasörünüz yazılmaz.
- Çökme ve donma raporları veri klasöründe `raporlar` altında kalır; en yeni 10'u tutulur.
- **Panoyu izle** açıksa pano saniyede bir okunur; içeriği hiçbir yere gönderilmez ve kaydedilmez. Varsayılan olarak kapalıdır.

## Sorun raporları {#rapor}

Akış hiçbir raporu kendiliğinden göndermez. **Sorun bildir** ve çökme raporları önce size gösterilir. Gönderim adresi olan sürümlerde yalnızca siz onaylarsanız gönderilir; bellek dökümü ayrıca seçmedikçe gitmez. Diğerlerinde raporu kopyalayıp kendiniz iletirsiniz.

Raporda Akış'ın sürümü, işletim sistemi ve son günlük satırları bulunur; günlük satırları aynı süzgeçten geçer.
