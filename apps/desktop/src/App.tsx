import { useEffect, useMemo, useRef, useState } from "react";
import { AnimatePresence, motion } from "motion/react";
import { ArrowDownToLine, CheckCircle2, FolderOpen, Pause, Play, Plus, TriangleAlert, X } from "lucide-react";
import { Button } from "@/components/ui/button";
import { engine, type EngineEvent } from "@/lib/engine";
import { cn, formatBytes, formatEta } from "@/lib/utils";

type Status = "running" | "paused" | "done" | "failed";

interface Item {
  id: number;
  url: string;
  name: string;
  status: Status;
  downloaded: number;
  total: number | null;
  bps: number;
  connections: number;
  path?: string;
  sha256?: string;
  error?: string;
}

function nameFromUrl(url: string) {
  try {
    const last = new URL(url).pathname.split("/").filter(Boolean).pop();
    return last ? decodeURIComponent(last) : url;
  } catch {
    return url;
  }
}

export default function App() {
  const [items, setItems] = useState<Item[]>([]);
  const [url, setUrl] = useState("");
  const [error, setError] = useState<string | null>(null);
  const inputRef = useRef<HTMLInputElement>(null);

  useEffect(() => {
    const off = engine.onEvent((e: EngineEvent) =>
      setItems((list) =>
        list.map((it) => {
          if (it.id !== e.id) return it;
          switch (e.kind) {
            case "progress":
              // Sonuçtan sonra gelen gecikmiş ilerleme durumu geri almasın.
              if (it.status !== "running") return it;
              return { ...it, status: "running", downloaded: e.downloaded, total: e.total, bps: e.bps, connections: e.connections, name: e.name ?? it.name };
            case "done":
              return { ...it, status: "done", downloaded: e.size, total: e.size, bps: 0, connections: 0, path: e.path, sha256: e.sha256, name: e.path.split(/[\\/]/).pop() ?? it.name };
            case "failed":
              return { ...it, status: e.paused ? "paused" : "failed", bps: 0, connections: 0, error: e.paused ? undefined : e.message };
          }
        }),
      ),
    );
    return () => {
      off.then((f) => f());
    };
  }, []);

  async function start(link: string, existing?: Item) {
    setError(null);
    try {
      const id = await engine.start({ url: link });
      const base: Item = existing
        ? { ...existing, id, status: "running", error: undefined }
        : { id, url: link, name: nameFromUrl(link), status: "running", downloaded: 0, total: null, bps: 0, connections: 0 };
      setItems((list) => (existing ? list.map((x) => (x.id === existing.id ? base : x)) : [base, ...list]));
    } catch (e) {
      setError(String(e));
    }
  }

  async function add(e: React.FormEvent) {
    e.preventDefault();
    const links = url.split(/\s+/).map((s) => s.trim()).filter(Boolean);
    if (links.length === 0) return;
    setUrl("");
    for (const l of links) await start(l);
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
                  onPause={() => engine.cancel(it.id)}
                  onResume={() => start(it.url, it)}
                  onReveal={() => it.path && engine.reveal(it.path)}
                  onRemove={() => setItems((l) => l.filter((x) => x.id !== it.id))}
                />
              ))}
            </AnimatePresence>
          </ul>
        )}
      </main>
    </div>
  );
}

function Row({ item, onPause, onResume, onReveal, onRemove }: { item: Item; onPause: () => void; onResume: () => void; onReveal: () => void; onRemove: () => void }) {
  const pct = item.total ? Math.min(100, (item.downloaded / item.total) * 100) : null;
  const eta = item.total && item.bps > 0 ? (item.total - item.downloaded) / item.bps : NaN;
  const status =
    item.status === "done"
      ? `Tamamlandı · ${formatBytes(item.downloaded)}`
      : item.status === "paused"
        ? `Duraklatıldı · ${formatBytes(item.downloaded)}${item.total ? ` / ${formatBytes(item.total)}` : ""}`
        : item.status === "failed"
          ? item.error ?? "Hata"
          : `${formatBytes(item.downloaded)}${item.total ? ` / ${formatBytes(item.total)}` : ""} · ${formatBytes(item.bps)}/s · ${formatEta(eta)} · ${item.connections} bağlantı`;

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
          <p className="truncate text-sm font-medium" title={item.url}>{item.name}</p>
          <p className={cn("truncate text-xs tabular-nums", item.status === "failed" ? "text-destructive" : "text-muted-foreground")}>{status}</p>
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
            <Button variant="ghost" size="icon" onClick={onRemove} aria-label="Listeden kaldır"><X /></Button>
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
