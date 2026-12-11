# Akış Topluluk Çeviri Kılavuzu (§13 #35)

Akış topluluk çevirileri **Weblate** üzerinden yürütülür (`.weblate.ini`) ve her değişiklik `scripts/i18n_check.py` ile otomatik doğrulanır.

## 1. İnceleme ve Makine Çevirisi Politikası

- Her çeviri girdisi iki etiket taşır:
  - `"origin"`: `"human"` veya `"machine"`
  - `"reviewed"`: `true` (en az bir ana dili konuşan gözden geçirici onayladı) veya `false`
- **Makine çevirisi kuralları:** Makine önerileri `"origin": "machine", "reviewed": false` olarak işaretlenir. Gözden geçirilmemiş makine çevirileri varsayılan kararlı sürümlerde "onaylı" görünmez; bir insan gözden geçirici onayladığında `"reviewed": true` yapılır ve dilin `apps/desktop/src/locales/catalog.json` durumu `"human_reviewed"` olarak güncellenir.

## 2. Sağdan Sola (RTL) Diller

Arapça (`ar`), Farsça (`fa`), İbranice (`he`) ve Urduca (`ur`) gibi diller `catalog.json` içinde `"dir": "rtl"` olarak işaretlenir. Arayüz mantıksal CSS özellikleri (`ps-*`/`pe-*`, `ms-*`/`me-*`) kullanır; yer tutucular (`{count}`, `{name}`) korunmalıdır.

## 3. Yerel Doğrulama

```bash
python3 -I scripts/i18n_check.py
```

Bu komut:
- Tüm masaüstü dillerinin `tr.json` ile anahtar ve yer tutucu eşliğini,
- `catalog.json` içindeki RTL yön etiketlerini,
- `apps/android/app/src/main/res/values/strings.xml` ile `values-tr/strings.xml` anahtar eşliğini
denetler.
