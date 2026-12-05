import { useEffect, useMemo, useRef, useState } from "react";
import { AnimatePresence, motion } from "motion/react";
import { ArrowDownToLine, CheckCircle2, FolderOpen, Network, Pause, Play, Plus, TriangleAlert, X } from "lucide-react";
import { NetworkSettings } from "@/components/NetworkSettings";
import { Button } from "@/components/ui/button";
import { engine, type EngineEvent, type Record } from "@/lib/engine";
import { cn, formatBytes, formatEta } from "@/lib/utils";

/** Depodaki kayıt + yalnızca canlıyken anlamlı alanlar. */
interface Item extends Record {
  bps: number;
  live: number;
}

const toItem = (r: Record, prev?: Item): Item => ({ ...r, bps: r.status === "running" ? (prev?.bps ?? 0) : 0, live: r.status === "running" ? (prev?.live ?? 0) : 0 });

function displayName(it: Item) {
  if (it.name) return it.name;
  try {
    const last = new URL(it.url).pathname.split("/").filter(Boolean).pop();
    return last ? decodeURIComponent(last) : it.url;
  } catch {
    return it.url;
  }
}

export default function App() {
  const [items, setItems] = useState<Item[]>([]);
  const [url, setUrl] = useState("");
  const [error, setError] = useState<string | null>(null);
  const [showNetwork, setShowNetwork] = useState(false);
  const inputRef = useRef<HTMLInputElement>(null);

  useEffect(() => {
    const reload = () =>
      engine
        .list()
        .then((list) => setItems((cur) => list.map((r) => toItem(r, cur.find((x) => x.id === r.id)))))
        .catch((e) => setError(String(e)));
    reload();
    const off = engine.onEvent((e: EngineEvent) => {
      switch (e.kind) {
        case "resync":
          reload();
          return;
        case "removed":
          setItems((l) => l.filter((x) => x.id !== e.id));
          return;
        case "updated":
          setItems((l) => {
            const prev = l.find((x) => x.id === e.record.id);
            const next = toItem(e.record, prev);
            return prev ? l.map((x) => (x.id === next.id ? next : x)) : [next, ...l];
          });
          return;
        case "progress":
          setItems((l) =>
            l.map((x) =>
              // Sonuçtan sonra gelen gecikmiş ilerleme durumu geri almasın.
              x.id !== e.id || x.status !== "running"
                ? x
                : { ...x, downloaded: e.downloaded, size: e.total ?? x.size, bps: e.bps, live: e.connections, name: e.name ?? x.name },
            ),
          );
      }
    });
    return () => {
      off.then((f) => f());
    };
  }, []);

  async function act(p: Promise<unknown>) {
    setError(null);
    try {
      await p;
    } catch (e) {
      setError(String(e));
    }
  }

  async function add(e: React.FormEvent) {
    e.preventDefault();
    const links = url.split(/\s+/).map((s) => s.trim()).filter(Boolean);
    if (links.length === 0) return;
    setUrl("");
    for (const l of links) await act(engine.add({ url: l }));
    inputRef.current?.focus();
  }

  const totals = useMemo(() => {
    const active = items.filter((i) => i.status === "running");
    return { active: active.length, bps: active.reduce((s, i) => s + i.bps, 0) };
  }, [items]);

  return (
    <div className="flex h-full flex-col">
      <header className="flex items-center gap-3 border-b border-border px-5 py-3" data-tauri-drag-region>
        <ArrowDownToLine className="size-5 text-primary" aria-hidden />
        <h1 className="text-base font-semibold">Akış</h1>
        <span className="ml-auto text-xs text-muted-foreground tabular-nums" aria-live="polite">
          {totals.active > 0 ? `${totals.active} etkin · ${formatBytes(totals.bps)}/s` : "Boşta"}
        </span>
        <Button variant="ghost" size="icon" onClick={() => setShowNetwork(true)} aria-label="Ağ ayarları" title="Ağ ayarları">
          <Network />
        </Button>
      </header>

      <form onSubmit={add} className="flex gap-2 px-5 py-3">
        <label htmlFor="url" className="sr-only">İndirme bağlantısı</label>
        <input
          id="url"
          ref={inputRef}
          value={url}
          onChange={(e) => setUrl(e.target.value)}
          placeholder="https:// bağlantısı yapıştırın (birden fazlası için boşlukla ayırın)"
          autoFocus
          spellCheck={false}
          className="h-9 flex-1 rounded-md border border-border bg-transparent px-3 text-sm outline-none focus-visible:ring-2 focus-visible:ring-ring"
        />
        <Button type="submit" disabled={!url.trim()}>
          <Plus aria-hidden /> Ekle
        </Button>
      </form>
      {error && (
        <p role="alert" className="mx-5 mb-2 rounded-md bg-destructive/10 px-3 py-2 text-sm text-destructive">
          {error}
        </p>
      )}

      <main className="flex-1 overflow-y-auto px-5 pb-5">
        {items.length === 0 ? (
          <div className="flex h-full flex-col items-center justify-center gap-2 text-center text-muted-foreground">
            <ArrowDownToLine className="size-10 opacity-40" aria-hidden />
            <p className="text-sm">Henüz indirme yok. Yukarıya bir bağlantı yapıştırın.</p>
          </div>
        ) : (
          <ul className="flex flex-col gap-2">
            <AnimatePresence initial={false}>
              {items.map((it) => (
                <Row
                  key={it.id}
                  item={it}
                  onPause={() => act(engine.pause(it.id))}
                  onResume={() => act(engine.resume(it.id))}
                  onReveal={() => it.path && act(engine.reveal(it.path))}
                  onRemove={() => act(engine.remove(it.id, it.status !== "done"))}
                />
              ))}
            </AnimatePresence>
          </ul>
        )}
      </main>
      <AnimatePresence>{showNetwork && <NetworkSettings onClose={() => setShowNetwork(false)} />}</AnimatePresence>
    </div>
  );
}

function Row({ item, onPause, onResume, onReveal, onRemove }: { item: Item; onPause: () => void; onResume: () => void; onReveal: () => void; onRemove: () => void }) {
  const total = item.size;
  const pct = total ? Math.min(100, (item.downloaded / total) * 100) : null;
  const eta = total && item.bps > 0 ? (total - item.downloaded) / item.bps : NaN;
  const status =
    item.status === "done"
      ? `Tamamlandı · ${formatBytes(item.downloaded)}`
      : item.status === "paused"
        ? `${item.error ? "Yarıda kaldı" : "Duraklatıldı"} · ${formatBytes(item.downloaded)}${total ? ` / ${formatBytes(total)}` : ""}`
        : item.status === "failed"
          ? item.error ?? "Hata"
          : `${formatBytes(item.downloaded)}${total ? ` / ${formatBytes(total)}` : ""} · ${formatBytes(item.bps)}/s · ${formatEta(eta)} · ${item.live} bağlantı`;

  return (
    <motion.li
      layout
      initial={{ opacity: 0, y: -6 }}
      animate={{ opacity: 1, y: 0 }}
      exit={{ opacity: 0, height: 0 }}
      transition={{ duration: 0.18 }}
      className="rounded-lg border border-border px-4 py-3"
    >
      <div className="flex items-center gap-3">
        {item.status === "done" ? (
          <CheckCircle2 className="size-4 shrink-0 text-success" aria-label="Tamamlandı" />
        ) : item.status === "failed" ? (
          <TriangleAlert className="size-4 shrink-0 text-destructive" aria-label="Hata" />
        ) : (
          <ArrowDownToLine className="size-4 shrink-0 text-primary" aria-hidden />
        )}
        <div className="min-w-0 flex-1">
          <p className="truncate text-sm font-medium" title={item.url}>{displayName(item)}</p>
          <p className={cn("truncate text-xs tabular-nums", item.status === "failed" ? "text-destructive" : "text-muted-foreground")} title={item.error ?? undefined}>
            {status}
          </p>
        </div>
        <div className="flex gap-1">
          {item.status === "running" && (
            <Button variant="ghost" size="icon" onClick={onPause} aria-label="Duraklat"><Pause /></Button>
          )}
          {(item.status === "paused" || item.status === "failed") && (
            <Button variant="ghost" size="icon" onClick={onResume} aria-label="Sürdür"><Play /></Button>
          )}
          {item.status === "done" && (
            <Button variant="ghost" size="icon" onClick={onReveal} aria-label="Klasörde göster"><FolderOpen /></Button>
          )}
          {item.status !== "running" && (
            <Button
              variant="ghost"
              size="icon"
              onClick={onRemove}
              aria-label={item.status === "done" ? "Listeden kaldır (dosya kalır)" : "Kaldır ve yarım dosyayı sil"}
              title={item.status === "done" ? "Listeden kaldır (dosya kalır)" : "Kaldır ve yarım dosyayı sil"}
            >
              <X />
            </Button>
          )}
        </div>
      </div>
      {item.status !== "done" && (
        <div className="mt-2 h-1.5 overflow-hidden rounded-full bg-muted" role="progressbar" aria-valuemin={0} aria-valuemax={100} aria-valuenow={pct ?? undefined}>
          <motion.div
            className={cn("h-full rounded-full", item.status === "failed" ? "bg-destructive" : item.status === "paused" ? "bg-muted-foreground" : "bg-primary")}
            animate={{ width: `${pct ?? 100}%`, opacity: pct === null && item.status === "running" ? [0.4, 1, 0.4] : 1 }}
            transition={{ width: { duration: 0.25, ease: "linear" }, opacity: { duration: 1.2, repeat: pct === null ? Infinity : 0 } }}
          />
        </div>
      )}
    </motion.li>
  );
}
