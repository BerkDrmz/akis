import type { Queue, Record } from "@/lib/engine";
import { formatBytes, formatEta } from "@/lib/utils";

/** Depodaki kayıt + yalnızca canlıyken anlamlı alanlar. */
export interface Item extends Record {
  bps: number;
  live: number;
}

export const toItem = (r: Record, prev?: Item): Item => ({
  ...r,
  bps: r.status === "running" ? (prev?.bps ?? 0) : 0,
  live: r.status === "running" ? (prev?.live ?? 0) : 0,
});

/** Kenar çubuğunda seçili düğüm (B04). */
export type View =
  | { kind: "all" }
  | { kind: "unfinished" }
  | { kind: "finished" }
  | { kind: "queue"; id: number }
  | { kind: "category"; id: string };

export const sameView = (a: View, b: View) =>
  a.kind === b.kind && (a as { id?: unknown }).id === (b as { id?: unknown }).id;

/** Senkronizasyon kuyruğu bitenleri de gösterir; diğer kuyruklar yalnızca bitmemişleri (E01). */
export function inView(it: Item, v: View, queues: Queue[]): boolean {
  switch (v.kind) {
    case "all":
      return true;
    case "unfinished":
      return it.status !== "done";
    case "finished":
      return it.status === "done";
    case "queue": {
      if (it.queue_id !== v.id) return false;
      const q = queues.find((x) => x.id === v.id);
      return q?.kind === "sync" || it.status !== "done";
    }
    case "category":
      return (it.category ?? "general") === v.id;
  }
}

export function displayName(it: Record) {
  if (it.name) return it.name;
  try {
    const last = new URL(it.url).pathname.split("/").filter(Boolean).pop();
    return last ? decodeURIComponent(last) : it.url;
  } catch {
    return it.url;
  }
}

export function hostOf(url: string) {
  try {
    return new URL(url).host;
  } catch {
    return "";
  }
}

/** Arama (B12): ad, açıklama, site, bağlantı ve Referer içinde; büyük/küçük harf ve Türkçe harf duyarsız. */
export function matchesSearch(it: Item, q: string) {
  if (!q) return true;
  const needle = q.toLocaleLowerCase("tr-TR");
  const referer = it.settings.headers.find(([k]) => k.toLowerCase() === "referer")?.[1] ?? "";
  return [displayName(it), it.note ?? "", hostOf(it.url), it.url, referer].some((h) => h.toLocaleLowerCase("tr-TR").includes(needle));
}

export type SortKey = "name" | "size" | "status" | "eta" | "speed" | "queue" | "added";
/** Üç durumlu sıralama (B02): artan → azalan → yok. */
export type Sort = { key: SortKey; dir: 1 | -1 } | null;

export const nextSort = (s: Sort, key: SortKey): Sort => (s?.key !== key ? { key, dir: 1 } : s.dir === 1 ? { key, dir: -1 } : null);

const STATUS_ORDER: { [k in Record["status"]]: number } = { running: 0, queued: 1, paused: 2, failed: 3, done: 4 };

export const remaining = (it: Item) => (it.size && it.bps > 0 ? (it.size - it.downloaded) / it.bps : Infinity);

const collator = new Intl.Collator("tr-TR", { numeric: true, sensitivity: "base" });

export function sortItems(list: Item[], sort: Sort, view: View): Item[] {
  const out = [...list];
  if (!sort) {
    // Kuyruk görünümünde kuyruk sırası, diğerlerinde en yeni üstte.
    if (view.kind === "queue") out.sort((a, b) => (a.queue_pos ?? 0) - (b.queue_pos ?? 0) || a.id - b.id);
    else out.sort((a, b) => b.created_at - a.created_at || b.id - a.id);
    return out;
  }
  const key = (it: Item): number | string => {
    switch (sort.key) {
      case "name":
        return displayName(it);
      case "size":
        return it.size ?? -1;
      case "status":
        return STATUS_ORDER[it.status];
      case "eta":
        return remaining(it);
      case "speed":
        return it.bps;
      case "queue":
        return it.queue_id === null ? Infinity : it.queue_id * 1e9 + (it.queue_pos ?? 0);
      case "added":
        return it.created_at;
    }
  };
  out.sort((a, b) => {
    const x = key(a);
    const y = key(b);
    const c = typeof x === "string" && typeof y === "string" ? collator.compare(x, y) : (x as number) < (y as number) ? -1 : (x as number) > (y as number) ? 1 : 0;
    return c * sort.dir || b.id - a.id;
  });
  return out;
}

/** Satırdaki kısa durum metni. */
export function statusText(it: Item): string {
  const total = it.size;
  const sizeText = `${formatBytes(it.downloaded)}${total ? ` / ${formatBytes(total)}` : ""}`;
  if (it.status === "done") return it.missing ? "Dosya diskte yok" : "Tamamlandı";
  if (it.needs_link) return "Yeni bağlantı bekliyor";
  if (it.status === "queued") return it.error ? "Site dinleniyor" : it.downloaded ? `Sırada · ${sizeText}` : "Sırada";
  if (it.status === "paused") return `${it.error ? "Yarıda kaldı" : "Duraklatıldı"} · ${sizeText}`;
  if (it.status === "failed") return it.error ?? "Hata";
  return sizeText;
}

export const etaText = (it: Item) => (it.status === "running" ? formatEta(remaining(it)) : "");

export function formatDate(ms: number) {
  const d = new Date(ms);
  const today = new Date();
  const sameDay = d.toDateString() === today.toDateString();
  return sameDay
    ? d.toLocaleTimeString("tr-TR", { hour: "2-digit", minute: "2-digit" })
    : d.toLocaleDateString("tr-TR", { day: "numeric", month: "short", year: d.getFullYear() === today.getFullYear() ? undefined : "numeric" });
}

/** Site dinlendirilirken kayıt "sırada" görünür ama görevi sürer. */
export const isResting = (it: Item) => it.status === "queued" && !!it.error;
export const canPause = (it: Item) => it.status === "running" || isResting(it);
export const canResume = (it: Item) => !it.needs_link && (it.status === "paused" || it.status === "failed" || (it.status === "queued" && !isResting(it)));
