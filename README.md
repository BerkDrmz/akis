<div align="center">

<img src="docs/resimler/simge.png" width="112" alt="Akış simgesi">

# Akış

**Mac için sade ve hızlı indirme yöneticisi.**
Dosyalar, videolar, müzikler ve torrentler tek listede.

[**Son sürümü indir**](../../releases/latest) · macOS 13 ve sonrası · Apple işlemcili ve Intel Mac'ler

</div>

![Akış'ın indirme listesi](docs/resimler/liste-koyu.jpg)

## Ne işe yarar?

- **Hızlı indirir.** Dosyayı parçalara bölüp aynı anda indirir.
- **Yarıda bırakmaz.** İnternet kopsa ya da uygulama kapansa da indirme kaldığı yerden sürer.
- **Video ve müzik indirir.** Sayfanın adresini yapıştırın, kaliteyi seçin. YouTube, Instagram, TikTok, X, Vimeo, Twitch ve daha pek çok site.
- **Torrent indirir.** `.torrent` dosyası ya da magnet bağlantısı yeter; hangi dosyaların ineceğini seçebilirsiniz.
- **Tarayıcıyla çalışır.** Bir kez bağlayın, tıkladığınız dosyalar kendiliğinden Akış'a gelsin.
- **Türkçe ve İngilizce,** açık ve koyu görünümlü.

| Ana ekran | Video indirme |
| --- | --- |
| ![Ana ekran](docs/resimler/ana-ekran.jpg) | ![Video indirme penceresi](docs/resimler/video.jpg) |

![Açık görünüm](docs/resimler/liste-acik.jpg)

## Kurulum

1. [Son sürüm](../../releases/latest) sayfasından `.dmg` dosyasını indirin.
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

Akış kendini güncellemez. Yeni sürüm çıkınca `.dmg` dosyasını yeniden indirip eskisinin üstüne sürükleyin; listeniz ve ayarlarınız yerinde kalır.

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
