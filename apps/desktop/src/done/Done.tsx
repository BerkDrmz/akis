import { useCallback, useEffect, useState } from "react";
import { motion } from "motion/react";
import { AppWindow, BellOff, CheckCircle2, FolderOpen, Grip, X } from "lucide-react";
import { Button } from "@/components/ui/button";
import { ContextMenu, type MenuEntry } from "@/components/ContextMenu";
import { FileGlyph } from "@/components/add/parts";
import { dragOut, dragOutEnded } from "@/lib/drag";
import { engine, type DoneItem } from "@/lib/engine";
import { cn, formatBytes } from "@/lib/utils";
import { t, plural } from "@/lib/i18n";

const MUTE: { label: string; minutes: number | null }[] = [
  { label: t("30 dakika", "30 minutes"), minutes: 30 },
  { label: t("1 saat", "1 hour"), minutes: 60 },
  { label: t("8 saat", "8 hours"), minutes: 480 },
  { label: t("Akış yeniden açılana kadar", "Until Akış reopens"), minutes: null },
];

const startDrag = (ids: number[]) => (e: React.PointerEvent) => {
  if (e.button !== 0 || ids.length === 0) return;
  e.preventDefault();
  dragOut(ids).catch(() => {}).finally(dragOutEnded);
};

/** Klasörün adı (tam yol ipucunda). */
const folderName = (dir: string) => dir.split(/[\\/]/).filter(Boolean).pop() ?? dir;

/** Dosyayı (ya da hepsini) başka bir uygulamaya, Finder'a, masaüstüne sürükleme kutusu. */
function DragBox({ ids, label, disabled }: { ids: number[]; label: string; disabled: boolean }) {
  return (
    <button
      type="button"
      disabled={disabled}
      title={t("Başka bir uygulamaya, klasöre ya da masaüstüne sürükleyin", "Drag to another app, a folder or the desktop")}
      aria-label={t(`${label}: sürükleyin`, `${label}: drag`)}
      onPointerDown={disabled ? undefined : startDrag(ids)}
      className="inline-flex h-9 shrink-0 cursor-grab items-center gap-1.5 rounded-md border border-dashed border-border px-2.5 text-xs text-muted-foreground outline-none transition-colors hover:border-primary/50 hover:text-foreground focus-visible:ring-2 focus-visible:ring-ring active:cursor-grabbing disabled:cursor-default disabled:opacity-40"
    >
      <Grip className="size-3.5" aria-hidden />
      {t("Sürükle", "Drag")}
    </button>
  );
}

/**
 * "İndirme tamamlandı" penceresi (C05): tek indirme için Aç / Birlikte aç / Klasörde göster ve
 * sürükleme kutusu; birlikte eklenenler için tek özet. Esc kapatır; 10 sn ilgilenilmezse kendiliğinden kapanır.
 */
/** Kimse ilgilenmezse pencere bu kadar sonra kendiliğinden kapanır; biten indirmeler listede kalır. */
const AUTO_CLOSE_MS = 10_000;
const POINTER_POLL_MS = 300;

export function Done() {
  const [items, setItems] = useState<DoneItem[] | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [menu, setMenu] = useState<{ x: number; y: number } | null>(null);

  // Fare üstündeyken ya da pencere etkinken kendiliğinden kapanmaz.
  const [hover, setHover] = useState(false);
  const [active, setActive] = useState(() => document.hasFocus());

  const load = useCallback(() => engine.doneItems().then(setItems, (e) => setError(String(e))), []);
  useEffect(() => {
    const on = () => setActive(true);
    const off = () => setActive(false);
    window.addEventListener("focus", on);
    window.addEventListener("blur", off);
    return () => {
      window.removeEventListener("focus", on);
      window.removeEventListener("blur", off);
    };
  }, []);
  // Pencere klavye alamaz (focusable: false); macOS böyle pencerelere fare olayı göndermediği için
  // imlecin yeri Akış'a sorulur. İmleç üstündeyken pencere klavye alabilir olur.
  useEffect(() => {
    let inside = false;
    const timer = setInterval(() => {
      engine.donePointerInside().then((now) => {
        if (now === inside) return;
        inside = now;
        setHover(now);
        void engine.doneFocusable(now);
      }, () => {});
    }, POINTER_POLL_MS);
    return () => clearInterval(timer);
  }, []);
  // Yeni biten eklenince (items değişir) süre baştan başlar.
  useEffect(() => {
    if (!items || hover || active || menu || error) return;
    const timer = setTimeout(() => engine.doneClose(), AUTO_CLOSE_MS);
    return () => clearTimeout(timer);
  }, [items, hover, active, menu, error]);
  useEffect(() => {
    load();
    const off = engine.onDoneChanged(load);
    const onKey = (e: KeyboardEvent) => e.key === "Escape" && !menu && engine.doneClose();
    window.addEventListener("keydown", onKey);
    return () => {
      off.then((f) => f());
      window.removeEventListener("keydown", onKey);
    };
  }, [load, menu]);

  const act = (p: Promise<unknown>) => {
    setError(null);
    p.catch((e) => setError(String(e)));
  };

  if (!items) return null;
  const single = items.length === 1 ? items[0] : null;
  const total = items.reduce((s, i) => s + (i.size ?? 0), 0);
  const ids = items.filter((i) => i.exists).map((i) => i.id);
  const muteEntries: MenuEntry[] = MUTE.map((m) => ({ label: m.label, onSelect: () => act(engine.doneMute(m.minutes)) }));

  const srSummary = single
    ? t(
        `İndirme tamamlandı: ${single.name}${single.size !== null ? `, ${formatBytes(single.size)}` : ""}.`,
        `Download complete: ${single.name}${single.size !== null ? `, ${formatBytes(single.size)}` : ""}.`,
      )
    : t(
        `${items.length} indirme tamamlandı${total > 0 ? `, toplam ${formatBytes(total)}` : ""}.`,
        `${items.length} downloads complete${total > 0 ? `, total ${formatBytes(total)}` : ""}.`,
      );

  return (
    <main aria-label={t("İndirme tamamlandı", "Download complete")} className="flex h-screen flex-col overflow-hidden bg-background text-foreground select-none">
      <span className="sr-only" role="status" aria-live="polite" aria-atomic="true">
        {srSummary}
      </span>
      <header data-tauri-drag-region className="flex items-center gap-2 px-4 pt-3.5 pb-2">
        <motion.span initial={{ scale: 0.6, opacity: 0 }} animate={{ scale: 1, opacity: 1 }} transition={{ type: "spring", stiffness: 420, damping: 22 }} className="text-success" aria-hidden>
          <CheckCircle2 className="size-4.5" />
        </motion.span>
        <h1 data-tauri-drag-region className="flex-1 text-sm font-semibold tracking-tight">
          {single ? t("İndirme tamamlandı", "Download complete") : t(`${items.length} indirme tamamlandı`, `${items.length} downloads complete`)}
        </h1>
        <button
          type="button"
          aria-label={t("Sustur", "Mute")}
          aria-haspopup="menu"
          title={t("Bu pencereyi bir süre gösterme", "Don't show this window for a while")}
          onClick={(e) => {
            const r = e.currentTarget.getBoundingClientRect();
            setMenu(menu ? null : { x: r.right - 220, y: r.bottom + 4 });
          }}
          className="inline-flex size-7 items-center justify-center rounded-md text-muted-foreground outline-none hover:bg-muted hover:text-foreground focus-visible:ring-2 focus-visible:ring-ring"
        >
          <BellOff className="size-3.5" />
        </button>
        <button type="button" aria-label={t("Kapat", "Close")} onClick={() => engine.doneClose()} className="inline-flex size-7 items-center justify-center rounded-md text-muted-foreground outline-none hover:bg-muted hover:text-foreground focus-visible:ring-2 focus-visible:ring-ring">
          <X className="size-4" />
        </button>
      </header>

      {single ? (
        <div className="flex min-h-0 flex-1 items-start gap-3 px-4 pt-1">
          {/* Sürükleme kutusu: dosyanın simgesi başka bir uygulamaya, klasöre, masaüstüne sürüklenir. */}
          <button
            type="button"
            disabled={!single.exists}
            title={t("Başka bir uygulamaya, klasöre ya da masaüstüne sürükleyin", "Drag to another app, a folder or the desktop")}
            aria-label={t(`${single.name}: sürükleyin`, `${single.name}: drag`)}
            onPointerDown={single.exists ? startDrag(ids) : undefined}
            className="shrink-0 cursor-grab rounded-xl outline-none ring-offset-2 ring-offset-background transition-shadow hover:ring-2 hover:ring-primary/40 focus-visible:ring-2 focus-visible:ring-ring active:cursor-grabbing disabled:cursor-default"
          >
            <FileGlyph category={single.category} className="size-11 rounded-xl" />
          </button>
          <div className="min-w-0 flex-1">
            <p className="truncate text-sm font-medium" title={single.name}>
              {single.name}
            </p>
            <p className="truncate text-xs text-muted-foreground" title={single.dir}>
              {single.size != null && <span className="tabular-nums">{formatBytes(single.size)} · </span>}
              {t(`${folderName(single.dir)} klasöründe`, `in the ${folderName(single.dir)} folder`)}
            </p>
            {single.exists ? (
              <p className="mt-1 text-11 text-muted-foreground">{t("Simgeyi sürükleyerek başka bir uygulamaya bırakabilirsiniz.", "You can drag the icon and drop it into another app.")}</p>
            ) : (
              <p className="mt-1 text-xs text-destructive">{t("Dosya artık bu yerde değil.", "The file is no longer in this location.")}</p>
            )}
          </div>
        </div>
      ) : (
        <ul className="mx-4 min-h-0 flex-1 overflow-y-auto rounded-md border border-border" aria-label={t("Biten indirmeler", "Finished downloads")}>
          {items.map((i) => (
            <li key={i.id} className="group flex items-center gap-2 border-b border-border/60 py-1 pr-1 pl-2.5 last:border-0">
              <span className={cn("min-w-0 flex-1 truncate text-xs", !i.exists && "text-muted-foreground line-through")} title={`${i.name}\n${i.dir}`}>
                {i.name}
              </span>
              {i.size != null && <span className="shrink-0 text-11 text-muted-foreground tabular-nums">{formatBytes(i.size)}</span>}
              <button type="button" disabled={!i.exists} aria-label={t(`${i.name}: aç`, `${i.name}: open`)} onClick={() => act(engine.doneAct(i.id, "open", true))} className="rounded px-1.5 py-0.5 text-11 font-medium text-primary outline-none hover:bg-muted focus-visible:ring-2 focus-visible:ring-ring disabled:opacity-40">
                {t("Aç", "Open")}
              </button>
              <button type="button" disabled={!i.exists} aria-label={t(`${i.name}: klasörde göster`, `${i.name}: show in Finder`)} onClick={() => act(engine.doneAct(i.id, "reveal", true))} className="rounded p-1 text-muted-foreground outline-none hover:bg-muted hover:text-foreground focus-visible:ring-2 focus-visible:ring-ring disabled:opacity-40">
                <FolderOpen className="size-3.5" />
              </button>
            </li>
          ))}
        </ul>
      )}

      {error && (
        <p role="alert" className="truncate px-4 pt-1 text-xs text-destructive" title={error}>
          {error}
        </p>
      )}

      <footer className="flex min-w-0 items-center gap-2 px-4 pt-3 pb-4">
        {single ? (
          <>
            <div className="flex-1" />
            <Button variant="ghost" size="sm" disabled={!single.exists} onClick={() => act(engine.openWith(single.id).then((ok) => (ok ? engine.doneClose() : undefined)))}>
              <AppWindow /> {t("Birlikte aç…", "Open with…")}
            </Button>
            <Button variant="secondary" size="sm" disabled={!single.exists} onClick={() => act(engine.doneAct(single.id, "reveal", false))}>
              <FolderOpen /> {t("Klasörde göster", "Show in Finder")}
            </Button>
            <Button size="sm" disabled={!single.exists} autoFocus onClick={() => act(engine.doneAct(single.id, "open", false))}>
              {t("Aç", "Open")}
            </Button>
          </>
        ) : (
          <>
            <DragBox ids={ids} label={t(`${ids.length} dosya`, `${ids.length} ${plural(ids.length, "", "file", "files")}`)} disabled={ids.length === 0} />
            <span className="flex-1 truncate text-xs text-muted-foreground tabular-nums">{total > 0 && t(`Toplam ${formatBytes(total)}`, `Total ${formatBytes(total)}`)}</span>
            <Button variant="secondary" size="sm" disabled={ids.length === 0} onClick={() => act(engine.doneAct(ids[0], "reveal", false))}>
              <FolderOpen /> {t("Klasörde göster", "Show in Finder")}
            </Button>
          </>
        )}
      </footer>

      {menu && <ContextMenu x={menu.x} y={menu.y} label={t("Sustur", "Mute")} entries={muteEntries} onClose={() => setMenu(null)} />}
    </main>
  );
}
