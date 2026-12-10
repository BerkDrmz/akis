import { useCallback, useEffect, useState } from "react";
import { motion } from "motion/react";
import { AppWindow, BellOff, CheckCircle2, FolderOpen, Grip, X } from "lucide-react";
import { Button } from "@/components/ui/button";
import { ContextMenu, type MenuEntry } from "@/components/ContextMenu";
import { FileGlyph } from "@/components/add/parts";
import { dragOut, dragOutEnded } from "@/lib/drag";
import { engine, type DoneItem } from "@/lib/engine";
import { cn, formatBytes } from "@/lib/utils";

const MUTE: { label: string; minutes: number | null }[] = [
  { label: "30 dakika", minutes: 30 },
  { label: "1 saat", minutes: 60 },
  { label: "8 saat", minutes: 480 },
  { label: "Akış yeniden açılana kadar", minutes: null },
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
      title="Başka bir uygulamaya, klasöre ya da masaüstüne sürükleyin"
      aria-label={`${label}: sürükleyin`}
      onPointerDown={disabled ? undefined : startDrag(ids)}
      className="inline-flex h-9 shrink-0 cursor-grab items-center gap-1.5 rounded-md border border-dashed border-border px-2.5 text-xs text-muted-foreground outline-none transition-colors hover:border-primary/50 hover:text-foreground focus-visible:ring-2 focus-visible:ring-ring active:cursor-grabbing disabled:cursor-default disabled:opacity-40"
    >
      <Grip className="size-3.5" aria-hidden />
      Sürükle
    </button>
  );
}

/**
 * "İndirme tamamlandı" penceresi (C05): tek indirme için Aç / Birlikte aç / Klasörde göster ve
 * sürükleme kutusu; birlikte eklenenler için tek özet. Esc kapatır.
 */
export function Done() {
  const [items, setItems] = useState<DoneItem[] | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [menu, setMenu] = useState<{ x: number; y: number } | null>(null);

  const load = useCallback(() => engine.doneItems().then(setItems, (e) => setError(String(e))), []);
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

  return (
    <div className="flex h-screen flex-col overflow-hidden bg-background text-foreground select-none">
      <header data-tauri-drag-region className="flex items-center gap-2 px-4 pt-3.5 pb-2">
        <motion.span initial={{ scale: 0.6, opacity: 0 }} animate={{ scale: 1, opacity: 1 }} transition={{ type: "spring", stiffness: 420, damping: 22 }} className="text-success" aria-hidden>
          <CheckCircle2 className="size-4.5" />
        </motion.span>
        <h1 data-tauri-drag-region className="flex-1 text-sm font-semibold tracking-tight">
          {single ? "İndirme tamamlandı" : `${items.length} indirme tamamlandı`}
        </h1>
        <button
          type="button"
          aria-label="Sustur"
          aria-haspopup="menu"
          title="Bu pencereyi bir süre gösterme"
          onClick={(e) => {
            const r = e.currentTarget.getBoundingClientRect();
            setMenu(menu ? null : { x: r.right - 220, y: r.bottom + 4 });
          }}
          className="inline-flex size-7 items-center justify-center rounded-md text-muted-foreground outline-none hover:bg-muted hover:text-foreground focus-visible:ring-2 focus-visible:ring-ring"
        >
          <BellOff className="size-3.5" />
        </button>
        <button type="button" aria-label="Kapat" onClick={() => engine.doneClose()} className="inline-flex size-7 items-center justify-center rounded-md text-muted-foreground outline-none hover:bg-muted hover:text-foreground focus-visible:ring-2 focus-visible:ring-ring">
          <X className="size-4" />
        </button>
      </header>

      {single ? (
        <div className="flex min-h-0 flex-1 items-start gap-3 px-4 pt-1">
          {/* Sürükleme kutusu: dosyanın simgesi başka bir uygulamaya, klasöre, masaüstüne sürüklenir. */}
          <button
            type="button"
            disabled={!single.exists}
            title="Başka bir uygulamaya, klasöre ya da masaüstüne sürükleyin"
            aria-label={`${single.name}: sürükleyin`}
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
              {folderName(single.dir)} klasöründe
            </p>
            {single.exists ? (
              <p className="mt-1 text-11 text-muted-foreground">Simgeyi sürükleyerek başka bir uygulamaya bırakabilirsiniz.</p>
            ) : (
              <p className="mt-1 text-xs text-destructive">Dosya artık bu yerde değil.</p>
            )}
          </div>
        </div>
      ) : (
        <ul className="mx-4 min-h-0 flex-1 overflow-y-auto rounded-md border border-border" aria-label="Biten indirmeler">
          {items.map((i) => (
            <li key={i.id} className="group flex items-center gap-2 border-b border-border/60 py-1 pr-1 pl-2.5 last:border-0">
              <span className={cn("min-w-0 flex-1 truncate text-xs", !i.exists && "text-muted-foreground line-through")} title={`${i.name}\n${i.dir}`}>
                {i.name}
              </span>
              {i.size != null && <span className="shrink-0 text-11 text-muted-foreground tabular-nums">{formatBytes(i.size)}</span>}
              <button type="button" disabled={!i.exists} aria-label={`${i.name}: aç`} onClick={() => act(engine.doneAct(i.id, "open", true))} className="rounded px-1.5 py-0.5 text-11 font-medium text-primary outline-none hover:bg-muted focus-visible:ring-2 focus-visible:ring-ring disabled:opacity-40">
                Aç
              </button>
              <button type="button" disabled={!i.exists} aria-label={`${i.name}: klasörde göster`} onClick={() => act(engine.doneAct(i.id, "reveal", true))} className="rounded p-1 text-muted-foreground outline-none hover:bg-muted hover:text-foreground focus-visible:ring-2 focus-visible:ring-ring disabled:opacity-40">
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
              <AppWindow /> Birlikte aç…
            </Button>
            <Button variant="secondary" size="sm" disabled={!single.exists} onClick={() => act(engine.doneAct(single.id, "reveal", false))}>
              <FolderOpen /> Klasörde göster
            </Button>
            <Button size="sm" disabled={!single.exists} autoFocus onClick={() => act(engine.doneAct(single.id, "open", false))}>
              Aç
            </Button>
          </>
        ) : (
          <>
            <DragBox ids={ids} label={`${ids.length} dosya`} disabled={ids.length === 0} />
            <span className="flex-1 truncate text-xs text-muted-foreground tabular-nums">{total > 0 && `Toplam ${formatBytes(total)}`}</span>
            <Button variant="secondary" size="sm" disabled={ids.length === 0} onClick={() => act(engine.doneAct(ids[0], "reveal", false))}>
              <FolderOpen /> Klasörde göster
            </Button>
          </>
        )}
      </footer>

      {menu && <ContextMenu x={menu.x} y={menu.y} label="Sustur" entries={muteEntries} onClose={() => setMenu(null)} />}
    </div>
  );
}
