import { useEffect, useLayoutEffect, useRef, useState } from "react";
import { ArrowDown, ArrowUp, CheckCircle2, Clock, FileQuestion, Link2, Pause, ShieldAlert, TriangleAlert, ArrowDownToLine } from "lucide-react";
import type { Queue } from "@/lib/engine";
import { displayName, etaText, formatDate, statusText, type Item, type Sort, type SortKey } from "@/lib/view";
import { dragOut } from "@/lib/drag";
import { cn, formatBytes } from "@/lib/utils";

const ROW = 34;
/** Görünür alanın üstünde ve altında hazır tutulan satır sayısı. */
const OVERSCAN = 8;

/** `minWidth`: liste bundan darsa sütun gizlenir (ayrıntı paneli açıkken taşmasın). */
type Column = { key: SortKey; label: string; width: string; align?: "right"; minWidth?: number };
const COLUMNS: Column[] = [
  { key: "name", label: "Ad", width: "minmax(9rem,1fr)" },
  { key: "size", label: "Boyut", width: "5.5rem", align: "right" },
  { key: "status", label: "Durum", width: "minmax(8rem,13rem)" },
  { key: "eta", label: "Kalan", width: "5rem", align: "right", minWidth: 560 },
  { key: "speed", label: "Hız", width: "5.5rem", align: "right" },
  { key: "queue", label: "Kuyruk", width: "7rem", minWidth: 760 },
  { key: "added", label: "Eklendi", width: "5rem", align: "right", minWidth: 660 },
];

type Props = {
  items: Item[];
  queues: Queue[];
  sort: Sort;
  onSort: (k: SortKey) => void;
  selected: Set<number>;
  onSelect: (ids: Set<number>, focus: number | null) => void;
  focus: number | null;
  /** Enter. */
  onActivate: (it: Item) => void;
  /** Çift tıklama (davranışı ayardan). */
  onDoubleClick: (it: Item) => void;
  /** Alt+Enter. */
  onProperties: (it: Item) => void;
  /** F2. */
  onRename: (it: Item) => void;
  /** Sağ tık, menü tuşu veya Shift+F10; konum pencere koordinatında. */
  onMenu: (it: Item, x: number, y: number) => void;
  /** Delete (yalnızca listeden) veya Shift+Delete (dosyayla çöpe). */
  onDelete: (withFile: boolean) => void;
  onTogglePause: () => void;
  /** Kuyruk görünümünde sürükleyerek sıralama (E06): `ids`, `before` kaydının önüne. */
  onReorder?: (ids: number[], before: number | null) => void;
};

function StatusIcon({ it }: { it: Item }) {
  const c = "size-4 shrink-0";
  if (it.status === "done" && !it.missing && it.checks.some((c) => !c.ok)) return <ShieldAlert className={cn(c, "text-amber-500")} aria-label="Özet uyuşmuyor" />;
  if (it.status === "done") return it.missing ? <FileQuestion className={cn(c, "text-muted-foreground")} aria-hidden /> : <CheckCircle2 className={cn(c, "text-success")} aria-hidden />;
  if (it.status === "failed") return <TriangleAlert className={cn(c, "text-destructive")} aria-hidden />;
  if (it.needs_link) return <Link2 className={cn(c, "text-primary")} aria-hidden />;
  if (it.status === "queued") return <Clock className={cn(c, "text-muted-foreground")} aria-hidden />;
  if (it.status === "paused") return <Pause className={cn(c, "text-muted-foreground")} aria-hidden />;
  return <ArrowDownToLine className={cn(c, "text-primary")} aria-hidden />;
}

/** Sanallaştırılmış indirme listesi (B01, B02, B12): 10.000 satırda da yalnızca görünenler çizilir. */
export function DownloadTable({ items, queues, sort, onSort, selected, onSelect, focus, onActivate, onDoubleClick, onProperties, onRename, onMenu, onDelete, onTogglePause, onReorder }: Props) {
  const scroller = useRef<HTMLDivElement>(null);
  const [scrollTop, setScrollTop] = useState(0);
  const [height, setHeight] = useState(400);
  const [width, setWidth] = useState(1000);
  const anchor = useRef<number | null>(null);
  const typed = useRef({ text: "", at: 0 });
  const [dropBefore, setDropBefore] = useState<number | null | undefined>(undefined);

  useLayoutEffect(() => {
    const el = scroller.current;
    if (!el) return;
    const measure = () => {
      setHeight(el.clientHeight);
      setWidth(el.clientWidth);
    };
    const ro = new ResizeObserver(measure);
    ro.observe(el);
    measure();
    return () => ro.disconnect();
  }, []);

  const indexOf = (id: number | null) => (id === null ? -1 : items.findIndex((x) => x.id === id));

  // Odaklanan satır görünür kalsın.
  useEffect(() => {
    const i = indexOf(focus);
    const el = scroller.current;
    if (i < 0 || !el) return;
    const top = i * ROW;
    if (top < el.scrollTop) el.scrollTop = top;
    else if (top + ROW > el.scrollTop + el.clientHeight - ROW) el.scrollTop = top + 2 * ROW - el.clientHeight;
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [focus]);

  function click(e: React.MouseEvent, it: Item) {
    if (e.shiftKey && anchor.current !== null) {
      const a = indexOf(anchor.current);
      const b = indexOf(it.id);
      const [lo, hi] = a < b ? [a, b] : [b, a];
      const next = new Set(e.metaKey || e.ctrlKey ? selected : []);
      for (let i = Math.max(lo, 0); i <= hi; i++) next.add(items[i].id);
      onSelect(next, it.id);
      return;
    }
    anchor.current = it.id;
    if (e.metaKey || e.ctrlKey) {
      const next = new Set(selected);
      if (next.has(it.id)) next.delete(it.id);
      else next.add(it.id);
      onSelect(next, it.id);
    } else onSelect(new Set([it.id]), it.id);
  }

  function move(to: number, extend: boolean) {
    if (items.length === 0) return;
    const i = Math.max(0, Math.min(items.length - 1, to));
    const id = items[i].id;
    if (extend && anchor.current !== null) {
      const a = indexOf(anchor.current);
      const [lo, hi] = a < i ? [a, i] : [i, a];
      onSelect(new Set(items.slice(lo, hi + 1).map((x) => x.id)), id);
    } else {
      anchor.current = id;
      onSelect(new Set([id]), id);
    }
  }

  function key(e: React.KeyboardEvent) {
    const i = indexOf(focus);
    const page = Math.max(1, Math.floor(height / ROW) - 1);
    const mod = e.metaKey || e.ctrlKey;
    switch (e.key) {
      case "ArrowDown":
        move(i + 1, e.shiftKey);
        break;
      case "ArrowUp":
        move(i < 0 ? 0 : i - 1, e.shiftKey);
        break;
      case "PageDown":
        move(i + page, e.shiftKey);
        break;
      case "PageUp":
        move(i - page, e.shiftKey);
        break;
      case "Home":
        move(0, e.shiftKey);
        break;
      case "End":
        move(items.length - 1, e.shiftKey);
        break;
      case "a":
        if (!mod) return typeAhead(e);
        onSelect(new Set(items.map((x) => x.id)), focus);
        break;
      case "Delete":
      case "Backspace":
        if (selected.size === 0) return;
        onDelete(e.shiftKey);
        break;
      case "Enter":
        if (i >= 0) (e.altKey ? onProperties : onActivate)(items[i]);
        break;
      case "F2":
        if (i >= 0) onRename(items[i]);
        break;
      case "F10":
        if (!e.shiftKey) return;
        menuAtFocus(i);
        break;
      case "ContextMenu":
        menuAtFocus(i);
        break;
      case " ":
        onTogglePause();
        break;
      case "Escape":
        onSelect(new Set(), null);
        break;
      default:
        return typeAhead(e);
    }
    e.preventDefault();
  }

  /** Klavyeyle menü: odaklı satırın adının yanında açılır. */
  function menuAtFocus(i: number) {
    const el = scroller.current;
    if (i < 0 || !el) return;
    const r = el.getBoundingClientRect();
    onMenu(items[i], r.left + 48, r.top + i * ROW - el.scrollTop + ROW);
  }

  /** Yazarak hızlı atlama (B12): ada göre. */
  function typeAhead(e: React.KeyboardEvent) {
    if (e.key.length !== 1 || e.metaKey || e.ctrlKey || e.altKey) return;
    const now = Date.now();
    const t = typed.current;
    t.text = now - t.at > 800 ? e.key : t.text + e.key;
    t.at = now;
    const needle = t.text.toLocaleLowerCase("tr-TR");
    const hit = items.find((x) => displayName(x).toLocaleLowerCase("tr-TR").startsWith(needle));
    if (hit) {
      anchor.current = hit.id;
      onSelect(new Set([hit.id]), hit.id);
    }
    e.preventDefault();
  }

  const columns = COLUMNS.filter((c) => !c.minWidth || width >= c.minWidth);
  const shown = new Set(columns.map((c) => c.key));
  const GRID = columns.map((c) => c.width).join(" ");
  const first = Math.max(0, Math.floor(scrollTop / ROW) - OVERSCAN);
  const last = Math.min(items.length, Math.ceil((scrollTop + height) / ROW) + OVERSCAN);
  const queueName = (id: number | null) => (id === null ? "" : (queues.find((q) => q.id === id)?.name ?? ""));

  return (
    <div
      role="grid"
      aria-label="İndirmeler"
      aria-rowcount={items.length + 1}
      aria-multiselectable="true"
      tabIndex={0}
      onKeyDown={key}
      className="flex min-h-0 flex-1 flex-col outline-none focus-visible:ring-2 focus-visible:ring-ring focus-visible:ring-inset"
    >
      <div role="row" aria-rowindex={1} className="grid shrink-0 border-b border-border px-3 text-xs text-muted-foreground" style={{ gridTemplateColumns: GRID }}>
        {columns.map((c) => {
          const active = sort?.key === c.key;
          return (
            <div key={c.key} role="columnheader" aria-sort={active ? (sort!.dir === 1 ? "ascending" : "descending") : "none"}>
              <button
                type="button"
                tabIndex={-1}
                onClick={() => onSort(c.key)}
                className={cn("flex h-8 w-full items-center gap-1 px-1.5 font-medium hover:text-foreground", c.align === "right" && "justify-end", active && "text-foreground")}
              >
                {c.label}
                {active && (sort!.dir === 1 ? <ArrowUp className="size-3" aria-hidden /> : <ArrowDown className="size-3" aria-hidden />)}
              </button>
            </div>
          );
        })}
      </div>
      <div
        ref={scroller}
        className="relative min-h-0 flex-1 overflow-y-auto"
        onScroll={(e) => setScrollTop(e.currentTarget.scrollTop)}
        onDragOver={onReorder ? (e) => e.dataTransfer.types.includes("application/x-akis-ids") && e.preventDefault() : undefined}
        onDragLeave={() => setDropBefore(undefined)}
        onDrop={
          onReorder
            ? (e) => {
                const raw = e.dataTransfer.getData("application/x-akis-ids");
                if (raw && dropBefore !== undefined) onReorder(JSON.parse(raw) as number[], dropBefore);
                setDropBefore(undefined);
              }
            : undefined
        }
      >
        <div style={{ height: items.length * ROW }} className="relative">
          {items.slice(first, last).map((it, k) => {
            const i = first + k;
            const sel = selected.has(it.id);
            const pct = it.size ? Math.min(100, (it.downloaded / it.size) * 100) : null;
            return (
              <div
                key={it.id}
                role="row"
                aria-rowindex={i + 2}
                aria-selected={sel}
                draggable
                onDragStart={(e) => {
                  const ids = sel ? [...selected] : [it.id];
                  // Bitmiş dosyalar sistemin sürüklemesiyle dışarı gider (B08): Finder, masaüstü,
                  // e-posta dosyanın kendisini alır. Kuyruk sıralamasında ve yarım dosyalarda
                  // pencere içi sürükleme sürer.
                  const files = items.filter((x) => ids.includes(x.id) && x.status === "done" && !x.missing);
                  if (!onReorder && files.length === ids.length) {
                    e.preventDefault();
                    dragOut(ids).catch(() => {});
                    return;
                  }
                  e.dataTransfer.setData("application/x-akis-ids", JSON.stringify(ids));
                  e.dataTransfer.setData("text/uri-list", it.url);
                  e.dataTransfer.effectAllowed = "copyMove";
                }}
                onDragOver={
                  onReorder
                    ? (e) => {
                        const r = e.currentTarget.getBoundingClientRect();
                        const after = e.clientY > r.top + r.height / 2;
                        setDropBefore(after ? (items[i + 1]?.id ?? null) : it.id);
                      }
                    : undefined
                }
                onClick={(e) => click(e, it)}
                onDoubleClick={() => onDoubleClick(it)}
                onContextMenu={(e) => {
                  e.preventDefault();
                  if (!sel) {
                    anchor.current = it.id;
                    onSelect(new Set([it.id]), it.id);
                  }
                  onMenu(it, e.clientX, e.clientY);
                }}
                className={cn(
                  "absolute inset-x-0 grid items-center px-3 text-sm tabular-nums",
                  sel ? "bg-primary/12" : i % 2 ? "bg-muted/40" : "",
                  focus === it.id && "outline-1 -outline-offset-1 outline-primary/60",
                  it.missing && "opacity-55",
                )}
                style={{ top: i * ROW, height: ROW, gridTemplateColumns: GRID }}
                title={it.error ?? it.url}
              >
                {onReorder && dropBefore === it.id && <span className="pointer-events-none absolute inset-x-2 top-0 h-0.5 rounded bg-primary" aria-hidden />}
                <div role="gridcell" className="flex min-w-0 items-center gap-2 px-1.5">
                  <StatusIcon it={it} />
                  <span className="truncate">{displayName(it)}</span>
                  {it.pending_name && <span className="shrink-0 truncate text-xs text-muted-foreground" title="İndirme bitince bu ad verilecek">→ {it.pending_name}</span>}
                </div>
                <div role="gridcell" className="truncate px-1.5 text-right text-muted-foreground">
                  {it.size ? formatBytes(it.size) : it.downloaded ? formatBytes(it.downloaded) : ""}
                </div>
                <div role="gridcell" className="min-w-0 px-1.5">
                  {it.status === "done" || pct === null || it.status === "failed" ? (
                    <span className={cn("block truncate text-xs", it.status === "failed" ? "text-destructive" : "text-muted-foreground")}>{statusText(it)}</span>
                  ) : (
                    <div className="grid gap-0.5">
                      <span className="truncate text-[11px] leading-none text-muted-foreground">{statusText(it)}</span>
                      <div className="h-1 overflow-hidden rounded-full bg-muted" role="progressbar" aria-valuemin={0} aria-valuemax={100} aria-valuenow={Math.round(pct)}>
                        <div className={cn("h-full rounded-full transition-[width] duration-300", it.status === "running" ? "bg-primary" : "bg-muted-foreground")} style={{ width: `${pct}%` }} />
                      </div>
                    </div>
                  )}
                </div>
                {shown.has("eta") && <div role="gridcell" className="truncate px-1.5 text-right text-xs text-muted-foreground">{etaText(it)}</div>}
                <div role="gridcell" className="truncate px-1.5 text-right text-xs text-muted-foreground">{it.status === "running" && it.bps > 0 ? `${formatBytes(it.bps)}/s` : ""}</div>
                {shown.has("queue") && <div role="gridcell" className="truncate px-1.5 text-xs text-muted-foreground">{queueName(it.queue_id)}</div>}
                {shown.has("added") && <div role="gridcell" className="truncate px-1.5 text-right text-xs text-muted-foreground">{formatDate(it.created_at)}</div>}
              </div>
            );
          })}
          {onReorder && dropBefore === null && <span className="pointer-events-none absolute inset-x-5 h-0.5 rounded bg-primary" style={{ top: items.length * ROW - 1 }} aria-hidden />}
        </div>
      </div>
    </div>
  );
}
