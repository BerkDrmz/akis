# ADR 0002: Fazla İndirmesiz Planlayıcı, Canlı Token-Bucket Hız Sınırlayıcı ve DRR

- **Durum:** Kabul edildi
- **Bağlam:** Geleneksel çok bağlantılı yöneticiler açık uçlu `Range: bytes=X-` istekleriyle bölme anında ~%10–15 fazladan bayt indirir.
- **Karar:**
  - `Planner` her bağlantıya kapalı aralık `[start, end)` atar; dinamik bölme yalnızca kesin kesim noktası önceden hesaplanarak yapılır (`≤ %1,0` fazla indirme bütçesi; canlı release benchmark'ta `%0,000` ölçüldü).
  - `manager/throttle.rs` içindeki `TokenBucket` canlı HTTP döngülerine (`download.rs` çok bağlantılı ve tek akışlı yol) `Arc<TokenBucket>` olarak bağlanır; İlerleme penceresindeki "Hız sınırı" sekmesinden veya CLI'dan yapılan değişiklikler indirmeyi kesmeden anında uygulanır.
  - `C12` dönen saat penceresi kotası her tamamlanan indirmede otomatik güncellenir; `manager/priority.rs` içindeki Shreedhar–Varghese `DrrScheduler` Yüksek/Normal/Arka plan akışlarını 4:2:1 ağırlıkla adil paylaştırır.
- **Sonuçlar:** Sıfıra yakın bant genişliği israfı, anlık hız kontrolü ve açlık (starvation) olmadan önceliklendirme sağlanır.
