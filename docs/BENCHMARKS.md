# Akış Açık Benchmark Raporu (§13 #36, §15)

Tüm ölçümler `scripts/benchmark.py` ile yerel, deterministik HTTP/1.1 Range laboratuvar sunucusu üzerinde `target/release/akis` (`18 MB`, LTO thin, strip) ve sistem `curl` ikilisiyle gerçekleştirilmiştir. Her çalıştırmada tam dosya SHA-256 bütünlüğü ve sunucunun fiilen gönderdiği bayt üzerinden fazla indirme (`overhead %`) doğrulanır.

- **Tarih:** 2026-12-11
- **Ortam:** Apple Silicon (`arm64`), macOS, Rust `release` profili (`cargo build --release -p akis-cli`)
- **Tekrarlanabilirlik komutu:** `python3 -I scripts/benchmark.py --akis-bin target/release/akis ...`

---

## 1. Gerçekçi WAN Senaryosu — 16 MiB, Bağlantı Başı 4 MiB/s, 40 ms RTT (`8 bağlantı`, `2 tur`)

```bash
python3 -I scripts/benchmark.py --akis-bin target/release/akis --size-mb 16 --runs 2 --connections 8 --per-conn-mbps 4 --rtt-ms 40 --max-overhead-pct 1.0
```

| Araç | Ortanca Süre (ms) | Ortanca Hız (MiB/s) | Maks Fazla İndirme (%) | SHA-256 | Hızlanma |
|---|---:|---:|---:|:---:|---:|
| **`akis` (release)** | **1108.3** | **14.44** | **0.000%** | **OK** | **3,65×** |
| `curl` | 4046.7 | 3.95 | 0.000% | OK | 1,00× |

---

## 2. Orta Gecikmeli CDN Senaryosu — 8 MiB, Bağlantı Başı 4 MiB/s, 15 ms RTT (`8 bağlantı`, `3 tur`)

```bash
python3 -I scripts/benchmark.py --akis-bin target/release/akis --size-mb 8 --runs 3 --connections 8 --per-conn-mbps 4 --rtt-ms 15 --max-overhead-pct 1.0
```

| Araç | Ortanca Süre (ms) | Ortanca Hız (MiB/s) | Maks Fazla İndirme (%) | SHA-256 | Hızlanma |
|---|---:|---:|---:|:---:|---:|
| **`akis` (release)** | **701.4** | **11.41** | **0.000%** | **OK** | **2,88×** |
| `curl` | 2022.7 | 3.96 | 0.000% | OK | 1,00× |

---

## 3. Sınırsız Yerel Döngü (Loopback) — 16 MiB (`8 bağlantı`, `3 tur`)

```bash
python3 -I scripts/benchmark.py --akis-bin target/release/akis --size-mb 16 --runs 3 --connections 8 --max-overhead-pct 1.0
```

| Araç | Ortanca Süre (ms) | Ortanca Hız (MiB/s) | Maks Fazla İndirme (%) | SHA-256 | Not |
|---|---:|---:|---:|:---:|---|
| **`akis` (release)** | **163.5** | **97.88** | **0.000%** | **OK** | SQLite WAL + `fsync` + SHA-256 + atomik yeniden adlandırma dahil |
| `curl` | 17.4 | 916.77 | 0.000% | OK | Salt akış yazımı (veritabanı/fsync/SHA-256 yok) |

---

## 4. Küçük Dosya Uç Durumu & CI Gerileme Alarmı Doğrulaması — 4 MiB, 2 MiB/s, 40 ms RTT (`8 bağlantı`, `2 tur`)

```bash
python3 -I scripts/benchmark.py --akis-bin target/release/akis --size-mb 4 --runs 2 --connections 8 --per-conn-mbps 2 --rtt-ms 40 --max-overhead-pct 1.0
```

| Araç | Ortanca Süre (ms) | Ortanca Hız (MiB/s) | Maks Fazla İndirme (%) | SHA-256 | Hızlanma |
|---|---:|---:|---:|:---:|---:|
| **`akis` (release)** | **880.9** | **4.54** | 1.660% | **OK** | **2,32×** |
| `curl` | 2040.0 | 1.96 | 0.000% | OK | 1,00× |

> **Not:** Küçük 4 MiB dosyada sunucunun 64 KiB'lık tek bir yolda (in-flight) TCP yazma bloğu segment kesimi sırasında `%1,56` (~64 KiB) fazla indirme oluşturdu ve `scripts/benchmark.py` bütçe alarmı (`> %1,0`) beklendiği gibi tetiklenip çıkış kodu `1` üretti. 8 MiB ve 16 MiB senaryolarında fazla indirme **`%0,000`** olarak ölçüldü.

---

## CI Otomasyonu

`.github/workflows/benchmark.yml` her motor/planlayıcı değişikliğinde Ubuntu üzerinde `akis`, `curl`, `aria2c` ve `wget` karşılaştırmasını çalıştırır, `%1,0` fazla indirme sınırını denetler ve ham JSON sonuçlarını artifact olarak saklar.
