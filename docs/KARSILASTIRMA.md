# Akış ile Mister Download Manager: hız karşılaştırması

Ölçüm 25 Aralık 2026'da, Apple M4 işlemcili ve macOS 27.3 yüklü, prize takılı bir Mac'te yapıldı. Karşılaştırılanlar, Akış 0.8.3 ile o günkü son sürüm olan [Mister Download Manager 0.6.1](https://github.com/anefzaoui/misterdownloadmanager/releases/tag/v0.6.1) (resmî macOS arm64 paketi, SHA-256 özeti doğrulandı).

| Test | Koşullar | Akış ortanca (en az – en çok) | MDM ortanca (en az – en çok) |
| --- | --- | ---: | ---: |
| Çok bağlantıyı yavaşlatan site | 50 MB, 16 bağlantı; 8'den fazlası aynı anda veri alırsa hepsi 100 KB/sn'ye düşer | 4,87 sn (4,37 – 4,94) | 31,67 sn (31,65 – 31,67) |
| Art arda 10 küçük dosya | 10 × 2 MB, 8 bağlantı, 50 ms gecikme; her dosya ayrı komut | 1,12 sn (1,11 – 1,15) | 6,58 sn (6,57 – 6,59) |
| Sınırsız hız, 16 bağlantı | 200 MB, sınır yok | 0,20 sn (0,18 – 0,22) | 0,66 sn (0,66 – 0,67) |
| Sınırsız hız, 8 bağlantı | 200 MB, sınır yok | 0,20 sn (0,19 – 0,22) | 0,66 sn (0,66 – 2,34) |
| Bağlantı başına hız sınırı, 16 bağlantı | 100 MB, bağlantı başına 2 MB/sn, 150 ms gecikme | 3,65 sn (3,64 – 3,66) | 4,17 sn (4,16 – 4,17) |
| Bağlantı başına hız sınırı, 8 bağlantı | 100 MB, bağlantı başına 2 MB/sn, 150 ms gecikme | 6,69 sn (6,68 – 6,70) | 7,15 sn (7,15 – 7,17) |

Bağlantı başına hız sınırı olan testlerde fark sınırlı kalır, çünkü süreyi sunucu belirler: 100 MB, 2 MB/sn'lik 8 bağlantıyla en az 6,25 sn, 16 bağlantıyla en az 3,13 sn sürer. Bunun üstüne sunucunun yanıt gecikmesi eklenir. Hiçbir program bu sürenin altına inemez. Sınırsız 8 bağlantıda MDM'nin 2,34 sn'lik turu tek seferlik bir sapmaydı; ortanca bundan etkilenmez.

Önceki sürümler bu iki sınırlı testte daha yavaştı: Akış 0.8.0 MDM'nin gerisindeydi (7,46 ve 4,39 sn), 0.8.1 az farkla öndeydi (7,00 ve 4,01 sn), 0.8.2 farkı açtı (6,69 ve 3,76 sn). Nelerin değiştiği [ENGINE.md](ENGINE.md) dosyasındadır.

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

## Internet Download Manager (IDM) ile

25 Aralık 2026'da, bir Windows 11 ARM sanal makinesinde, IDM'nin 30 günlük deneme sürümüyle ölçüldü. İki program da kendi varsayılan ayarıyla çalıştı ve aynı yerel sunucudan indirdi.

| Test | Akış 0.8.4 | IDM | Tur |
| --- | ---: | ---: | ---: |
| 2 MB'lık küçük dosya | **0,07 sn** | 0,11 sn | 5 |
| 20 MB | **1,50 sn** | 2,16 sn | 5 |
| 200 MB, sınırsız hız | **0,55 sn** | 4,40 sn | 5 / 4 |
| 100 MB, bağlantı başına 2 MB/sn | **3,71 sn** | 7,93 sn | 4 |
| 50 MB, çok bağlantıyı yavaşlatan site | **3,40 sn** | 4,25 sn | 4 |

- Süre, programın sunucuya ilk isteğinden dosyanın yerine konmasına kadardır; ortancadır. Programın açılması sayılmaz: IDM x86 yazılımıdır, ARM'de öykünmeyle açılır ve bu ona haksızlık olurdu.
- 200 MB'ta IDM'nin süresi diskin o anki yüküne göre çok oynadı (1,7 – 8,1 sn). En iyi turu bile Akış'ın ortancasından uzundur. IDM bu testte tek başına, disk sakinken de ölçüldü; tablodaki sayı odur.
- 200 MB'ta Akış'ın bir turu 2,9 sn sürdü; ortanca bundan etkilenmez.
- Windows'ta Akış, dosyayı yerine koyduktan sonra diske son boşaltmayı arka planda yapar; bu süre tabloya girmez. Bu arada elektrik giderse sonraki açılışta dosya SHA-256 ile denetlenir. IDM'nin bu adımda ne yaptığı bilinmiyor.
- IDM art arda uzun koşularda birkaç kez yanıt vermedi. O turlar sayılmadı, IDM yeniden başlatılıp test yinelendi.
- Ölçümü Akış'ı geliştiren taraf yaptı. Gerçek internette sonuç siteye ve hatta göre değişir.

## Kendiniz deneyin

Yalnızca `127.0.0.1` üzerinde çalışır, yaklaşık altı dakika sürer:

```bash
cargo build --release -p akis-cli
```

```bash
python3 -I scripts/compare_mdm.py --akis target/release/akis --mdm "/Applications/Mister Download Manager.app/Contents/MacOS/misterdownloadmanager-cli"
```

MDM 0.5.2 ile yapılan daha eski ölçümler (9 Aralık 2026) [PERF.md](PERF.md) dosyasındadır.
