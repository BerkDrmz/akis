import { categoryName, cellText, DEF, queueName, type ColumnId, type Ctx } from "@/lib/columns";
import { displayName, hostOf, type Item } from "@/lib/view";
import { t, locale } from "@/lib/i18n";
import { queueName as shownQueue, categoryName as shownCategory } from "@/lib/names";
import { formatBytes } from "@/lib/utils";

/** Sütun süzgeci (B03). */
export type Filter =
  | { kind: "text"; value: string }
  | { kind: "set"; values: string[] }
  | { kind: "range"; min: number | null; max: number | null }
  | { kind: "date"; within: DateWithin };

export type DateWithin = "today" | "7d" | "30d" | "older" | "never";

export type Filters = Partial<{ [k in ColumnId]: Filter }>;

export const DATE_CHOICES: { value: DateWithin; label: string }[] = [
  { value: "today", label: t("Bugün", "Today") },
  { value: "7d", label: t("Son 7 gün", "Last 7 days") },
  { value: "30d", label: t("Son 30 gün", "Last 30 days") },
  { value: "older", label: t("30 günden eski", "Older than 30 days") },
  { value: "never", label: t("Hiç", "Never") },
];

export const STATUS_CHOICES: { value: string; label: string }[] = [
  { value: "running", label: t("İniyor", "Downloading") },
  { value: "queued", label: t("Sırada", "Queued") },
  { value: "paused", label: t("Duraklatıldı", "Paused") },
  { value: "failed", label: t("Hata", "Error") },
  { value: "done", label: t("Tamamlandı", "Completed") },
  { value: "missing", label: t("Diskte yok", "Not on disk") },
];

const fold = (s: string) => s.toLocaleLowerCase(locale());

/** Küme süzgecinde satırın değeri: seçeneklerle aynı biçimde. */
export function setKey(id: ColumnId, it: Item): string {
  switch (id) {
    case "status":
      return it.status === "done" && it.missing ? "missing" : it.status;
    case "queue":
      return it.queue_id === null ? "none" : String(it.queue_id);
    case "category":
      return it.category ?? "general";
    case "site":
      return hostOf(it.url);
    case "folder":
      return it.dir;
    default:
      return "";
  }
}

function dateOf(id: ColumnId, it: Item): number | null {
  return id === "added" ? it.created_at : id === "last" ? it.started_at : null;
}

const DAY = 86_400_000;

export function inDate(t: number | null, within: DateWithin, now = Date.now()) {
  if (within === "never") return t === null;
  if (t === null) return false;
  const start = new Date(now);
  start.setHours(0, 0, 0, 0);
  switch (within) {
    case "today":
      return t >= start.getTime();
    case "7d":
      return t >= start.getTime() - 6 * DAY;
    case "30d":
      return t >= start.getTime() - 29 * DAY;
    case "older":
      return t < start.getTime() - 29 * DAY;
  }
}

export function matches(id: ColumnId, f: Filter, it: Item, ctx: Ctx): boolean {
  switch (f.kind) {
    case "text": {
      const needle = fold(f.value.trim());
      if (!needle) return true;
      const hay = id === "name" ? displayName(it) : cellText(id, it, ctx);
      return fold(hay).includes(needle);
    }
    case "set":
      return f.values.includes(setKey(id, it));
    case "range": {
      const n = it.size ?? it.downloaded;
      return (f.min === null || n >= f.min) && (f.max === null || n <= f.max);
    }
    case "date":
      return inDate(dateOf(id, it), f.within);
  }
}

/** Boş metin ve sınırsız aralık süzmez; küme ve tarih her zaman süzer. */
export const isActive = (f: Filter | undefined): f is Filter =>
  !!f && (f.kind === "text" ? !!f.value.trim() : f.kind === "range" ? f.min !== null || f.max !== null : true);

export function matchesFilters(it: Item, filters: Filters, ctx: Ctx) {
  for (const [id, f] of Object.entries(filters) as [ColumnId, Filter | undefined][]) {
    if (isActive(f) && !matches(id, f, it, ctx)) return false;
  }
  return true;
}

export const activeCount = (filters: Filters) => Object.values(filters).filter(isActive).length;

/** Küme süzgecinin seçenekleri: sabit olanlar ya da listedeki değerler (sayılarıyla). */
export function setOptions(id: ColumnId, items: Item[], ctx: Ctx): { value: string; label: string; count: number }[] {
  const counts = new Map<string, number>();
  for (const it of items) {
    const k = setKey(id, it);
    counts.set(k, (counts.get(k) ?? 0) + 1);
  }
  const fixed =
    id === "status"
      ? STATUS_CHOICES
      : id === "queue"
        ? [{ value: "none", label: t("Kuyruk yok", "No queue") }, ...ctx.queues.map((q) => ({ value: String(q.id), label: shownQueue(q) }))]
        : id === "category"
          ? ctx.categories.map((c) => ({ value: c.id, label: shownCategory(c) }))
          : null;
  if (fixed) return fixed.map((o) => ({ ...o, count: counts.get(o.value) ?? 0 }));
  return [...counts.entries()]
    .map(([value, count]) => ({ value, label: value || "—", count }))
    .sort((a, b) => b.count - a.count || a.label.localeCompare(b.label, locale()));
}

/** Süzgeç çubuğundaki kısa açıklama: "Durum: Hata, Sırada". */
export function describe(id: ColumnId, f: Filter, ctx: Ctx): string {
  const label = DEF[id].label;
  switch (f.kind) {
    case "text":
      return `${label}: "${f.value.trim()}"`;
    case "set": {
      if (f.values.length === 0) return `${label}: ${t("hiçbiri", "none")}`;
      const name = (v: string) =>
        id === "status"
          ? (STATUS_CHOICES.find((c) => c.value === v)?.label ?? v)
          : id === "queue"
            ? v === "none"
              ? t("Kuyruk yok", "No queue")
              : queueName(Number(v), ctx)
            : id === "category"
              ? categoryName(v, ctx)
              : v;
      // Sabit listede dışarıda kalan azsa onu söylemek daha kısa: "Durum: Tamamlandı dışında".
      if (id === "status") {
        const out = STATUS_CHOICES.filter((c) => !f.values.includes(c.value));
        if (out.length > 0 && out.length < f.values.length) return t(`${label}: ${out.map((c) => c.label).join(", ")} dışında`, `${label}: all except ${out.map((c) => c.label).join(", ")}`);
      }
      const names = f.values.map(name);
      return `${label}: ${names.length > 2 ? `${names.slice(0, 2).join(", ")} +${names.length - 2}` : names.join(", ")}`;
    }
    case "range":
      return `${label}: ${f.min !== null ? `≥ ${formatBytes(f.min)}` : ""}${f.min !== null && f.max !== null ? " · " : ""}${f.max !== null ? `≤ ${formatBytes(f.max)}` : ""}`;
    case "date":
      return `${label}: ${DATE_CHOICES.find((c) => c.value === f.within)?.label}`;
  }
}
