import { useId, useLayoutEffect, useRef, useState } from "react";
import { ArrowDown, ArrowUp, CheckCircle2, Columns3, Clock, File, FileQuestion, Filter as FilterIcon, HatGlasses, Link2, Pause, ShieldAlert, TriangleAlert, ArrowDownToLine } from "lucide-react";
import { ICONS } from "@/components/add/parts";
import { cellText, DEF, fitCols, gridTemplate, shortDir, totalWidth, type Col, type ColumnId, type Ctx } from "@/lib/columns";
import { isActive, type Filters } from "@/lib/filters";
import { displayName, statusText, type Item, type Sort } from "@/lib/view";
import { dragOut } from "@/lib/drag";
import { cn } from "@/lib/utils";
import { useExplanations } from "@/lib/explain";
import { useAppearance } from "@/lib/appearance";
import { locale, t } from "@/lib/i18n";

/** Satır yüksekliği %100 yazı boyutunda; büyük yazıda birlikte büyür (O01). */
const ROW_BASE = 34;
/** Görünür alanın üstünde ve altında hazır tutulan satır sayısı. */
const OVERSCAN = 8;
/** Satırın yatay iç boşluğu: solda 12, sağda "Sütunlar" düğmesine 36. */
const PAD = 48;

type Props = {
  items: Item[];
  ctx: Ctx;
  /** Sütun düzeni (B02): sıra, görünürlük, genişlik. */
  columns: Col[];
  /** Taşıma, boyutlandırma, sığdırma; `persist` bırakınca (sürüklerken yalnızca görünüm). */
  onColumns: (cols: Col[], persist: boolean) => void;
  /** Sütun başlığında sağ tık. */
  onHeaderMenu: (id: ColumnId, x: number, y: number) => void;
  /** "Sütunlar" penceresi. */
  onColumnsDialog: () => void;
  filters: Filters;
  /** Huni (B03); konum başlık hücresinin altı. */
  onFilter: (id: ColumnId, x: number, y: number) => void;
  sort: Sort;
  onSort: (k: ColumnId) => void;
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
  /** Ctrl+M (macOS ⇧⌘M): taşı. */
  onMove?: (it: Item) => void;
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
  if (it.status === "done" && !it.missing && it.checks.some((c) => !c.ok)) return <ShieldAlert className={cn(c, "text-amber-500")} aria-label={t("Özet uyuşmuyor", "Checksum mismatch")} />;
  if (it.status === "done") return it.missing ? <FileQuestion className={cn(c, "text-muted-foreground")} aria-hidden /> : <CheckCircle2 className={cn(c, "text-success")} aria-hidden />;
  if (it.status === "failed") return <TriangleAlert className={cn(c, "text-destructive")} aria-hidden />;
  if (it.needs_link) return <Link2 className={cn(c, "text-primary")} aria-hidden />;
  if (it.status === "queued") return <Clock className={cn(c, "text-muted-foreground")} aria-hidden />;
  if (it.status === "paused") return <Pause className={cn(c, "text-muted-foreground")} aria-hidden />;
  return <ArrowDownToLine className={cn(c, "text-primary")} aria-hidden />;
}

function TypeIcon({ it }: { it: Item }) {
  const Icon = ICONS[it.category ?? ""] ?? File;
  return <Icon className="size-4 shrink-0 text-muted-foreground/80" strokeWidth={1.7} aria-hidden />;
}

/** Sütunu içeriğine sığdıracak genişlik: başlık ve görünen satırlardaki en uzun içerik. */
export function fitWidth(root: HTMLElement | null, id: ColumnId, min: number): number {
  if (!root) return min;
  const range = document.createRange();
  const right = DEF[id].align === "right";
  const px = (v: string) => parseFloat(v) || 0;
  let w = 0;
  for (const el of root.querySelectorAll<HTMLElement>(`[data-col="${id}"]`)) {
    const inner = el.querySelector<HTMLElement>("[data-fit]") ?? el;
    range.selectNodeContents(inner);
    // Metnin tam genişliği (kırpılmış olsa da) + hücrenin metin dışındaki parçaları; hücredeki boşluk sayılmaz.
    const text = range.getBoundingClientRect().width;
    const box = el.getBoundingClientRect();
    const cs = getComputedStyle(el);
    let need: number;
    if (el.getAttribute("role") === "columnheader") {
      const btn = inner.parentElement!;
      const bs = getComputedStyle(btn);
      const arrow = btn.querySelector("svg");
      const extra = box.width - btn.getBoundingClientRect().width; // süzgeç düğmesi ve boşlukları
      need = text + px(bs.paddingLeft) + px(bs.paddingRight) + (arrow ? arrow.getBoundingClientRect().width + px(bs.columnGap) : 0) + extra;
    } else if (inner === el) {
      need = text + px(cs.paddingLeft) + px(cs.paddingRight);
    } else {
      const ib = inner.getBoundingClientRect();
      // Sola yaslıda metnin solundakiler (simge, dolgu), sağa yaslıda sağındakiler gerçek; öbür yan yalnızca dolgu.
      need = right ? text + (box.right - ib.right) + px(cs.paddingLeft) : text + (ib.left - box.left) + px(cs.paddingRight);
    }
    w = Math.max(w, need);
  }
  return Math.round(Math.min(800, Math.max(min, w + 6)));
}

/** Sanallaştırılmış indirme listesi (B01, B02, B12): 10.000 satırda da yalnızca görünenler çizilir. */
export function DownloadTable({ items, ctx, columns, onColumns, onHeaderMenu, onColumnsDialog, filters, onFilter, sort, onSort, selected, onSelect, focus, onActivate, onDoubleClick, onProperties, onRename, onMove, onMenu, onDelete, onTogglePause, onReorder }: Props) {
  const ROW = Math.round(ROW_BASE * Math.max(1, useAppearance().text / 100));
  const gridId = useId();
  const scroller = useRef<HTMLDivElement>(null);
  const header = useRef<HTMLDivElement>(null);
  const grid = useRef<HTMLDivElement>(null);
  const [gridFocused, setGridFocused] = useState(false);
  /** Sürüklerken geçici düzen (taşıma / boyutlandırma); bırakınca kaydedilir. */
  const [live, setLive] = useState<Col[] | null>(null);
  // Hata başlıkları açıklama tablosundan; tablo gelince yeniden çizilir.
  useExplanations();
  const [moving, setMoving] = useState<{ id: ColumnId; before: number } | null>(null);
  const clickGuard = useRef(false);
  const [scrollTop, setScrollTop] = useState(0);
  const [height, setHeight] = useState(400);
  const [width, setWidth] = useState(0);
  const anchor = useRef<number | null>(null);
  const typed = useRef({ text: "", at: 0 });
  const [dropBefore, setDropBefore] = useState<number | null | undefined>(undefined);

  useLayoutEffect(() => {
    const el = scroller.current;
    if (!el) return;
    const measure = () => (setHeight(el.clientHeight), setWidth(el.clientWidth));
    const ro = new ResizeObserver(measure);
    ro.observe(el);
    measure();
    return () => ro.disconnect();
  }, []);

  const indexOf = (id: number | null) => (id === null ? -1 : items.findIndex((x) => x.id === id));

  // Odaklanan satır görünür kalsın; ekran okuyucu aria-activedescendant için aynı karede kaydırılır (O04).
  useLayoutEffect(() => {
    const i = indexOf(focus);
    const el = scroller.current;
    if (i < 0 || !el) return;
    const top = i * ROW;
    if (top < el.scrollTop) {
      el.scrollTop = top;
      setScrollTop(top);
    } else if (top + ROW > el.scrollTop + el.clientHeight - ROW) {
      const nextTop = Math.max(0, top + 2 * ROW - el.clientHeight);
      el.scrollTop = nextTop;
      setScrollTop(nextTop);
    }
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [focus, ROW]);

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

  function move(to: number, extend: boolean, focusOnly = false) {
    if (items.length === 0) return;
    const i = Math.max(0, Math.min(items.length - 1, to));
    const id = items[i].id;
    if (focusOnly) {
      onSelect(new Set(selected), id);
      return;
    }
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
    const mac = /Mac/.test(navigator.platform);
    const focusOnly = e.ctrlKey && !e.shiftKey && !e.metaKey;
    switch (e.key) {
      case "ArrowDown":
        move(i + 1, e.shiftKey, focusOnly);
        break;
      case "ArrowUp":
        move(i < 0 ? 0 : i - 1, e.shiftKey, focusOnly);
        break;
      case "PageDown":
        move(i + page, e.shiftKey, focusOnly);
        break;
      case "PageUp":
        move(i - page, e.shiftKey, focusOnly);
        break;
      case "Home":
        move(0, e.shiftKey, focusOnly);
        break;
      case "End":
        move(items.length - 1, e.shiftKey, focusOnly);
        break;
      case "a":
      case "A":
        if (!mod) return typeAhead(e);
        onSelect(new Set(items.map((x) => x.id)), focus);
        break;
      case "m":
      case "M":
        if ((!mac && e.ctrlKey && !e.shiftKey && !e.altKey) || (mac && e.metaKey && e.shiftKey && !e.altKey)) {
          if (i >= 0 && onMove) onMove(items[i]);
          break;
        }
        return typeAhead(e);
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
        if (e.ctrlKey || e.altKey) {
          if (i >= 0) {
            const id = items[i].id;
            const next = new Set(selected);
            if (next.has(id)) next.delete(id);
            else next.add(id);
            anchor.current = id;
            onSelect(next, id);
          }
        } else {
          onTogglePause();
        }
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
    const buf = typed.current;
    buf.text = now - buf.at > 800 ? e.key : buf.text + e.key;
    buf.at = now;
    const needle = buf.text.toLocaleLowerCase(locale());
    const hit = items.find((x) => displayName(x).toLocaleLowerCase(locale()).startsWith(needle));
    if (hit) {
      anchor.current = hit.id;
      onSelect(new Set([hit.id]), hit.id);
    }
    e.preventDefault();
  }

  // Sürüklerken gerçek genişlikler görünür.
  const shown = (live ?? columns).filter((c) => c.visible);
  const cols = live ? shown : fitCols(shown, width - PAD);
  const all = live ?? columns;
  const GRID = gridTemplate(cols);
  const minWidth = totalWidth(cols) + PAD;
  const first = Math.max(0, Math.floor(scrollTop / ROW) - OVERSCAN);
  const last = Math.min(items.length, Math.ceil((scrollTop + height) / ROW) + OVERSCAN);
  const focusIdx = indexOf(focus);
  // Sanallaştırılmış listede odaklanan satır görünür pencere dışındaysa da DOM'da tutulsun ki
  // ekran okuyucu (VoiceOver, NVDA, Narrator, Orca) aria-activedescendant ile ulaşabilsin (O04).
  const renderedIndices: number[] = [];
  if (focusIdx >= 0 && focusIdx < first) renderedIndices.push(focusIdx);
  for (let idx = first; idx < last; idx++) renderedIndices.push(idx);
  if (focusIdx >= last && focusIdx < items.length) renderedIndices.push(focusIdx);

  const rowSummary = (it: Item, idx: number, sel: boolean) => {
    const parts = [displayName(it), statusText(it)];
    if (it.settings.private) parts.push(t("gizli pencere", "private window"));
    const size = cellText("size", it, ctx);
    if (size && size !== "—") parts.push(size);
    const spd = cellText("speed", it, ctx);
    if (spd && spd !== "—") parts.push(spd);
    if (sel) parts.push(t("seçili", "selected"));
    return t(`${idx + 1} / ${items.length}: ${parts.join(", ")}`, `${idx + 1} of ${items.length}: ${parts.join(", ")}`);
  };
  const focusAnnouncement = gridFocused && focusIdx >= 0 ? rowSummary(items[focusIdx], focusIdx, selected.has(items[focusIdx].id)) : "";

  /** Başlığı sürükleyerek sütun taşıma (B02); 4 pikselden az oynarsa tıklamadır (sıralama). */
  function startMove(e: React.PointerEvent, id: ColumnId) {
    if (e.button !== 0) return;
    const x0 = e.clientX;
    let started = false;
    const cells = [...(header.current?.querySelectorAll<HTMLElement>("[data-col]") ?? [])];
    const target = (x: number) => {
      // Görünür sütunlar arasındaki sınır; tam listede o sütunun yeri.
      const i = cells.findIndex((c) => x < c.getBoundingClientRect().left + c.offsetWidth / 2);
      return i < 0 ? cols.length : i;
    };
    const onMove = (ev: PointerEvent) => {
      if (!started && Math.abs(ev.clientX - x0) < 4) return;
      started = true;
      setMoving({ id, before: target(ev.clientX) });
    };
    const onUp = (ev: PointerEvent) => {
      window.removeEventListener("pointermove", onMove);
      window.removeEventListener("pointerup", onUp);
      window.removeEventListener("pointercancel", onUp);
      setMoving(null);
      if (!started || ev.type === "pointercancel") return;
      // Bırakıştan sonraki tıklama sıralamayı değiştirmesin; tıklama başka öğeye düşerse koruma da kalmasın.
      clickGuard.current = true;
      setTimeout(() => (clickGuard.current = false));
      const before = target(ev.clientX);
      const visibleIds = cols.map((c) => c.id).filter((x) => x !== id);
      const anchorId = cols[before]?.id === id ? cols[before + 1]?.id : cols[before]?.id;
      const rest = all.filter((c) => c.id !== id);
      const moved = all.find((c) => c.id === id)!;
      const at = anchorId && visibleIds.includes(anchorId) ? rest.findIndex((c) => c.id === anchorId) : rest.length;
      onColumns([...rest.slice(0, at), moved, ...rest.slice(at)], true);
    };
    window.addEventListener("pointermove", onMove);
    window.addEventListener("pointerup", onUp);
    window.addEventListener("pointercancel", onUp);
  }

  /** Sağ kenardan boyutlandırma; çift tıklama içeriğe sığdırır. */
  function startResize(e: React.PointerEvent, c: Col) {
    if (e.button !== 0) return;
    e.preventDefault();
    e.stopPropagation();
    const x0 = e.clientX;
    const w0 = c.w;
    let next: Col[] = columns;
    const onMove = (ev: PointerEvent) => {
      const w = Math.max(c.min, Math.min(1200, w0 + ev.clientX - x0));
      next = columns.map((x) => (x.id === c.id ? { ...x, w } : x));
      setLive(next);
    };
    const onUp = (ev: PointerEvent) => {
      window.removeEventListener("pointermove", onMove);
      window.removeEventListener("pointerup", onUp);
      window.removeEventListener("pointercancel", onUp);
      setLive(null);
      if (next !== columns && ev.type !== "pointercancel") onColumns(next, true);
    };
    window.addEventListener("pointermove", onMove);
    window.addEventListener("pointerup", onUp);
    window.addEventListener("pointercancel", onUp);
  }

  const fit = (c: Col) => onColumns(columns.map((x) => (x.id === c.id ? { ...x, w: fitWidth(grid.current, c.id, c.min) } : x)), true);

  return (
    <div
      ref={grid}
      id="download-list"
      role="grid"
      aria-label={t("İndirmeler", "Downloads")}
      aria-rowcount={items.length + 1}
      aria-colcount={cols.length}
      aria-multiselectable="true"
      aria-activedescendant={focusIdx >= 0 ? `${gridId}-r-${items[focusIdx].id}` : undefined}
      tabIndex={0}
      onFocus={(e) => {
        setGridFocused(true);
        if (e.target === e.currentTarget && focus === null && items.length > 0) {
          const initial = items[first] ?? items[0];
          anchor.current = initial.id;
          onSelect(selected.size > 0 ? new Set(selected) : new Set([initial.id]), initial.id);
        }
      }}
      onBlur={(e) => {
        if (!e.currentTarget.contains(e.relatedTarget as Node | null)) setGridFocused(false);
      }}
      onKeyDown={key}
      className="flex min-h-0 flex-1 flex-col outline-none focus-visible:ring-2 focus-visible:ring-ring focus-visible:ring-inset"
    >
      <span className="sr-only" role="status" aria-live="polite" aria-atomic="true">
        {focusAnnouncement}
      </span>
      <div className="relative shrink-0 border-b border-border" role="rowgroup">
      <button
        type="button"
        onClick={onColumnsDialog}
        aria-label={t("Sütunlar", "Columns")}
        title={t("Sütunlar: göster, gizle, sırala", "Columns: show, hide, reorder")}
        className="absolute top-1 right-1 z-20 grid size-6 place-items-center rounded-md bg-background/80 text-muted-foreground outline-none backdrop-blur hover:bg-accent hover:text-foreground focus-visible:ring-2 focus-visible:ring-ring"
      >
        <Columns3 className="size-3.5" aria-hidden />
      </button>
      <div ref={header} className="overflow-hidden">
        <div
          role="row"
          aria-rowindex={1}
          className="relative grid pr-9 pl-3 text-xs text-muted-foreground"
          style={{ gridTemplateColumns: GRID, minWidth }}
          // WebKit başlıkta yerel sürükleme başlatırsa pointerup gelmez; taşıma/boyutlandırma yarım kalır.
          onDragStart={(e) => e.preventDefault()}
        >
          {cols.map((c, ci) => {
            const active = sort?.key === c.id;
            const filtered = isActive(filters[c.id]);
            return (
              <div
                key={c.id}
                data-col={c.id}
                role="columnheader"
                aria-colindex={ci + 1}
                aria-sort={active ? (sort!.dir === 1 ? "ascending" : "descending") : "none"}
                className={cn("group/h relative flex min-w-0 items-center", moving?.id === c.id && "opacity-50")}
                onContextMenu={(e) => {
                  e.preventDefault();
                  onHeaderMenu(c.id, e.clientX, e.clientY);
                }}
              >
                <button
                  type="button"
                  tabIndex={-1}
                  onPointerDown={(e) => startMove(e, c.id)}
                  onClick={() => {
                    if (clickGuard.current) {
                      clickGuard.current = false;
                      return;
                    }
                    onSort(c.id);
                  }}
                  title={c.long ?? c.label}
                  className={cn("flex h-8 min-w-0 flex-1 cursor-default items-center gap-1 px-1.5 font-medium select-none hover:text-foreground", c.align === "right" && "justify-end", active && "text-foreground")}
                >
                  <span data-fit className="truncate">{c.label}</span>
                  {active && (sort!.dir === 1 ? <ArrowUp className="size-3 shrink-0" aria-hidden /> : <ArrowDown className="size-3 shrink-0" aria-hidden />)}
                </button>
                {c.filter && (
                  <button
                    type="button"
                    aria-label={t(`${c.long ?? c.label} sütununu süz${filtered ? " (etkin)" : ""}`, `Filter ${c.long ?? c.label} column${filtered ? " (active)" : ""}`)}
                    aria-pressed={filtered}
                    title={t("Süz", "Filter")}
                    onClick={(e) => {
                      const r = e.currentTarget.closest("[data-col]")!.getBoundingClientRect();
                      onFilter(c.id, r.left, r.bottom + 4);
                    }}
                    className={cn(
                      "mr-1 grid size-5 shrink-0 place-items-center rounded-md transition-opacity outline-none hover:bg-accent focus-visible:opacity-100 focus-visible:ring-2 focus-visible:ring-ring",
                      filtered ? "text-primary opacity-100" : "opacity-0 group-hover/h:opacity-70",
                    )}
                  >
                    <FilterIcon className={cn("size-3", filtered && "fill-current")} aria-hidden />
                  </button>
                )}
                <span
                  role="separator"
                  aria-orientation="vertical"
                  aria-label={t(`${c.long ?? c.label} genişliği`, `${c.long ?? c.label} width`)}
                  title={t("Sürükleyin; çift tıklayınca içeriğe sığar", "Drag to resize; double-click to fit the content")}
                  onPointerDown={(e) => startResize(e, c)}
                  onDoubleClick={() => fit(c)}
                  className="absolute -right-1.5 top-1.5 bottom-1.5 z-10 w-3 cursor-col-resize after:absolute after:inset-y-0 after:left-1/2 after:w-px after:bg-border after:opacity-0 after:transition-opacity group-hover/h:after:opacity-100 hover:after:w-0.5 hover:after:bg-primary"
                />
              </div>
            );
          })}
          {moving && <MoveMarker header={header.current} before={moving.before} />}
        </div>
      </div>
      </div>
      <div
        ref={scroller}
        data-perf-scroller
        className="relative min-h-0 flex-1 overflow-auto"
        onScroll={(e) => {
          setScrollTop(e.currentTarget.scrollTop);
          if (header.current) header.current.scrollLeft = e.currentTarget.scrollLeft;
        }}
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
        <div role="rowgroup" style={{ height: items.length * ROW, minWidth }} className="relative">
          {renderedIndices.map((i) => {
            const it = items[i];
            const sel = selected.has(it.id);
            const pct = it.size ? Math.min(100, (it.downloaded / it.size) * 100) : null;
            return (
              <div
                key={it.id}
                id={`${gridId}-r-${it.id}`}
                role="row"
                aria-rowindex={i + 2}
                aria-selected={sel}
                aria-label={rowSummary(it, i, sel)}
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
                  "absolute inset-x-0 grid items-center pr-9 pl-3 text-sm tabular-nums",
                  sel ? "bg-primary/12" : i % 2 ? "bg-muted/40" : "",
                  focus === it.id && "outline-1 -outline-offset-1 outline-primary/60",
                  it.missing && "opacity-55",
                )}
                style={{ top: i * ROW, height: ROW, gridTemplateColumns: GRID }}
                title={it.error ?? it.url}
              >
                {onReorder && dropBefore === it.id && <span className="pointer-events-none absolute inset-x-2 top-0 h-0.5 rounded bg-primary" aria-hidden />}
                {cols.map((c, ci) => (
                  <Cell key={c.id} c={c} colIndex={ci + 1} it={it} ctx={ctx} pct={pct} statusShown={cols.some((x) => x.id === "status")} />
                ))}
              </div>
            );
          })}
          {onReorder && dropBefore === null && <span className="pointer-events-none absolute inset-x-5 h-0.5 rounded bg-primary" style={{ top: items.length * ROW - 1 }} aria-hidden />}
        </div>
      </div>
    </div>
  );
}

/** Taşınan sütunun gideceği yer. */
function MoveMarker({ header, before }: { header: HTMLElement | null; before: number }) {
  const cells = [...(header?.querySelectorAll<HTMLElement>("[data-col]") ?? [])];
  if (!cells.length) return null;
  const left = before < cells.length ? cells[before].offsetLeft : cells[cells.length - 1].offsetLeft + cells[cells.length - 1].offsetWidth;
  return <span className="pointer-events-none absolute top-1 bottom-1 w-0.5 rounded bg-primary" style={{ left: left - 1 }} aria-hidden />;
}

function Cell({ c, colIndex, it, ctx, pct, statusShown }: { c: Col; colIndex: number; it: Item; ctx: Ctx; pct: number | null; statusShown: boolean }) {
  const base = cn("min-w-0 px-1.5", c.align === "right" && "text-right");
  switch (c.id) {
    case "name":
      return (
        <div role="gridcell" aria-colindex={colIndex} data-col="name" className={cn(base, "flex items-center gap-2")}>
          <span data-fit className="flex min-w-0 items-center gap-2">
            {statusShown ? <TypeIcon it={it} /> : <StatusIcon it={it} />}
            <span className="truncate">{displayName(it)}</span>
            {it.settings.private && (
              <span
                className="inline-flex shrink-0 items-center text-muted-foreground"
                title={t("Gizli pencereden eklendi (çerezler kaydedilmedi)", "Added from a private window (cookies not saved)")}
                aria-label={t("Gizli pencere", "Private window")}
              >
                <HatGlasses className="size-3.5" aria-hidden />
              </span>
            )}
            {it.pending_name && <span className="shrink-0 truncate text-xs text-muted-foreground" title={t("İndirme bitince bu ad verilecek", "This name will be applied when the download finishes")}>→ {it.pending_name}</span>}
          </span>
        </div>
      );
    case "status":
      return (
        <div role="gridcell" aria-colindex={colIndex} data-col="status" className={cn(base, "flex items-center gap-1.5")} title={it.error ?? undefined}>
          <StatusIcon it={it} />
          {it.status === "done" || pct === null || it.status === "failed" ? (
            <span data-fit className={cn("block truncate text-xs", it.status === "failed" ? "text-destructive" : "text-muted-foreground")}>{statusText(it)}</span>
          ) : (
            <div className="grid min-w-0 flex-1 gap-0.5">
              <span data-fit className="truncate text-11 leading-none text-muted-foreground">{statusText(it)}</span>
              <div className="h-1 overflow-hidden rounded-full bg-muted" role="progressbar" aria-label={t("İlerleme", "Progress")} aria-valuemin={0} aria-valuemax={100} aria-valuenow={Math.round(pct)}>
                <div className={cn("h-full rounded-full transition-[width] duration-300", it.status === "running" ? "bg-primary" : "bg-muted-foreground")} style={{ width: `${pct}%` }} />
              </div>
            </div>
          )}
        </div>
      );
    default: {
      const text = cellText(c.id, it, ctx);
      return (
        <div role="gridcell" aria-colindex={colIndex} data-col={c.id} className={cn(base, "truncate", c.id === "size" ? "" : "text-xs", "text-muted-foreground")} title={c.id === "folder" ? it.dir : c.id === "note" && text ? text : undefined}>
          <span data-fit>{c.id === "folder" ? shortDir(it.dir) : text}</span>
        </div>
      );
    }
  }
}
