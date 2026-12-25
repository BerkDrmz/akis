import { useLayoutEffect, useRef, useState } from "react";
import { Check, Ellipsis, FolderOpen, Pause, Play, RotateCcw } from "lucide-react";
import { FileGlyph } from "@/components/add/parts";
import { Button } from "@/components/ui/button";
import type { FixKind } from "@/lib/engine";
import { useAppearance } from "@/lib/appearance";
import { dragOut } from "@/lib/drag";
import { explanationOf, useExplanations } from "@/lib/explain";
import { cn, formatBytes, formatSpeed } from "@/lib/utils";
import { busyText, canPause, canResume, displayName, etaText, hostOf, itemsText, statusText, type Item } from "@/lib/view";
import { t } from "@/lib/i18n";

/** Satır ve grup başlığı yüksekliği %100 yazı boyutunda. */
const ROW_BASE = 72;
const HEAD_BASE = 34;
/** Kartlar arasındaki boşluk ve listenin alt payı. */
const GAP = 6;
const END = 12;
const OVERSCAN = 4;

type Props = {
  items: Item[];
  selected: Set<number>;
  focus: number | null;
  onSelect: (ids: Set<number>, focus: number | null) => void;
  onPause: (it: Item) => void;
  onResume: (it: Item) => void;
  onOpen: (it: Item) => void;
  onReveal: (it: Item) => void;
  onAgain: (it: Item) => void;
  onNewLink: (it: Item) => void;
  onFix: (it: Item, kind: FixKind) => void;
  onDoubleClick: (it: Item) => void;
  onProperties: (it: Item) => void;
  onRename: (it: Item) => void;
  onMenu: (it: Item, x: number, y: number) => void;
  onDelete: (withFile: boolean) => void;
  onTogglePause: () => void;
};

type Action = { label: string; icon: typeof Play; primary?: boolean; run: () => void };

/** Satırın altındaki tek cümle: ne oluyor, ne kadar kaldı. */
function describe(it: Item): string {
  if (it.status === "running") {
    const busy = busyText(it.stage);
    if (busy) return busy;
    const eta = etaText(it);
    return [
      itemsText(it.items) ?? (it.size ? t(`${formatBytes(it.downloaded)} / ${formatBytes(it.size)}`, `${formatBytes(it.downloaded)} of ${formatBytes(it.size)}`) : formatBytes(it.downloaded)),
      it.bps > 0 ? formatSpeed(it.bps) : null,
      eta && eta !== "—" ? t(`${eta} kaldı`, `${eta} left`) : null,
    ]
      .filter(Boolean)
      .join("  ·  ");
  }
  if (it.status === "done" && !it.missing) return [it.size ? formatBytes(it.size) : null, hostOf(it.url)].filter(Boolean).join("  ·  ");
  if (it.status === "done") return it.settings.gallery ? t("Klasör yerinde yok; taşınmış ya da silinmiş", "The folder is gone; it was moved or deleted") : t("Dosya yerinde yok; taşınmış ya da silinmiş", "The file is gone; it was moved or deleted");
  if (it.status === "failed") {
    const x = explanationOf(it.error_code);
    return x ? `${x.title}. ${x.why}` : statusText(it);
  }
  return statusText(it);
}

/**
 * Sade görünümün listesi: her satır bir indirme, yanında o an yapılacak iş. Ayrıntılı tablo ve
 * sütunlar gelişmiş görünümde (`DownloadTable`). Bitmeyenler ve bitenler ayrı kartlardadır; `items`
 * bitmeyenler önde olacak biçimde gelir. Görünenler çizilir; 10.000 kayıtta da akıcıdır.
 */
export function SimpleList(p: Props) {
  const { items, selected, focus, onSelect } = p;
  const scale = Math.max(1, useAppearance().text / 100);
  const ROW = Math.round(ROW_BASE * scale);
  // Bitmeyenlerin sayısı; iki grup da doluysa başlıkları çizilir.
  const open = items.findIndex((x) => x.status === "done");
  const split = open < 0 ? items.length : open;
  const HEAD = split > 0 && split < items.length ? Math.round(HEAD_BASE * scale) : 0;
  /** Satırın listedeki yeri. */
  const yOf = (i: number) => i * ROW + HEAD + (HEAD && i >= split ? HEAD + GAP : 0);
  const total = items.length ? yOf(items.length - 1) + ROW + END : 0;
  useExplanations();
  const scroller = useRef<HTMLDivElement>(null);
  const anchor = useRef<number | null>(null);
  const [top, setTop] = useState(0);
  const [height, setHeight] = useState(600);

  useLayoutEffect(() => {
    const el = scroller.current;
    if (!el) return;
    const measure = () => setHeight(el.clientHeight);
    const ro = new ResizeObserver(measure);
    ro.observe(el);
    measure();
    return () => ro.disconnect();
  }, []);

  const indexOf = (id: number | null) => (id === null ? -1 : items.findIndex((x) => x.id === id));
  const at = indexOf(focus);

  // Klavyeyle gezinirken odaktaki satır görünür kalır.
  useLayoutEffect(() => {
    const el = scroller.current;
    if (!el || at < 0) return;
    const y = yOf(at);
    // Grubun ilk satırında başlık da görünsün.
    const from = at === 0 || at === split ? y - HEAD : y;
    if (from < el.scrollTop) el.scrollTop = from;
    else if (y + ROW > el.scrollTop + el.clientHeight) el.scrollTop = y + ROW - el.clientHeight;
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [focus, ROW, split]);

  const range = (from: number, to: number) => new Set(items.slice(Math.min(from, to), Math.max(from, to) + 1).map((x) => x.id));

  function click(e: React.MouseEvent, it: Item, i: number) {
    if (e.shiftKey && indexOf(anchor.current) >= 0) return onSelect(range(indexOf(anchor.current), i), it.id);
    anchor.current = it.id;
    if (!e.metaKey && !e.ctrlKey) return onSelect(new Set([it.id]), it.id);
    const next = new Set(selected);
    if (!next.delete(it.id)) next.add(it.id);
    onSelect(next, it.id);
  }

  function go(to: number, extend: boolean) {
    if (!items.length) return;
    const i = Math.max(0, Math.min(items.length - 1, to));
    const from = indexOf(anchor.current);
    if (extend && from >= 0) return onSelect(range(from, i), items[i].id);
    anchor.current = items[i].id;
    onSelect(new Set([items[i].id]), items[i].id);
  }

  function key(e: React.KeyboardEvent) {
    // Satırdaki düğmelerin kendi tuşları (Enter, Boşluk) onlarda kalır.
    if (e.target !== e.currentTarget && (e.key === "Enter" || e.key === " ")) return;
    const page = Math.max(1, Math.floor(height / ROW) - 1);
    const it = items[at];
    const menu = () => {
      const r = scroller.current!.getBoundingClientRect();
      p.onMenu(it, r.left + 72, r.top + yOf(at) + ROW - scroller.current!.scrollTop - 8);
    };
    if (e.key === "ArrowDown") go(at + 1, e.shiftKey);
    else if (e.key === "ArrowUp") go(at < 0 ? 0 : at - 1, e.shiftKey);
    else if (e.key === "PageDown") go(at + page, e.shiftKey);
    else if (e.key === "PageUp") go(at - page, e.shiftKey);
    else if (e.key === "Home") go(0, e.shiftKey);
    else if (e.key === "End") go(items.length - 1, e.shiftKey);
    else if (e.key === "Escape") onSelect(new Set(), null);
    else if (e.key.toLowerCase() === "a" && (e.metaKey || e.ctrlKey)) onSelect(new Set(items.map((x) => x.id)), focus);
    else if ((e.key === "Delete" || e.key === "Backspace") && selected.size) p.onDelete(e.shiftKey);
    else if (e.key === " " && selected.size) p.onTogglePause();
    else if (!it) return;
    else if (e.key === "Enter") e.altKey ? p.onProperties(it) : actionOf(it)?.run();
    else if (e.key === "F2") p.onRename(it);
    else if (e.key === "ContextMenu" || (e.key === "F10" && e.shiftKey)) menu();
    else return;
    e.preventDefault();
  }

  /** O durumda en olası tek iş; düğmenin yazısı kullanıcıya ne yapacağını söyler. */
  function actionOf(it: Item): Action | null {
    if (it.needs_link) return { label: t("Yeni bağlantı ver", "Give a new link"), icon: RotateCcw, primary: true, run: () => p.onNewLink(it) };
    if (it.status === "done") return it.missing ? { label: t("Yeniden indir", "Download again"), icon: RotateCcw, run: () => p.onAgain(it) } : { label: t("Aç", "Open"), icon: Check, primary: true, run: () => p.onOpen(it) };
    if (it.status === "failed") {
      const fix = explanationOf(it.error_code)?.fixes[0];
      if (fix) return { label: fix.label, icon: RotateCcw, primary: true, run: () => p.onFix(it, fix.kind) };
      return { label: t("Yeniden dene", "Try again"), icon: RotateCcw, primary: true, run: () => p.onResume(it) };
    }
    if (canPause(it)) return { label: t("Durdur", "Pause"), icon: Pause, run: () => p.onPause(it) };
    if (canResume(it)) return { label: it.status === "queued" ? t("Şimdi indir", "Download now") : t("Devam et", "Resume"), icon: Play, primary: true, run: () => p.onResume(it) };
    return null;
  }

  // Başlıklar için pay bırakılır: birkaç satır fazla çizmek, eksik çizmekten iyidir.
  const first = Math.max(0, Math.floor((top - HEAD * 2 - GAP) / ROW) - OVERSCAN);
  const last = Math.min(items.length, Math.ceil((top + height) / ROW) + OVERSCAN);
  const groups = [
    { from: 0, to: split, title: t("Bitmeyenler", "Unfinished") },
    { from: split, to: items.length, title: t("Bitenler", "Finished") },
  ].filter((g) => g.to > g.from);

  return (
    <div ref={scroller} className="min-h-0 flex-1 overflow-y-auto" onScroll={(e) => setTop(e.currentTarget.scrollTop)}>
      <div
        id="download-list"
        role="grid"
        tabIndex={0}
        aria-label={t("İndirmeler", "Downloads")}
        aria-rowcount={items.length}
        aria-multiselectable
        aria-activedescendant={at >= first && at < last ? `akis-satir-${focus}` : undefined}
        onKeyDown={key}
        className="group/list relative outline-none"
        style={{ height: total }}
      >
        {groups.map((g) => (
          <div key={g.title} aria-hidden>
            {HEAD > 0 && (
              <p className="absolute inset-x-8 flex items-end pb-1.5 text-12h font-semibold text-muted-foreground" style={{ top: yOf(g.from) - HEAD, height: HEAD }}>
                {g.title}
              </p>
            )}
            <div className="absolute inset-x-4 rounded-[20px] bg-kart shadow-[0_0_0_0.5px_var(--cizgi)]" style={{ top: yOf(g.from), height: (g.to - g.from) * ROW }} />
          </div>
        ))}
        {items.slice(first, last).map((it, n) => {
          const i = first + n;
          const sel = selected.has(it.id);
          const pct = it.size ? Math.min(100, (it.downloaded / it.size) * 100) : null;
          const unfinished = it.status !== "done" && it.status !== "failed" && (it.status === "running" || it.downloaded > 0);
          const action = actionOf(it);
          const text = describe(it);
          return (
            <div
              key={it.id}
              id={`akis-satir-${it.id}`}
              role="row"
              aria-rowindex={i + 1}
              aria-selected={sel}
              draggable={it.status === "done" && !it.missing}
              onDragStart={(e) => {
                e.preventDefault();
                dragOut(sel ? [...selected] : [it.id]).catch(() => {});
              }}
              onClick={(e) => click(e, it, i)}
              onDoubleClick={() => p.onDoubleClick(it)}
              onContextMenu={(e) => {
                e.preventDefault();
                if (!sel) {
                  anchor.current = it.id;
                  onSelect(new Set([it.id]), it.id);
                }
                p.onMenu(it, e.clientX, e.clientY);
              }}
              className={cn(
                "absolute inset-x-4 flex items-center gap-3.5 px-3.5",
                (i === 0 || i === split) && "rounded-t-[20px]",
                (i === split - 1 || i === items.length - 1) && "rounded-b-[20px]",
                // Satırlar arası ince çizgi, adın hizasından başlar.
                i !== 0 && i !== split && "before:absolute before:top-0 before:right-3.5 before:left-[68px] before:h-px before:origin-top before:scale-y-50 before:bg-cizgi-dolu",
                sel ? "bg-primary/12" : "hover:bg-dolgu/40",
                focus === it.id && "group-focus-visible/list:ring-2 group-focus-visible/list:ring-ring",
              )}
              style={{ top: yOf(i), height: ROW }}
            >
              <FileGlyph category={it.category} failed={it.status === "failed"} className={cn("size-10 rounded-[12px] [&_svg]:size-5", it.missing && "opacity-50 grayscale")} />
              <div role="gridcell" className="grid min-w-0 flex-1 gap-1">
                <p className="truncate text-sm font-semibold" title={displayName(it)}>{displayName(it)}</p>
                {unfinished && (
                  <div className="h-[5px] overflow-hidden rounded-full bg-dolgu" role="progressbar" aria-label={t("İlerleme", "Progress")} aria-valuemin={0} aria-valuemax={100} aria-valuenow={pct === null ? undefined : Math.round(pct)}>
                    {/* Animasyonsuz: her güncellemede bir kez çizilir. Boyut bilinmiyorsa parça her seferinde ilerler. */}
                    <div
                      className={cn("h-full rounded-full", it.status === "running" ? "bg-primary" : "bg-muted-foreground/60")}
                      style={pct === null ? { width: "25%", marginLeft: `${(Math.floor(Date.now() / 1000) % 4) * 25}%` } : { width: `${pct}%` }}
                    />
                  </div>
                )}
                <p className={cn("text-xs tabular-nums", it.status === "failed" ? "line-clamp-2 text-destructive" : "truncate text-muted-foreground")} title={text}>
                  {it.status === "done" && !it.missing && <Check className="mr-1 inline size-3.5 align-[-2px] text-success" aria-label={t("İndi", "Downloaded")} />}
                  {text}
                </p>
              </div>
              {it.status === "running" && pct !== null && <span className="w-11 shrink-0 text-right text-sm font-semibold tabular-nums">{t(`%${Math.floor(pct)}`, `${Math.floor(pct)}%`)}</span>}
              <div role="gridcell" className="flex shrink-0 items-center gap-1" onClick={(e) => e.stopPropagation()} onDoubleClick={(e) => e.stopPropagation()}>
                {action && (
                  <Button size="sm" variant="secondary" className={cn("max-w-52", action.primary && it.status !== "done" && "bg-dugme text-dugme-yazi hover:bg-dugme hover:brightness-110")} tabIndex={-1} onClick={action.run}>
                    {it.status !== "done" && <action.icon aria-hidden />}
                    <span className="truncate">{action.label}</span>
                  </Button>
                )}
                {it.status === "done" && !it.missing && (
                  <Button size="icon" variant="ghost" tabIndex={-1} onClick={() => p.onReveal(it)} aria-label={t("Klasörde göster", "Show in folder")} title={t("Klasörde göster", "Show in folder")}>
                    <FolderOpen />
                  </Button>
                )}
                <Button
                  size="icon"
                  variant="ghost"
                  tabIndex={-1}
                  className="text-muted-foreground"
                  aria-label={t("Diğer işlemler", "More actions")}
                  aria-haspopup="menu"
                  title={t("Diğer işlemler", "More actions")}
                  onClick={(e) => {
                    const r = e.currentTarget.getBoundingClientRect();
                    p.onMenu(it, r.right - 240, r.bottom + 4);
                  }}
                >
                  <Ellipsis />
                </Button>
              </div>
            </div>
          );
        })}
      </div>
    </div>
  );
}
