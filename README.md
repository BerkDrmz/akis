<div align="center">

<img src="docs/resimler/simge.png" width="112" alt="Akış simgesi">

# Akış

**Mac için sade ve hızlı indirme yöneticisi.**
Dosyalar, videolar, müzikler ve torrentler tek listede.

[**Akış 0.8.13’ü indir**](https://github.com/BerkDrmz/akis/releases/tag/v0.8.13) · macOS 13 ve sonrası · Apple işlemcili ve Intel Mac'ler

</div>

![Akış'ın indirme listesi](docs/resimler/liste-koyu.jpg)

## Ne işe yarar?

- **Hızlı indirir.** Dosyayı parçalara bölüp aynı anda indirir.
- **Yarıda bırakmaz.** İnternet kopsa ya da uygulama kapansa da indirme kaldığı yerden sürer.
- **Video ve müzik indirir.** Sayfanın adresini yapıştırın, kaliteyi seçin. YouTube, Instagram, TikTok, X, Vimeo, Twitch ve daha pek çok site.
- **Torrent indirir.** `.torrent` dosyası ya da magnet bağlantısı yeter; hangi dosyaların ineceğini seçebilirsiniz.
- **Tarayıcıyla çalışır.** Bir kez bağlayın, tıkladığınız dosyalar kendiliğinden Akış'a gelsin.
- **Türkçe ve İngilizce,** açık ve koyu görünümlü.

| Ana ekran | Açık görünüm |
| --- | --- |
| ![Ana ekran](docs/resimler/ana-ekran.jpg) | ![Açık görünümde indirme listesi](docs/resimler/liste-acik.jpg) |

## Mister Download Manager ile hız karşılaştırması

Akış 0.8.3 ile [Mister Download Manager](https://github.com/anefzaoui/misterdownloadmanager) (MDM) 0.6.1, aynı Mac'te ve aynı yerel sunucuda beşer kez yan yana ölçüldü. Tablodaki süreler ortancadır; kısa olan iyidir.

| Durum | Akış 0.8.3 | MDM 0.6.1 | Fark |
| --- | ---: | ---: | --- |
| Çok bağlantıyı yavaşlatan site | **4,9 sn** | 31,7 sn | Akış 6,5 kat hızlı |
| Art arda 10 küçük dosya | **1,1 sn** | 6,6 sn | Akış 5,9 kat hızlı |
| Sınırsız hız, 16 bağlantı | **0,20 sn** | 0,66 sn | Akış 3,3 kat hızlı |
| Sınırsız hız, 8 bağlantı | **0,20 sn** | 0,66 sn | Akış 3,3 kat hızlı |
| Bağlantı başına hız sınırı, 16 bağlantı | **3,65 sn** | 4,17 sn | Akış %13 daha kısa sürede |
| Bağlantı başına hız sınırı, 8 bağlantı | **6,69 sn** | 7,15 sn | Akış %7 daha kısa sürede |

Altı testin bütün turlarında Akış önce bitirdi. Fark en çok, fazla bağlantıya kızan sitelerde, küçük dosyalarda ve hızlı bağlantılarda açılıyor. Bağlantı başına hızı sınırlayan sitelerde ise hızı site belirler, bu yüzden fark daha küçüktür. Karşılaştırmada iki program da aynı bağlantı sayısını kullanır. Günlük kullanımda Akış bu sayıyı kendisi ayarlar: bağlantı eklemek hızı artırıyorsa 16'ya kadar çıkar, artırmıyorsa geri döner. Ölçümün nasıl yapıldığı ve sınırları: [docs/KARSILASTIRMA.md](docs/KARSILASTIRMA.md).

## Internet Download Manager ile hız karşılaştırması

Akış 0.8.4 ile Internet Download Manager (IDM), aynı Windows sanal makinesinde, ikisi de kendi varsayılan ayarıyla ölçüldü. Süreler ortancadır; kısa olan iyidir.

| Durum | Akış | IDM |
| --- | ---: | ---: |
| Küçük dosya, 2 MB | **0,07 sn** | 0,11 sn |
| 20 MB dosya | **1,5 sn** | 2,2 sn |
| 200 MB, sınırsız hız | **0,6 sn** | 4,4 sn |
| 100 MB, bağlantı başına hız sınırı | **3,7 sn** | 7,9 sn |
| 50 MB, çok bağlantıyı yavaşlatan site | **3,4 sn** | 4,2 sn |

Süre, programın ilk isteğinden dosyanın yerine konmasına kadardır. Ayrıntılar ve sınırlar: [docs/KARSILASTIRMA.md](docs/KARSILASTIRMA.md).

## Kurulum

**0.8.4’ten güncelliyorsanız** önce [geçmişinizi aktarın](docs/MACOS-GECIS.md). İlk kez kuruyorsanız veya zaten Fjall kullanıyorsanız bu adımı atlayın.

1. [Sürüm sayfasından](https://github.com/BerkDrmz/akis/releases/tag/v0.8.13) `Akis-0.8.13-macos-universal.dmg` dosyasını indirin.
2. Dosyayı açın, **Akış** simgesini **Applications** (Uygulamalar) klasörüne sürükleyin.
3. Uygulamalar'dan Akış'ı açın. macOS ilk seferde açmayı reddeder; uyarıyı **Bitti** ile kapatın.
4. **Sistem Ayarları → Gizlilik ve Güvenlik** sayfasını açın, aşağı inin ve Akış'ın yanındaki **Yine de Aç** düğmesine basın. Mac parolanızı sorar.

Üçüncü ve dördüncü adım yalnızca ilk açılışta gerekir. Uyarının nedeni, uygulamanın Apple'ın ücretli geliştirici programıyla onaylanmamış olmasıdır. Akış'ı yalnızca bu sayfadan indirin.

## Kullanım

**Bir dosya:** Bağlantıyı kopyalayın, üstteki kutuya yapıştırın, **İndir**'e basın.

**Bir video ya da şarkı:** **Video indir**'e basın ve sayfanın adresini yapıştırın. İlk kullanımda Akış gerekli yardımcı araçları kurmayı önerir; **Kur** demeniz yeter.

**Bir torrent:** Magnet bağlantısını kutuya yapıştırın.

### Tarayıcıyı bağlama (önerilen: Chrome)

Chrome, Edge, Brave, Opera, Vivaldi ve Arc için:

1. Akış'ta **Menü → Tarayıcıyı bağla…** seçeneğini açın ve tarayıcınızı seçin.
2. **Sayfayı aç** düğmesine basın, açılan sayfada **Geliştirici modu** anahtarını açın.
3. **Klasörü göster** düğmesine basın ve çıkan klasörü o sayfanın üstüne sürükleyin.

Firefox ve Safari'de de çalışır, ama bağlantı kalıcı olmaz:

- **Firefox** eklentiyi kapanınca unutur; her açılışta yeniden yüklemek gerekir.
- **Safari**'de Ayarlar → İleri düzey bölümünden web geliştiricisi özelliklerini, ardından Geliştirici bölümünden imzasız uzantılara izni açmak gerekir. Safari bu izni her kapanışta sıfırlar.

## Güncelleme

Akış otomatik güncellenmez. İndirmeleri durdurup uygulamadan tamamen çıkın. 0.8.13, Mac’te geçmişi ve ayarları Fjall’da tutar. Eski `akis.db` dosyanız varsa ve henüz `akis.fjall` klasörünüz yoksa [çevrimdışı aktarım adımlarını](docs/MACOS-GECIS.md) izleyin. Geçiş tamamlanmadan Akış boş bir profil açmaz.

0.8.13 ile tarayıcı eklentisi 0.9.6 gelir. Chrome’da uzantıyı daha önce yüklediyseniz Akış’ı açın, ardından `chrome://extensions` sayfasında Akış kartını yenileyip sürümü kontrol edin.

## Bilmeniz iyi olur

- Yalnızca indirme hakkınız olan içerikleri indirin.
- Listeniz ve ayarlarınız kendi Mac'inizde durur; parolalar macOS Anahtar Zinciri'nde saklanır.

<details>
<summary>Kaynaktan derlemek isteyenler için</summary>

Rust, Node.js ve Xcode gerekir.

```bash
cd apps/desktop
npm install
npx tauri build --bundles app,dmg
```

Mimari için [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md), güvenlik için [docs/SECURITY.md](docs/SECURITY.md).

</details>
