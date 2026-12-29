# Mac’te 0.8.4 geçmişini 0.8.13’e aktarma

Akış 0.8.13, Mac’te geçmişi ve ayarları Fjall’da saklar. Akış 0.8.4 ise SQLite kullanır. Aktarım yalnızca bir kez yapılır. Veriler Mac’inizde kalır.

## Hangi adım gerekli?

Finder’da **Git → Klasöre Git** ile `~/Library/Application Support/local.akis.downloads` klasörünü açın.

- İlk kurulumsa veya klasörde `akis.db` yoksa normal kuruluma geçin.
- Zaten kullandığınız bir `akis.fjall` klasörü varsa yeniden aktarmayın. Her iki kayıt da varsa ve geçmişiniz açılmıyorsa ikisini de saklayın.
- Yalnızca eski `akis.db` varsa aşağıdaki adımları izleyin. Araç 0.8.4’ün kullandığı 11 numaralı şemayı destekler.

## Aktarım

1. Devam eden indirmeleri ve torrentleri duraklatın. Kuyrukları durdurun. Akış’tan tamamen çıkın ve Akış komut satırı işlemlerini kapatın. Uygulamanın veri klasörünü ayrıca yedekleyin.
2. [0.8.13 sürüm sayfasından](https://github.com/BerkDrmz/akis/releases/tag/v0.8.13) indirdiğiniz DMG’yi açın. Diskin adı `Akis 0.8.13` olmalı. Aynı diski iki kez açtıysanız önce ikisini de çıkarıp yeniden açın.
3. Mac’te Python 3 ve standart `sqlite3` modülü gerekir. Terminal’de şu komutları birlikte çalıştırın.

```bash
d="$HOME/Library/Application Support/local.akis.downloads"
arac="/Volumes/Akis 0.8.13/Aktarim"
python3 -I "$arac/migrate_fjall.py" "$arac/transfer_fjall" "$d/akis.db" "$d/akis.fjall"
```

4. Başarı durumunda Terminal’de `Verified backup` ve yedek yolu görünür. Akış’ı Uygulamalar’a kopyalayıp açın. Geçmişinizi, kuyrukları ve ayarları kontrol edin. Eski veritabanını ve yedeği saklayın.

Aktarım aracı eski veritabanını salt okunur açar. Önce ayrı bir yedek çıkarır, aktarımı geçici bir klasörde doğrular ve ancak başarıdan sonra yeni klasörü yerleştirir. Var olan bir hedefin üzerine yazmaz. Uygulamanın kendisi Python çalıştırmaz.

## İşlem durursa

Hata alırsanız hiçbir veritabanını silmeyin. Etkin kuyruk veya indirme varsa eski uygulamada durdurup tamamen çıkın. Hedef klasör zaten varsa yeniden aktarım yapmayın. Şema desteklenmiyorsa ya da doğrulama başarısızsa eski uygulamayı ve yedeğinizi saklayın. Aktarımdan sonra eski sürümde yaptığınız değişiklikler yeni geçmişle eşitlenmez.

## Kaynaktan çalıştırma

DMG’deki araç yerine depodaki [aktarım programını](../crates/akis-core/examples/transfer_fjall.rs) ve [Python betiğini](../scripts/migrate_fjall.py) kullanabilirsiniz. Aynı hazırlıkları yapıp 0.8.13 kaynak klasöründe çalıştırın.

```bash
cargo build --release --locked -p akis-core --example transfer_fjall &&
python3 -I scripts/migrate_fjall.py "${CARGO_TARGET_DIR:-target}/release/examples/transfer_fjall" \
  "$HOME/Library/Application Support/local.akis.downloads/akis.db" \
  "$HOME/Library/Application Support/local.akis.downloads/akis.fjall"
```
