# ADR 0006: CycloneDX 1.5 SBOM, SLSA v1.0 Provenance ve Açık Benchmark Paketi

- **Durum:** Kabul edildi
- **Bağlam:** Performans ve güvenlik iddialarının tekrarlanabilir kanıtlara dayanması gerekir ("ölçmeden hızlı deme").
- **Karar:**
  - `scripts/sbom.py` sıfır dış bağımlılıkla `Cargo.lock` + `apps/desktop/package-lock.json` kilitlerinden deterministik CycloneDX 1.5 JSON SBOM (`--verify` sürüklenme denetimiyle) ve in-toto / SLSA v1.0 provenance beyanı üretir (`.github/workflows/supply-chain.yml`, `SOURCE_DATE_EPOCH`, `--remap-path-prefix`).
  - `scripts/benchmark.py` yerel HTTP/1.1 Range laboratuvar sunucusu üzerinde `akis`, `curl`, `aria2c` ve `wget` karşılaştırması yapar; her çalıştırmada SHA-256 bütünlüğü ve sunucunun fiilen gönderdiği bayt üzerinden fazla indirme yüzdesini (bütçe ≤ %1,0) doğrular; `--baseline` ile CI gerileme alarmı verir (`.github/workflows/benchmark.yml`).
- **Sonuçlar:** Tüm bağımlılıklar denetlenebilir ve performans bütçeleri CI'da otomatik korunur.
