import type { Queue, Record, Stage } from "@/lib/engine";
import { formatBytes, formatEta } from "@/lib/utils";
import { sortValue, type ColumnId, type Ctx } from "@/lib/columns";
import { explanationOf } from "@/lib/explain";
import { locale, t } from "@/lib/i18n";

/** Depodaki kayıt + yalnızca canlıyken anlamlı alanlar. */
export interface Item extends Record {
  bps: number;
  live: number;
  /** Video işinin adımı (birleştirme, dönüştürme). */
  stage?: Stage;
  /** Galeride inen ve bulunan resim sayısı. */
  items?: [number, number];
  /** BitTorrent isteğe bağlı canlı sütun verileri (B01). */
  up_bps?: number;
  peers?: number;
  ratio?: number;
}

/** Kayıt IPC'den her seferinde yeni gelir; kopyalamak yerine yerinde genişletilir (10.000 kayıtta
 *  ikinci bir nesne kümesi demek, docs/PERF.md). */
export const toItem = (r: Record, prev?: Item): Item =>
  Object.assign(r as Item, {
    bps: r.status === "running" ? (prev?.bps ?? 0) : 0,
    live: r.status === "running" ? (prev?.live ?? 0) : 0,
    stage: r.status === "running" ? prev?.stage : undefined,
    items: r.status === "running" ? prev?.items : undefined,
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
  const needle = q.toLocaleLowerCase(locale());
  const referer = it.settings.headers.find(([k]) => k.toLowerCase() === "referer")?.[1] ?? "";
  return [displayName(it), it.note ?? "", hostOf(it.url), it.url, referer].some((h) => h.toLocaleLowerCase(locale()).includes(needle));
}

/** Üç durumlu sıralama (B02): artan → azalan → yok. */
export type Sort = { key: ColumnId; dir: 1 | -1 } | null;

export const nextSort = (s: Sort, key: ColumnId): Sort => (s?.key !== key ? { key, dir: 1 } : s.dir === 1 ? { key, dir: -1 } : null);

export const remaining = (it: Item) => (it.size && it.bps > 0 ? (it.size - it.downloaded) / it.bps : Infinity);

const collator = new Intl.Collator(locale(), { numeric: true, sensitivity: "base" });

export function sortItems(list: Item[], sort: Sort, view: View, ctx: Ctx): Item[] {
  const out = [...list];
  if (!sort) {
    // Kuyruk görünümünde kuyruk sırası, diğerlerinde en yeni üstte.
    if (view.kind === "queue") out.sort((a, b) => (a.queue_pos ?? 0) - (b.queue_pos ?? 0) || a.id - b.id);
    else out.sort((a, b) => b.created_at - a.created_at || b.id - a.id);
    return out;
  }
  // Anahtar bir kez hesaplanır (10.000 satırda karşılaştırma başına değil).
  const keyed = out.map((it) => ({ it, k: sortValue(sort.key, it, ctx) }));
  keyed.sort((a, b) => {
    const x = a.k;
    const y = b.k;
    const c = typeof x === "string" && typeof y === "string" ? collator.compare(x, y) : x < y ? -1 : x > y ? 1 : 0;
    return c * sort.dir || b.it.id - a.it.id;
  });
  return keyed.map((v) => v.it);
}

/** Satırdaki kısa durum metni. */
export function statusText(it: Item): string {
  const total = it.size;
  const sizeText = `${formatBytes(it.downloaded)}${total ? ` / ${formatBytes(total)}` : ""}`;
  if (it.status === "done") return it.missing ? t("Dosya diskte yok", "File missing from disk") : t("Tamamlandı", "Completed");
  if (it.needs_link) return t("Yeni bağlantı bekliyor", "Waiting for a new link");
  if (it.status === "queued") return it.error_code ? t("Yeniden denenecek", "Will retry") : isQuotaWait(it) ? t("Veri kotası doldu", "Data quota reached") : it.error ? t("Site dinleniyor", "Site cooling down") : it.downloaded ? `${t("Sırada", "Queued")} · ${sizeText}` : t("Sırada", "Queued");
  if (it.status === "paused") return `${it.error ? t("Yarıda kaldı", "Interrupted") : t("Duraklatıldı", "Paused")} · ${sizeText}`;
  if (it.status === "failed") return explanationOf(it.error_code)?.title ?? it.error ?? t("Hata", "Error");
  return busyText(it.stage) ?? itemsText(it.items) ?? sizeText;
}

/** Aktarım dışındaki adımın adı: yüzde ilerlemezken ne yapıldığı görünsün. */
export function stageText(s: Stage): string {
  switch (s) {
    case "preparing":
      return t("Hazırlanıyor…", "Preparing…");
    case "waiting":
      return t("Site dinleniyor, kendiliğinden sürecek…", "Giving the site a break, continues by itself…");
    case "merging":
      return t("Birleştiriliyor…", "Joining…");
    case "converting":
      return t("Tamamlanıyor…", "Finishing…");
    default:
      return t("İndiriliyor", "Downloading");
  }
}

/** Yüzdenin ilerlemediği adımda satırda görünecek yazı; düz aktarımda yok. */
export const busyText = (s: Stage | undefined) => (s && s !== "downloading" ? stageText(s) : null);

/** Galeride ilerleme resim sayısıyla anlatılır: "37 / 120 resim". */
export const itemsText = (i: [number, number] | undefined) => (i ? t(`${i[0]} / ${i[1]} resim`, `${i[0]} of ${i[1]} ${i[1] === 1 ? "image" : "images"}`) : null);

export const etaText = (it: Item) => (it.status === "running" ? formatEta(remaining(it)) : "");

export function formatDate(ms: number) {
  const d = new Date(ms);
  const today = new Date();
  const sameDay = d.toDateString() === today.toDateString();
  return sameDay
    ? d.toLocaleTimeString(locale(), { hour: "2-digit", minute: "2-digit" })
    : d.toLocaleDateString(locale(), { day: "numeric", month: "short", year: d.getFullYear() === today.getFullYear() ? undefined : "numeric" });
}

/** Veri kotası (C12) dolunca kayıt "sırada" bekler; çekirdeğin durum metni bununla başlar. */
export const isQuotaWait = (it: Pick<Record, "status" | "error">) => it.status === "queued" && !!it.error?.startsWith("Veri kotası doldu");
/** Site dinlendirilirken kayıt "sırada" görünür ama görevi sürer. */
export const isResting = (it: Item) => it.status === "queued" && !!it.error;
export const canPause = (it: Item) => it.status === "running" || isResting(it);
/** "Durdur ve sakla" (C02): boyutu bilinmeyen (sonu olmayan) süren akış; gelen kısım dosya olur. */
export const canKeep = (it: Pick<Item, "status" | "size" | "downloaded" | "settings">) => it.status === "running" && !it.settings.gallery && it.size == null && it.downloaded > 0;
export const canResume = (it: Item) => !it.needs_link && (it.status === "paused" || it.status === "failed" || (it.status === "queued" && !isResting(it)));

/** Sade listede bitmeyenler önde, bitenler arkada; her grup kendi sırasını korur. */
export function unfinishedFirst(items: Item[]): Item[] {
  const open = items.filter((x) => x.status !== "done");
  return open.length && open.length < items.length ? [...open, ...items.filter((x) => x.status === "done")] : items;
}
