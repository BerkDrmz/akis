# Akış güvenlik modeli

Kapsam: `MDM-GELISTIRME-PROMPTU.md` §10. Swift 0.7.0'ın katı varsayılanları korunur; MDM eşdeğerliği için gereken geniş yetenekler **isteğe bağlı ve varsayılan kapalı** gelir.

## Varsayılanlar

| Alan | Varsayılan | Açılınca |
|---|---|---|
| Şifresiz HTTP, HTTPS → HTTP yönlendirme | Kapalı | Ayarlar > Bağlantılar ve site kuralları'ndan, ne anlama geldiği yazılı bir anahtarla açılır (`Preferences::allow_insecure_http`); CLI'da `--allow-http`. Kayıtta "şifresiz" rozeti |
| FTP (şifresiz) | Kapalı | Aynı |
| Tarayıcı çerezi aktarımı | Kapalı | Eklenti `cookies` iznini o anda, gerekçesiyle ister |
| Tarayıcıdan otomatik yakalama | Kapalı (sağ tık ile gönderme açık) | İzin verilen sitelerde, en küçük boyut ve tür kurallarıyla |
| Pano izleme | Kapalı | Yalnızca tür listesine uyan bağlantılar |
| Uzaktan kontrol, aria2 RPC, otomasyon API'si | Kapalı | Yalnızca yerel ağ / yerel; gizli anahtar zorunlu |
| Oturum açılışında başlatma | Kapalı | macOS'ta paketteki ajan `SMAppService` ile kaydedilir (dışarıya dosya yazılmaz, Sistem Ayarları'nda görünür ve oradan kapatılabilir); Linux'ta yalnızca kullanıcının autostart dosyası, Windows'ta yalnızca geçerli kullanıcının `Run` kaydı |
| Genel kısayol | Kapalı | Yalnızca kullanıcının Genel penceresinde kaydettiği tek tuş birleşimi sistemde kaydedilir; tuş vuruşları dinlenmez, erişilebilirlik ya da giriş izleme izni istenmez |
| HTTP/3 (QUIC, UDP) | Yalnızca sunucu `Alt-Svc` ile bildirdiyse | Proxy (elle, PAC, sistem) bu sunucu için geçerliyse ya da çıkış bağdaştırıcısı seçiliyse hiç kullanılmaz: QUIC ikisini de atlardı. UDP soketi yalnızca HTTP/3 denenen indirmede açılır. Sertifika HTTPS ile aynı kurallarla doğrulanır |
| Menü çubuğu paneli | Yalnızca panel açıkken | Panel açıkken yalnızca başka uygulamalara fare tıklaması yapıldığı bilgisi alınır (`NSEvent` genel gözlemcisi), panel gizlenince gözlemci kaldırılır; konum, içerik ya da tuş vuruşu okunmaz |

## Süreçler arası iletişim

- Tarayıcı köprüsü (native messaging host) ile uygulama arasında TCP yok.
  - macOS ve Linux: `0600` izinli Unix soketi, `getpeereid` / `SO_PEERCRED` ile aynı kullanıcı denetimi.
  - Windows: yalnızca geçerli kullanıcı SID'ine açık ACL'li named pipe.
- Token dosyada tutulmaz. Köprü, çağıranın eklenti kimliğini manifest kökeniyle ayrıca denetler.

## Tarayıcı eklentisi

- Zorunlu izinler: `contextMenus`, `nativeMessaging`, `storage` (Swift sürümündeki gibi dar).
- İsteğe bağlı: `downloads` (otomatik yakalama), `cookies`, `webRequest`, `scripting`, `optional_host_permissions`.
- Video düğmesi betiği yalnızca izin verilen sitelerde enjekte edilir.

## Dosya sistemi

- Sunucudan, torrentten veya sayfadan gelen her ad temizlenir: yol ayırıcıları, `..`, kontrol karakterleri, Windows aygıt adları, yol uzunluğu.
- Kaynak etiketi: macOS `com.apple.quarantine` + `kMDItemWhereFroms`, Windows `Zone.Identifier`, Linux `user.xdg.origin.url`.
- Arşiv çıkarma Swift sürümündeki sınırları korur: 8 GiB, 20.000 öğe, şifreli öğe / bağlantı / hedef dışı yol reddi, çalıştırma izni kapalı.
- Veri klasörü `0700`, içindeki dosyalar `0600` (yedekler ve günlükler dahil).
- Taşıma ve yeniden adlandırma (0.8.0-dev) var olan dosyanın üzerine asla yazmaz; yeni ad da aynı temizlikten geçer. "Birlikte aç", "Önizle" ve özet hesaplama yol değil indirme kimliği alır: yalnızca Akış'ın indirdiği, diskte duran dosyaya dokunulur.
- Yeniden indirmede eski dosya yenisi doğrulanıp yayımlanana kadar yerinde kalır, sonra sistem çöpüne gider; yeni indirme başarısız olursa eskisine dokunulmaz.
- Sunucunun bildirdiği özet uyuşmazsa dosya yine yayımlanır ama satırda ve özelliklerde uyarı görünür; kullanıcının verdiği `--sha256` uyuşmazsa dosya hiç yayımlanmaz.
- İndirilirken önizleme yarım dosyayı açmaz, kesintisiz başının kopyasını geçici klasöre (`akis-onizleme`) yazar; oynatıcı yarım parçayı kilitleyemez ya da bozamaz. Kopyalar uygulama açılışta silinir. Küçük resimler yalnızca uygulamanın önbellek klasöründe durur; Quick Look takılırsa 8 sn sonra durdurulur.
- Dışarı sürükleme de kimlik alır ve yalnızca bitmiş, diskte duran dosyaları verir; sürükleme kopyalar, asıl dosya yerinde kalır.

## Ağ teşhisi

- "Neden indiremiyorum?" indirmenin kendi ayarlarıyla tek bir küçük istek (`Range: bytes=0-0`) gönderir; dosya indirilmez, diske bir şey yazılmaz.
- Ağ yolu denetimi UDP soketini 1.1.1.1:53'e yalnızca bağlar (paket göndermez). Sistem DNS'i adı çözemezse, engel mi yok mu ayırmak için ad Cloudflare'in şifreli DNS'ine (DoH) sorulur; kullanıcı zaten DoH/DoT seçtiyse bu yapılmaz. Arayüz bunu pencerenin altında söyler.
- Sertifika doğrulaması teşhiste de kapatılmaz; HTTPS incelemesini tanımak için sunulan sertifikanın baytları yalnızca okunur. Hata kodu ve açıklaması yerelde kalır, hiçbir yere gönderilmez.

## Sırlar

macOS Keychain, Windows Credential Manager, Linux Secret Service (`keyring` crate). Ayar dışa aktarımına sır yazılmaz.

- Site parolaları (0.8.0-dev): hizmet "Akış", hesap kökendir (`https://site[:port]`). Veritabanında yalnızca köken ve kullanıcı adı durur; arayüze parola hiç dönmez.
- Parola yalnızca HTTPS isteğine ve kaydedildiği köke `Authorization: Basic` olarak eklenir; şifresiz siteye kaydedilmez, başka ana bilgisayara yönlendirmede gönderilmez (`tests/adding.rs`), aynalara gitmez.
- Liste dışa aktarımında çerezler varsayılan olarak yazılmaz; `.ef2` içe aktarımında parola ve POST verisi alınmaz.
- Pano: yalnızca kullanıcı ekleme penceresini açınca ya da "Panoyu izle" açıkken (varsayılan kapalı) yerelde okunur.

## Dış araçlar

yt-dlp, ffmpeg, gallery-dl, 7-Zip yalnızca imza veya imzalı özet listesiyle doğrulanarak kurulur ve güncellenir; sabit yoldan, ayrı çalışma klasöründe, sınırlı ortam değişkenleriyle çalışır.

SFTP için sistemin OpenSSH `sftp` istemcisi kabuksuz, temizlenmiş ortamla (yalnızca `PATH`, `HOME`, `USER`, `SSH_AUTH_SOCK` ve Windows karşılıkları) çalışır: `BatchMode=yes` (parola sorulmaz, adresteki parola reddedilir), `StrictHostKeyChecking=yes` (bilinmeyen ya da değişmiş sunucu anahtarı kabul edilmez, `known_hosts`'a yazılmaz), sunucu adından önce `--`; kullanıcı ve sunucu adı `-` ile başlayamaz, uzak yol toplu komut dilinde kaçırılır.

## Tedarik zinciri

`cargo-auditable`, CycloneDX SBOM, `cargo-deny`, imzalı sürümler. Ayrıştırıcılar için `cargo-fuzz` hedefleri (HTML, ZIP dizini, arşiv, torrent, Metalink, HLS, aria2 RPC, Click'n'Load, yt-dlp JSON, imza, dosya adı).

## Açık bildirimi

Kök dizindeki `SECURITY.md` (M0 sonunda) özel bildirim kanalını ve yanıt süresini tanımlar.
