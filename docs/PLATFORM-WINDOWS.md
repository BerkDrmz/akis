# Akış Windows platform belgesi

Kapsam: Windows derlemesi ve elle deneme. Windows'a özgü kod `#[cfg(windows)]` bloklarındadır; bu belge onları nasıl derleyip denediğimizi anlatır.

## macOS'ta çapraz derleme (Windows ARM64)

`scripts/windows-arm64.sh` masaüstü uygulamasını macOS'ta `aarch64-pc-windows-msvc` için derler:

- Gerekenler: `rustup target add aarch64-pc-windows-msvc`, `cargo install cargo-xwin`, LLVM (`clang`, `clang-cl`, `lld-link`, `llvm-lib`; resmî LLVM sürüm paketi yeterli, `LLVM_BIN` ile verilir).
- cargo-xwin, Microsoft CRT ve Windows SDK başlıklarını/kitaplıklarını indirir. Bu, Microsoft'un lisansını kabul etmek demektir (`XWIN_ACCEPT_LICENSE=1`). İndirilenler `XWIN_CACHE_DIR` içinde saklanır.
- `ring` gibi C kodu derleyen paketler, cargo-xwin'in `/imsvc <yol>` bayraklarını `clang` sürücüsüne verir; sürücü bunu dosya adı sanıp durur. Betik, yalnızca Windows hedefli çağrılarda bunu `-isystem`e çeviren küçük bir `clang` sarmalayıcısı kurar; macOS hedefli derleme betikleri Apple clang'ında kalır.
- Çıktı tek dosyadır: `target/aarch64-pc-windows-msvc/{debug,release}/akis-desktop.exe` (arayüz içine gömülü; WebView2 Windows 11'de hazır gelir). Kurulum paketi (NSIS/MSI) bu betikle üretilmez.

## Sanal makinede deneme

- UTM'de QEMU ARM64 sanal makine, Windows 11 ARM64, 4 GB bellek, 3D hızlandırma yok (konuk araçlarındaki ekran sürücüsü yalnızca görüntü verir). Bu, P08'in "grafik kartı olmayan makine" durumudur.
- Exe'yi aktarmak için klasörden ISO: `hdiutil makehybrid -iso -joliet -default-volume-name AKIS -o akis-win.iso <klasör>`, UTM'de CD olarak takılır.
- Akış geçici veriyle açılır: PowerShell'de `$env:AKIS_DB='C:\AkisTest\d\akis.db'; $env:AKIS_DOWNLOADS='C:\AkisTest\dl'`, ilk açılış penceresini atlamak için `C:\AkisTest\d\kurulum.json` içine `{"done":true}`.
- Hata ayıklama derlemesi yanında günlük konsolu açar; günlük dosyası `C:\AkisTest\d\günlük\akis.log`.

## Deneme sonuçları (2026-12-12, Windows 11 ARM64 26300, WebView2 159)

- **P08:** WebView2 grafik kartı olmadığı için WARP'a düşüyor; WebGL çizicisi `ANGLE (Microsoft, Microsoft Basic Render Driver … Direct3D11 …)` okunup yazılımsal sayılıyor. Normal açılışta `cizim.json` sayacı sıfırlanıyor. `{"pending":2}` ile açılış yedek kipe geçiyor (`--disable-gpu`; günlükte "yazılımsal çizim"), arayüz çiziliyor, `fallback: true` kalıcı oluyor. Genel → Çizim'de durum açıklaması doğru; "Grafik hızlandırmayı kullan" açılıp "Yeniden başlat"a basınca Akış yeniden açılıyor ve kayıt sıfırlanıyor.
- **P07 donma:** `AKIS_TEST_FAULT=hang` ile 25 sn donma 8,8 sn'de algılandı; rapordaki ana iş parçacığı yığını `ZwWaitForSingleObject` → `std::thread::sleep` → `crash::test_fault` (crash.rs:298) → tao olay döngüsü → `akis_desktop::main` olarak, PDB exe'nin yanındayken dosya:satırla çözüldü; toparlanma süresi (26,4 sn) eklendi.
- **O01:** Koyu kip başlık çubuğuyla birlikte anında geçiyor; arayüz boyutu %110'a çıkıyor; yazı tipi, yazı boyutu ve hareketi azalt görünüyor; "sistemin kenar yumuşatması" seçeneği Windows'ta gizli. Metin çizim kipi seçilemiyor: WebView2 bunu sayfaya bırakmıyor.

## Paketler (P05, 2026-12-13)

```bash
scripts/windows-arm64.sh                       # yayın derlemesi
cargo xwin build --release -p akis-cli --target aarch64-pc-windows-msvc   # sarmalayıcı PATH'teyken
python3 scripts/package.py paketle --target aarch64-pc-windows-msvc --out <klasör>
```

Zip ve taşınabilir zip üretilir; `-setup.exe` için `makensis` gerekir (Mac'te kurulu değil, üretilmedi). Taşınabilir zip sanal makinede açıldı: bütün veri (veritabanı, `webview`, günlük, raporlar, `İndirilenler`) `akis-data` içinde, `%APPDATA%` / `%LOCALAPPDATA%` değişmedi; `akis-cli` aynı veritabanını kullandı. Paketteki program `Akis.exe` olduğu için süreç adı `Akis` (hata ayıklama derlemesinde `akis-desktop`).

## Bilinen eksikler

- Taşınabilir kipte `akis-cli add` `-o` verilmezse çalışma klasörüne indirir; masaüstü uygulaması `akis-data/İndirilenler` kullanır. Düzeltme `crates/akis-cli` içinde (varsayılan klasör sırasına `portable_dir()` eklenmeli).
- Günlük maskelemesi "Basic <sözcük>" kalıbını HTTP Basic parolası sanıyor; çizici adı günlükte "Microsoft Basic *** Driver" diye görünüyor (arayüzde doğru).
- Windows derlemesinde 14 kullanılmayan kod / içe aktarma uyarısı var (macOS'a özgü yardımcılar `cfg` dışında kalıyor).
- Çökme izleyicisi ayrı bir `akis-desktop` (paketlerde `Akis`) süreci olarak çalışır; Görev Yöneticisi'nde iki süreç görünmesi normaldir.
