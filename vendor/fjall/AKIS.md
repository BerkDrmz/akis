# fjall 3.1.13, Akış farkı

Kaynak: https://github.com/fjall-rs/fjall (MIT veya Apache-2.0). Değişen yerler kodda `AKIŞ` ile işaretli:

- `src/journal/writer.rs`: günlüğe baştan ayrılan yer 64 MiB yerine 4 MiB (`PRE_ALLOCATED_BYTES`).
- `src/journal/writer.rs`, `src/worker_pool.rs`: tabloya aktarırken günlük 64 MB yerine 1 MB'ı
  geçince yenilenir (`ROTATE_AT_BYTES`). Eski günlüğün ne zaman silineceğine dair kurallar aynı.
- `src/journal/writer.rs`, `from_file`: var olan günlük açılınca konum dosyanın sonuna alınır.

Neden: her açılış bütün günlüğü baştan okur; 64 MB'a kadar büyüyen günlük açılışı yavaşlatıyordu.
Yeni sürüme geçerken bu üç farkı yeniden uygula ve `state::` testlerini koş.
