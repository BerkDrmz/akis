// Performans ölçümü (docs/PERF.md). Yalnızca uygulama AKIS_PERF ile başlatıldıysa çalışır.
import { invoke } from "@tauri-apps/api/core";

const now = () => performance.timeOrigin + performance.now();
const mark = (name: string, at: number, data?: unknown) => invoke("perf_mark", { name, atMs: at, data: data ?? null }).catch(() => {});
const frame = () => new Promise<number>((r) => requestAnimationFrame(r));
/** Pencere örtülü ya da arka plandaysa WebKit kare üretmez; o zaman `null`. */
const frameOrStall = () => Promise.race([frame(), new Promise<null>((r) => setTimeout(() => r(null), 1000))]);

let started = false;

/** İlk liste yüklendikten sonra bir kez çağrılır. */
export async function afterFirstList(count: number) {
  if (started) return;
  started = true;
  const mode = await invoke<string | null>("perf_mode").catch(() => null);
  if (!mode) return;
  // İki kare: React'in yazdığı satırlar boyanmış olsun.
  await frame();
  await frame();
  const rows = document.querySelectorAll("[data-perf-scroller] [role=row]").length;
  mark("first_paint", now(), { items: count, rows });
  if (mode === "scroll") await scrollTest();
}

function pct(sorted: number[], p: number) {
  return sorted[Math.min(sorted.length - 1, Math.floor((sorted.length - 1) * p))];
}

/** Listeyi her karede birkaç satır kaydırır, kare sürelerini ölçer. */
async function scrollTest() {
  const el = document.querySelector<HTMLElement>("[data-perf-scroller]");
  if (!el) return mark("scroll", now(), { error: "kaydırıcı bulunamadı" });
  // Pencere yerleşsin; ilk karelerdeki yazı tipi ve düzen işi ölçüme karışmasın.
  const stalled = () => mark("scroll", now(), { error: "pencere arka planda kaldı; kareler durdu" });
  for (let i = 0; i < 30; i++) if ((await frameOrStall()) === null) return stalled();
  const step = 96; // px/kare: hızlı bir dokunmatik yüzey kaydırması
  const deltas: number[] = [];
  let dir = 1;
  let prev = await frame();
  const end = prev + 6000;
  while (prev < end) {
    const max = el.scrollHeight - el.clientHeight;
    let next = el.scrollTop + dir * step;
    if (next >= max || next <= 0) {
      dir = -dir;
      next = Math.max(0, Math.min(max, next));
    }
    el.scrollTop = next;
    const t = await frameOrStall();
    if (t === null) return stalled();
    deltas.push(t - prev);
    prev = t;
  }
  const s = [...deltas].sort((a, b) => a - b);
  const vsync = pct(s, 0.5);
  const total = deltas.reduce((a, b) => a + b, 0);
  mark("scroll", now(), {
    frames: deltas.length,
    fps: Math.round((deltas.length / total) * 1000 * 10) / 10,
    vsync_ms: round(vsync),
    p95_ms: round(pct(s, 0.95)),
    p99_ms: round(pct(s, 0.99)),
    max_ms: round(s[s.length - 1]),
    // Ekranın kendi kare aralığının 1,5 katından uzun süren kareler: kaçırılmış kare.
    dropped: deltas.filter((d) => d > vsync * 1.5).length,
    over_33ms: deltas.filter((d) => d > 33.4).length,
    scroll_height: el.scrollHeight,
  });
}

const round = (n: number) => Math.round(n * 100) / 100;
