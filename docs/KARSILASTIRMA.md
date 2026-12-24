# Akış ile Mister Download Manager: hız karşılaştırması

Ölçüm 24 Aralık 2026'da, Apple M4 işlemcili ve macOS 27.3 yüklü, prize takılı bir Mac'te yapıldı. Karşılaştırılanlar, Akış 0.8.1 ile o günkü son sürüm olan [Mister Download Manager 0.6.1](https://github.com/anefzaoui/misterdownloadmanager/releases/tag/v0.6.1) (resmî macOS arm64 paketi, SHA-256 özeti doğrulandı).

| Test | Koşullar | Akış ortanca (en az – en çok) | MDM ortanca (en az – en çok) |
| --- | --- | ---: | ---: |
| Çok bağlantıyı yavaşlatan site | 50 MB, 16 bağlantı; 8'den fazlası aynı anda veri alırsa hepsi 100 KB/sn'ye düşer | 5,17 sn (5,02 – 5,50) | 31,64 sn (31,64 – 33,19) |
| Art arda 10 küçük dosya | 10 × 2 MB, 8 bağlantı, 50 ms gecikme; her dosya ayrı komut | 1,80 sn (1,78 – 1,81) | 6,38 sn (6,34 – 6,44) |
| Sınırsız hız, 16 bağlantı | 200 MB, sınır yok | 0,28 sn (0,25 – 0,29) | 0,65 sn (0,64 – 0,65) |
| Sınırsız hız, 8 bağlantı | 200 MB, sınır yok | 0,29 sn (0,23 – 0,32) | 0,65 sn (0,64 – 2,32) |
| Bağlantı başına hız sınırı, 16 bağlantı | 100 MB, bağlantı başına 2 MB/sn, 150 ms gecikme | 4,01 sn (3,96 – 4,01) | 4,14 sn (3,65 – 4,15) |
| Bağlantı başına hız sınırı, 8 bağlantı | 100 MB, bağlantı başına 2 MB/sn, 150 ms gecikme | 7,00 sn (6,97 – 7,00) | 7,14 sn (7,14 – 7,14) |

Bağlantı başına hız sınırı olan testlerde fark küçüktür. 16 bağlantılı testte MDM beş turdan birinde (3,65 sn) Akış'tan önce bitirdi. Sınırsız 8 bağlantıda MDM'nin 2,32 sn'lik turu tek seferlik bir sapmaydı; ortanca bundan etkilenmez.

Akış 0.8.0 bu iki sınırlı testte MDM'nin gerisindeydi (8 bağlantıda 7,46'ya 7,15 sn, 16 bağlantıda 4,39'a 4,15 sn). 0.8.1'de ne değiştiği [ENGINE.md](ENGINE.md) dosyasındadır.

## Nasıl ölçüldü?

- İki aracın da komut satırı sürümü kullanıldı (`akis get` ve `misterdownloadmanager-cli get --direct`), bağlantı sayısı aynı verildi.
- Sunucu aynı Mac'te çalışır; internetin dalgalanması sonuca karışmaz.
- Her test beş tur koştu. Araçlar art arda çalıştı ve sıraları her turda değişti.
- Süre, komutun başlamasından bitmesine kadardır. İnen her dosyanın SHA-256 özeti denetlendi; hepsi doğruydu.
- Akış her koşuda boş listeyle başladı, yani sunucuyu ilk kez görüyordu.

## Neyi göstermez?

- Bunlar yerel benzetimlerdir. Gerçek internette sonuç siteye, hatta ve günün saatine göre değişir.
- Küçük dosya testinde her dosya ayrı komutla iner, programın açılıp kapanması da süreye girer. Uygulama penceresinden indirirken fark daha küçük olabilir.
- Yalnızca hız ölçüldü; özellikler ya da kullanım kolaylığı karşılaştırılmadı.
- Ölçümü Akış'ı geliştiren taraf yaptı. Betik açık, kendiniz de deneyebilirsiniz.

## Kendiniz deneyin

Yalnızca `127.0.0.1` üzerinde çalışır, yaklaşık altı dakika sürer:

```bash
cargo build --release -p akis-cli
```

```bash
python3 -I scripts/compare_mdm.py --akis target/release/akis --mdm "/Applications/Mister Download Manager.app/Contents/MacOS/misterdownloadmanager-cli"
```

MDM 0.5.2 ile yapılan daha eski ölçümler (9 Aralık 2026) [PERF.md](PERF.md) dosyasındadır.
