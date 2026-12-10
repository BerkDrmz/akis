import { useEffect, useId, useRef, useState } from "react";
import { ExternalLink, FolderOpen, Info, Pause, Play, Save, SlidersHorizontal, Trash2, Waypoints } from "lucide-react";
import { ErrorCard } from "@/components/ErrorCard";
import { PreviewCard } from "@/components/PreviewCard";
import { ServerPlace } from "@/components/ServerPlace";
import { Button } from "@/components/ui/button";
import { field } from "@/components/ui/dialog";
import { engine, errorText, type Category, type FixKind, type Queue } from "@/lib/engine";
import { explanationOf, useExplanations } from "@/lib/explain";
import { canKeep, canPause, canResume, displayName, formatDate, hostOf, statusText, type Item } from "@/lib/view";
import { cn, formatBytes } from "@/lib/utils";

type Props = {
  items: Item[];
  queues: Queue[];
  categories: Category[];
  onSettings: (it: Item) => void;
  /** Hata kartındaki öneri (§13 madde 10). */
  onFix: (it: Item, kind: FixKind) => void;
  onProperties: (it: Item) => void;
  onDelete: (withFile: boolean) => void;
  onError: (text: string | null) => void;
};

const select = cn(field, "h-8 text-xs");

/** Seçili indirmenin ayrıntıları ve eylemleri; çoklu seçimde toplu eylemler. Tam özellikler `PropertiesDialog`'da. */
export function Inspector({ items, queues, categories, onSettings, onFix, onProperties, onDelete, onError }: Props) {
  const ids = items.map((x) => x.id);
  const act = (p: Promise<unknown>) => {
    onError(null);
    p.catch((e) => onError(errorText(e)));
  };
  const queueSel = useId();
  const catSel = useId();
  const one = items.length === 1 ? items[0] : null;

  const common = (
    <div className="grid gap-2">
      <div className="grid grid-cols-[4.5rem_1fr] items-center gap-2">
        <label htmlFor={queueSel} className="text-xs text-muted-foreground">Kuyruk</label>
        <select
          id={queueSel}
          className={select}
          value={items.every((x) => x.queue_id === items[0].queue_id) ? String(items[0].queue_id ?? "") : "mixed"}
          onChange={(e) => e.target.value !== "mixed" && act(engine.moveToQueue(ids, e.target.value ? Number(e.target.value) : null))}
        >
          <option value="">Kuyruk yok</option>
          {items.some((x) => x.queue_id !== items[0].queue_id) && <option value="mixed" disabled>Karışık</option>}
          {queues.map((q) => (
            <option key={q.id} value={q.id}>{q.name}</option>
          ))}
        </select>
        <label htmlFor={catSel} className="text-xs text-muted-foreground">Kategori</label>
        <select
          id={catSel}
          className={select}
          value={items.every((x) => x.category === items[0].category) ? (items[0].category ?? "") : "mixed"}
          onChange={(e) => e.target.value !== "mixed" && act(engine.setCategory(ids, e.target.value || null))}
        >
          <option value="">Kategorisiz</option>
          {items.some((x) => x.category !== items[0].category) && <option value="mixed" disabled>Karışık</option>}
          {categories.map((c) => (
            <option key={c.id} value={c.id}>{c.name}</option>
          ))}
        </select>
      </div>
    </div>
  );

  if (!one) {
    const pausable = items.filter(canPause);
    const resumable = items.filter(canResume);
    const total = items.reduce((n, x) => n + (x.size ?? x.downloaded), 0);
    return (
      <aside aria-label="Seçim" className="flex w-72 shrink-0 flex-col bg-background gap-4 overflow-y-auto border-l border-border p-4">
        <div>
          <h2 className="text-sm font-semibold">{items.length} indirme seçili</h2>
          <p className="text-xs text-muted-foreground tabular-nums">Toplam {formatBytes(total)}</p>
        </div>
        <div className="flex flex-wrap gap-2">
          <Button size="sm" variant="secondary" disabled={!resumable.length} onClick={() => resumable.forEach((x) => act(engine.resume(x.id)))}>
            <Play aria-hidden /> Sürdür ({resumable.length})
          </Button>
          <Button size="sm" variant="secondary" disabled={!pausable.length} onClick={() => pausable.forEach((x) => act(engine.pause(x.id)))}>
            <Pause aria-hidden /> Durdur ({pausable.length})
          </Button>
        </div>
        {common}
        <div className="mt-auto grid gap-2">
          <Button size="sm" variant="ghost" onClick={() => onDelete(false)}><Trash2 aria-hidden /> Listeden kaldır</Button>
          <Button size="sm" variant="ghost" className="text-destructive" onClick={() => onDelete(true)}><Trash2 aria-hidden /> Dosyalarıyla çöpe at</Button>
        </div>
      </aside>
    );
  }

  return <Single it={one} common={common} act={act} onSettings={onSettings} onFix={onFix} onProperties={onProperties} onDelete={onDelete} />;
}

function Single({
  it,
  common,
  act,
  onSettings,
  onFix,
  onProperties,
  onDelete,
}: {
  it: Item;
  common: React.ReactNode;
  act: (p: Promise<unknown>) => void;
  onSettings: (it: Item) => void;
  onFix: (it: Item, kind: FixKind) => void;
  onProperties: (it: Item) => void;
  onDelete: (withFile: boolean) => void;
}) {
  const [link, setLink] = useState("");
  const [linkError, setLinkError] = useState<string | null>(null);
  const [checking, setChecking] = useState(false);
  const [note, setNote] = useState(it.note ?? "");
  const noteId = useId();
  const linkId = useId();
  const linkInput = useRef<HTMLInputElement>(null);
  useExplanations();
  const x = explanationOf(it.error_code);
  // Yeni bağlantı bekleyen indirmede alan zaten panelde; başka durumda Özellikler açılır.
  const fix = (kind: FixKind) => (kind === "new_link" && it.needs_link ? linkInput.current?.focus() : onFix(it, kind));
  useEffect(() => setNote(it.note ?? ""), [it.id, it.note]);
  const pct = it.size ? Math.min(100, (it.downloaded / it.size) * 100) : null;
  const stopped = it.status === "paused" || it.status === "failed" || (it.status === "queued" && !it.error);
  const mirrors = it.settings.mirrors.length;

  async function submitLink(e: React.FormEvent) {
    e.preventDefault();
    setLinkError(null);
    setChecking(true);
    try {
      await engine.refreshLink(it.id, link.trim());
      setLink("");
    } catch (err) {
      setLinkError(errorText(err));
    } finally {
      setChecking(false);
    }
  }

  const facts: [string, React.ReactNode][] = [
    ["Site", hostOf(it.url)],
    ["Sunucu", <ServerPlace id={it.id} url={it.url} />],
    ["Boyut", it.size ? formatBytes(it.size) : "bilinmiyor"],
    ["Klasör", it.dir],
    ["Eklendi", formatDate(it.created_at)],
    ...(it.finished_at ? ([["Bitti", formatDate(it.finished_at)]] as [string, string][]) : []),
    ...(it.status === "running" ? ([["Bağlantı", String(it.live)]] as [string, string][]) : []),
    ...(it.sha256 ? ([["SHA-256", it.sha256]] as [string, string][]) : []),
  ];

  return (
    <aside aria-label="İndirme ayrıntıları" className="flex w-72 shrink-0 flex-col bg-background gap-4 overflow-y-auto border-l border-border p-4">
      <PreviewCard it={it} act={act} />
      <div className="min-w-0">
        <h2 className="text-sm font-semibold break-words">{displayName(it)}</h2>
        <p className={cn("mt-0.5 text-xs", it.status === "failed" ? "text-destructive" : "text-muted-foreground")}>{it.status === "failed" && x ? "İndirilemedi" : statusText(it)}</p>
        {it.error && !x && it.status !== "failed" && <p className="mt-1 text-xs text-muted-foreground">{it.error}</p>}
        {pct !== null && it.status !== "done" && (
          <div className="mt-2 h-1.5 overflow-hidden rounded-full bg-muted" role="progressbar" aria-valuemin={0} aria-valuemax={100} aria-valuenow={Math.round(pct)}>
            <div className={cn("h-full rounded-full transition-[width]", it.status === "running" ? "bg-primary" : "bg-muted-foreground")} style={{ width: `${pct}%` }} />
          </div>
        )}
      </div>

      {x && it.status !== "done" && it.status !== "running" && <ErrorCard x={x} raw={it.error} soft={it.status !== "failed"} onFix={fix} />}

      <div className="flex flex-wrap gap-1.5">
        {canPause(it) && <Button size="sm" variant="secondary" onClick={() => act(engine.pause(it.id))}><Pause aria-hidden /> Durdur</Button>}
        {canKeep(it) && <Button size="sm" variant="secondary" onClick={() => act(engine.stopAndKeep(it.id))} title="Sonu olmayan akış: şimdiye kadar ineni dosya olarak saklar"><Save aria-hidden /> Durdur ve sakla</Button>}
        {canResume(it) && !(x && it.status === "failed" && x.fixes.some((f) => f.kind === "retry")) && <Button size="sm" onClick={() => act(engine.resume(it.id))}><Play aria-hidden /> {it.status === "queued" ? "Başlat" : "Sürdür"}</Button>}
        {it.status === "done" && it.path && !it.missing && (
          <>
            <Button size="sm" onClick={() => act(engine.openFile(it.path!))}><ExternalLink aria-hidden /> Aç</Button>
            <Button size="sm" variant="secondary" onClick={() => act(engine.reveal(it.path!))}><FolderOpen aria-hidden /> Klasörde göster</Button>
          </>
        )}
        {stopped && <Button size="sm" variant="ghost" onClick={() => onSettings(it)}><SlidersHorizontal aria-hidden /> Bağlantı ayarları</Button>}
        <Button size="sm" variant="ghost" onClick={() => onProperties(it)} title="Alt+Enter"><Info aria-hidden /> Özellikler</Button>
      </div>

      {it.needs_link && (
        <form onSubmit={submitLink} className="grid gap-1.5">
          <label htmlFor={linkId} className="text-xs font-medium">Yeni bağlantı</label>
          <input ref={linkInput} id={linkId} className={cn(field, "h-8 text-xs")} value={link} spellCheck={false} placeholder="Sayfadan yeniden alıp yapıştırın" onChange={(e) => setLink(e.target.value)} />
          <Button size="sm" type="submit" disabled={!link.trim() || checking}>{checking ? "Denetleniyor…" : "Doğrula ve sürdür"}</Button>
          {linkError && <p role="alert" className="text-xs text-destructive">{linkError}</p>}
        </form>
      )}

      {common}

      <dl className="grid grid-cols-[4.5rem_1fr] gap-x-2 gap-y-1 text-xs">
        {facts.map(([k, v]) => (
          <div key={k} className="contents">
            <dt className="text-muted-foreground">{k}</dt>
            <dd className="min-w-0 break-all select-text">{v}</dd>
          </div>
        ))}
        {mirrors > 0 && (
          <>
            <dt className="text-muted-foreground">Aynalar</dt>
            <dd className="flex items-center gap-1"><Waypoints className="size-3" aria-hidden /> {mirrors}</dd>
          </>
        )}
      </dl>
      <p className="text-xs break-all text-muted-foreground select-text">{it.url}</p>

      <div className="grid gap-1">
        <label htmlFor={noteId} className="text-xs font-medium">Açıklama</label>
        <textarea
          id={noteId}
          className="min-h-14 w-full rounded-md border border-border bg-transparent px-2 py-1.5 text-xs outline-none select-text focus-visible:ring-2 focus-visible:ring-ring"
          value={note}
          placeholder="Bu indirme için not (aramada da bulunur)"
          onChange={(e) => setNote(e.target.value)}
          onBlur={() => note !== (it.note ?? "") && act(engine.setNote(it.id, note || null))}
        />
      </div>

      <div className="mt-auto grid gap-1">
        <Button size="sm" variant="ghost" onClick={() => onDelete(false)}><Trash2 aria-hidden /> Listeden kaldır</Button>
        {it.status === "done" && !it.missing && (
          <Button size="sm" variant="ghost" className="text-destructive" onClick={() => onDelete(true)}><Trash2 aria-hidden /> Dosyayla çöpe at</Button>
        )}
      </div>
    </aside>
  );
}
