import type { Category, ColumnPref, Queue } from "@/lib/engine";
import { displayName, etaText, formatDate, hostOf, remaining, statusText, type Item } from "@/lib/view";
import { formatBytes, formatEta, formatSpeed } from "@/lib/utils";
import { t } from "@/lib/i18n";
import { queueName as shownQueue, categoryName as shownCategory } from "@/lib/names";

/** Liste sütunları (B01): HTTP + isteğe bağlı BitTorrent sütunları (gönderme hızı, eş, oran). */
export type ColumnId =
  | "name"
  | "size"
  | "status"
  | "eta"
  | "speed"
  | "up_speed"
  | "peers"
  | "ratio"
  | "queue"
  | "category"
  | "site"
  | "added"
  | "last"
  | "duration"
  | "note"
  | "folder";

/** Sütunun süzgeç türü (B03); canlı değerlerde (hız, kalan) yok. */
export type FilterKind = "text" | "set" | "range" | "date";

export type ColumnDef = {
  id: ColumnId;
  label: string;
  /** Sütunlar penceresinde ve ekran okuyucuda uzun ad. */
  long?: string;
  width: number;
  min: number;
  align?: "right";
  filter?: FilterKind;
  /** Gizlenemez (ad). */
  fixed?: boolean;
};

export const COLUMN_DEFS: ColumnDef[] = [
  { id: "name", label: t("Ad", "Name"), long: t("Dosya adı", "File name"), width: 240, min: 120, filter: "text", fixed: true },
  { id: "size", label: t("Boyut", "Size"), width: 84, min: 56, align: "right", filter: "range" },
  { id: "status", label: t("Durum", "Status"), width: 190, min: 96, filter: "set" },
  { id: "eta", label: t("Kalan", "Left"), long: t("Kalan süre", "Time left"), width: 76, min: 52, align: "right" },
  { id: "speed", label: t("Hız", "Speed"), long: t("Aktarım hızı", "Transfer speed"), width: 84, min: 56, align: "right" },
  { id: "up_speed", label: t("Yükleme", "Upload"), long: t("Yükleme hızı", "Upload speed"), width: 84, min: 56, align: "right" },
  { id: "peers", label: t("Eş", "Peers"), long: t("Bağlı eşler", "Connected peers"), width: 64, min: 48, align: "right" },
  { id: "ratio", label: t("Oran", "Ratio"), long: t("Paylaşım oranı", "Share ratio"), width: 64, min: 48, align: "right" },
  { id: "queue", label: t("Kuyruk", "Queue"), width: 110, min: 64, filter: "set" },
  { id: "category", label: t("Kategori", "Category"), width: 110, min: 64, filter: "set" },
  { id: "site", label: t("Site", "Site"), long: t("Kaynak site", "Source site"), width: 140, min: 64, filter: "set" },
  { id: "added", label: t("Eklendi", "Added"), long: t("Eklenme tarihi", "Date added"), width: 84, min: 56, align: "right", filter: "date" },
  { id: "last", label: t("Son deneme", "Last try"), width: 112, min: 56, align: "right", filter: "date" },
  { id: "duration", label: t("Süre", "Duration"), long: t("İndirme süresi", "Download duration"), width: 84, min: 52, align: "right" },
  { id: "note", label: t("Açıklama", "Note"), width: 180, min: 64, filter: "text" },
  { id: "folder", label: t("Klasör", "Folder"), long: t("Kaydedildiği klasör", "Saved to folder"), width: 200, min: 64, filter: "set" },
];

export const DEF: { [k in ColumnId]: ColumnDef } = Object.fromEntries(COLUMN_DEFS.map((c) => [c.id, c])) as { [k in ColumnId]: ColumnDef };

const DEFAULT_VISIBLE: ColumnId[] = ["name", "size", "status", "eta", "speed", "added"];

export const DEFAULT_LAYOUT: ColumnPref[] = COLUMN_DEFS.map((c) => ({ id: c.id, visible: DEFAULT_VISIBLE.includes(c.id), width: null }));

export type Col = ColumnDef & { visible: boolean; w: number };

/** Kayıtlı düzen + bilinen sütunlar: bilinmeyen atlanır, yeni sütunlar sona (gizli) eklenir. */
export function resolveLayout(saved: ColumnPref[] | undefined): Col[] {
  const base = saved && saved.length ? saved : DEFAULT_LAYOUT;
  const out: Col[] = [];
  for (const p of base) {
    const d = DEF[p.id as ColumnId];
    if (!d || out.some((c) => c.id === d.id)) continue;
    out.push({ ...d, visible: d.fixed || p.visible, w: Math.max(d.min, p.width ?? d.width) });
  }
  for (const d of COLUMN_DEFS) if (!out.some((c) => c.id === d.id)) out.push({ ...d, visible: false, w: d.width });
  return out;
}

export const toPrefs = (cols: Col[]): ColumnPref[] => cols.map((c) => ({ id: c.id, visible: c.visible, width: c.w === DEF[c.id].width ? null : Math.round(c.w) }));

/** Grid şablonu: ad sütunu boş yeri doldurur (en az kendi genişliği), diğerleri sabit. */
export const gridTemplate = (cols: Col[]) => cols.map((c) => (c.id === "name" ? `minmax(${c.w}px,1fr)` : `${c.w}px`)).join(" ");

/** Dar pencerede okunur kalan en küçük genişlikler. */
const TIGHT: { [k in ColumnId]?: number } = { name: 160, status: 150, eta: 60, speed: 76 };

/**
 * Pencereye sığmayan listede sütunlar orantılı daralır; elle boyutlandırılanlar olduğu gibi
 * kalır. Yine sığmazsa liste yana kayar.
 */
export function fitCols(cols: Col[], avail: number): Col[] {
  const over = totalWidth(cols) - avail;
  if (avail <= 0 || over <= 0) return cols;
  const slack = (c: Col) => (c.w === DEF[c.id].width ? Math.max(0, c.w - (TIGHT[c.id] ?? c.w)) : 0);
  const total = cols.reduce((n, c) => n + slack(c), 0);
  if (total === 0) return cols;
  const k = Math.min(1, over / total);
  return cols.map((c) => ({ ...c, w: Math.floor(c.w - slack(c) * k) }));
}

export const totalWidth = (cols: Col[]) => cols.reduce((n, c) => n + c.w, 0);

/** Geçen indirme süresi (ms): biten denemeler + sürenin şu ana kadarki kısmı. */
export const activeMs = (it: Item, now = Date.now()) => it.active_ms + (it.status === "running" && it.started_at ? Math.max(0, now - it.started_at) : 0);

/** Klasörün son iki parçası; tam yol `title` ile. */
export function shortDir(dir: string) {
  const parts = dir.split(/[\\/]/).filter(Boolean);
  return parts.length > 2 ? `…/${parts.slice(-2).join("/")}` : dir;
}

export type Ctx = { queues: Queue[]; categories: Category[] };

export const queueName = (id: number | null, ctx: Ctx) => {
  const q = id === null ? undefined : ctx.queues.find((x) => x.id === id);
  return q ? shownQueue(q) : "";
};
export const categoryName = (id: string | null, ctx: Ctx) => {
  const c = ctx.categories.find((x) => x.id === (id ?? "general"));
  return c ? shownCategory(c) : (id ?? "");
};

/** Hücrenin düz metni (sığdırma, kopyalama, süzgeç için). */
export function cellText(id: ColumnId, it: Item, ctx: Ctx): string {
  switch (id) {
    case "name":
      return displayName(it);
    case "size":
      return it.size ? formatBytes(it.size) : it.downloaded ? formatBytes(it.downloaded) : "";
    case "status":
      return statusText(it);
    case "eta":
      return etaText(it);
    case "speed":
      return it.status === "running" && it.bps > 0 ? formatSpeed(it.bps) : "";
    case "up_speed":
      return it.up_bps && it.up_bps > 0 ? formatSpeed(it.up_bps) : "";
    case "peers":
      return it.peers !== undefined && it.peers > 0 ? String(it.peers) : "";
    case "ratio":
      return it.ratio !== undefined ? it.ratio.toFixed(2) : "";
    case "queue":
      return queueName(it.queue_id, ctx);
    case "category":
      return categoryName(it.category, ctx);
    case "site":
      return hostOf(it.url);
    case "added":
      return formatDate(it.created_at);
    case "last":
      return it.started_at ? formatDate(it.started_at) : "";
    case "duration": {
      const ms = activeMs(it);
      return ms >= 1000 ? formatEta(ms / 1000) : "";
    }
    case "note":
      return it.note ?? "";
    case "folder":
      return shortDir(it.dir);
  }
}

const STATUS_ORDER: { [k in Item["status"]]: number } = { running: 0, queued: 1, paused: 2, failed: 3, done: 4 };

/** Sıralama anahtarı (B02). */
export function sortValue(id: ColumnId, it: Item, ctx: Ctx): number | string {
  switch (id) {
    case "name":
      return displayName(it);
    case "size":
      return it.size ?? -1;
    case "status":
      return STATUS_ORDER[it.status] + (it.missing ? 0.5 : 0);
    case "eta":
      return remaining(it);
    case "speed":
      return it.bps;
    case "up_speed":
      return it.up_bps ?? 0;
    case "peers":
      return it.peers ?? 0;
    case "ratio":
      return it.ratio ?? -1;
    case "queue":
      return it.queue_id === null ? Infinity : it.queue_id * 1e9 + (it.queue_pos ?? 0);
    case "category":
      return categoryName(it.category, ctx);
    case "site":
      return hostOf(it.url);
    case "added":
      return it.created_at;
    case "last":
      return it.started_at ?? -1;
    case "duration":
      return activeMs(it);
    case "note":
      return it.note ?? "";
    case "folder":
      return it.dir;
  }
}
