import { useEffect, useId, useRef, useState } from "react";
import { Activity, ExternalLink, Film, FolderOpen, HatGlasses, Images, Info, Pause, Play, Save, ShieldAlert, ShieldCheck, SlidersHorizontal, Trash2, Waypoints } from "lucide-react";
import { ErrorCard } from "@/components/ErrorCard";
import { PreviewCard } from "@/components/PreviewCard";
import { ServerPlace } from "@/components/ServerPlace";
import { Button } from "@/components/ui/button";
import { field } from "@/components/ui/dialog";
import { engine, errorText, type Category, type FileSafety, type FixKind, type Queue } from "@/lib/engine";
import { explanationOf, useExplanations } from "@/lib/explain";
import { plural, t } from "@/lib/i18n";
import { categoryName, queueName } from "@/lib/names";
import { canKeep, canPause, canResume, displayName, formatDate, hostOf, statusText, type Item } from "@/lib/view";
import { cn, formatBytes } from "@/lib/utils";
import { specLabel } from "@/lib/video";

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
        <label htmlFor={queueSel} className="text-xs text-muted-foreground">{t("Kuyruk", "Queue")}</label>
        <select
          id={queueSel}
          className={select}
          value={items.every((x) => x.queue_id === items[0].queue_id) ? String(items[0].queue_id ?? "") : "mixed"}
          onChange={(e) => e.target.value !== "mixed" && act(engine.moveToQueue(ids, e.target.value ? Number(e.target.value) : null))}
        >
          <option value="">{t("Kuyruk yok", "No queue")}</option>
          {items.some((x) => x.queue_id !== items[0].queue_id) && <option value="mixed" disabled>{t("Karışık", "Mixed")}</option>}
          {queues.map((q) => (
            <option key={q.id} value={q.id}>{queueName(q)}</option>
          ))}
        </select>
        <label htmlFor={catSel} className="text-xs text-muted-foreground">{t("Kategori", "Category")}</label>
        <select
          id={catSel}
          className={select}
          value={items.every((x) => x.category === items[0].category) ? (items[0].category ?? "") : "mixed"}
          onChange={(e) => e.target.value !== "mixed" && act(engine.setCategory(ids, e.target.value || null))}
        >
          <option value="">{t("Kategorisiz", "No category")}</option>
          {items.some((x) => x.category !== items[0].category) && <option value="mixed" disabled>{t("Karışık", "Mixed")}</option>}
          {categories.map((c) => (
            <option key={c.id} value={c.id}>{categoryName(c)}</option>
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
      <aside aria-label={t("Seçim", "Selection")} className="flex w-72 shrink-0 flex-col bg-background gap-4 overflow-y-auto border-l border-border p-4">
        <div>
          <h2 className="text-sm font-semibold">{plural(items.length, `${items.length} indirme seçili`, `${items.length} download selected`, `${items.length} downloads selected`)}</h2>
          <p className="text-xs text-muted-foreground tabular-nums">{t("Toplam", "Total")} {formatBytes(total)}</p>
        </div>
        <div className="flex flex-wrap gap-2">
          <Button size="sm" variant="secondary" disabled={!resumable.length} onClick={() => resumable.forEach((x) => act(engine.resume(x.id)))}>
            <Play aria-hidden /> {t("Sürdür", "Resume")} ({resumable.length})
          </Button>
          <Button size="sm" variant="secondary" disabled={!pausable.length} onClick={() => pausable.forEach((x) => act(engine.pause(x.id)))}>
            <Pause aria-hidden /> {t("Durdur", "Pause")} ({pausable.length})
          </Button>
        </div>
        {common}
        <div className="mt-auto grid gap-2">
          <Button size="sm" variant="ghost" onClick={() => onDelete(false)}><Trash2 aria-hidden /> {t("Listeden kaldır", "Remove from list")}</Button>
          <Button size="sm" variant="ghost" className="text-destructive" onClick={() => onDelete(true)}><Trash2 aria-hidden /> {t("Dosyalarıyla çöpe at", "Move files to Trash")}</Button>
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
  // Videonun kalitesi ve oturumu bağlantı ayarında değil, video penceresinde seçilir.
  const video = !!it.settings.video;
  const gallery = !!it.settings.gallery;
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
    [t("Site", "Site"), hostOf(it.url)],
    [t("Sunucu", "Server"), <ServerPlace id={it.id} url={it.url} />],
    [t("Boyut", "Size"), it.size ? formatBytes(it.size) : t("bilinmiyor", "unknown")],
    ...(it.settings.video ? ([[t("Kalite", "Quality"), specLabel(it.settings.video)]] as [string, string][]) : []),
    [t("Klasör", "Folder"), it.dir],
    [t("Eklendi", "Added"), formatDate(it.created_at)],
    ...(it.finished_at ? ([[t("Bitti", "Finished"), formatDate(it.finished_at)]] as [string, string][]) : []),
    ...(it.status === "running" && !video && !gallery ? ([[t("Bağlantı", "Connections"), String(it.live)]] as [string, string][]) : []),
    ...(it.sha256 ? ([["SHA-256", it.sha256]] as [string, string][]) : []),
  ];

  return (
    <aside aria-label={t("İndirme ayrıntıları", "Download details")} className="flex w-72 shrink-0 flex-col bg-background gap-4 overflow-y-auto border-l border-border p-4">
      <PreviewCard it={it} act={act} />
      <div className="min-w-0">
        <h2 className="text-sm font-semibold break-words">{displayName(it)}</h2>
        <p className={cn("mt-0.5 text-xs", it.status === "failed" ? "text-destructive" : "text-muted-foreground")}>{it.status === "failed" && x ? t("İndirilemedi", "Download failed") : statusText(it)}</p>
        {it.settings.private && (
          <p className="mt-1 inline-flex items-center gap-1 rounded-md bg-muted px-1.5 py-0.5 text-11 text-muted-foreground">
            <HatGlasses className="size-3 shrink-0" aria-hidden />
            {t("Gizli pencere · çerezler kaydedilmedi", "Private window · cookies not saved")}
          </p>
        )}
        {it.error && !x && it.status !== "failed" && <p className="mt-1 text-xs text-muted-foreground">{it.error}</p>}
        {pct !== null && it.status !== "done" && (
          <div className="mt-2 h-1.5 overflow-hidden rounded-full bg-muted" role="progressbar" aria-valuemin={0} aria-valuemax={100} aria-valuenow={Math.round(pct)}>
            <div className={cn("h-full rounded-full", it.status === "running" ? "bg-primary" : "bg-muted-foreground")} style={{ width: `${pct}%` }} />
          </div>
        )}
      </div>

      {x && it.status !== "done" && it.status !== "running" && <ErrorCard x={it.settings.gallery ? { ...x, fixes: x.fixes.filter((f) => f.kind !== "certificate") } : x} raw={it.error} soft={it.status !== "failed"} onFix={fix} />}

      {it.status === "done" && it.path && !it.missing && <Safety key={it.path} path={it.path} />}

      <div className="flex flex-wrap gap-1.5 empty:hidden [&>button]:flex-1">
        {canPause(it) && <Button size="sm" variant="secondary" onClick={() => act(engine.pause(it.id))}><Pause aria-hidden /> {t("Durdur", "Pause")}</Button>}
        {canKeep(it) && <Button size="sm" variant="secondary" onClick={() => act(engine.stopAndKeep(it.id))} title={t("Sonu olmayan akış: şimdiye kadar ineni dosya olarak saklar", "Endless stream: keeps what has been downloaded so far as a file")}><Save aria-hidden /> {t("Durdur ve sakla", "Stop and keep")}</Button>}
        {canResume(it) && !(x && it.status === "failed" && x.fixes.some((f) => f.kind === "retry")) && <Button size="sm" onClick={() => act(engine.resume(it.id))}><Play aria-hidden /> {it.status === "queued" ? t("Başlat", "Start") : t("Sürdür", "Resume")}</Button>}
        {it.status === "done" && it.path && !it.missing && (
          <>
            <Button size="sm" onClick={() => act(engine.openFile(it.path!))}><ExternalLink aria-hidden /> {t("Aç", "Open")}</Button>
            <Button size="sm" variant="secondary" onClick={() => act(engine.reveal(it.path!))}><FolderOpen aria-hidden /> {t("Klasörde göster", "Show in Finder")}</Button>
          </>
        )}
      </div>
      <div className="-mt-2 grid grid-cols-2 gap-x-1 [&>button]:h-7 [&>button]:justify-start [&>button]:px-2 [&>button]:text-xs [&>button]:text-muted-foreground">
        {stopped && video && <Button size="sm" variant="ghost" onClick={() => onFix(it, "video_options")}><Film aria-hidden /> {t("Video seçenekleri", "Video options")}</Button>}
        {stopped && gallery && <Button size="sm" variant="ghost" onClick={() => onFix(it, "gallery_options")}><Images aria-hidden /> {t("Seçenekler", "Options")}</Button>}
        {stopped && !video && !gallery && <Button size="sm" variant="ghost" onClick={() => onSettings(it)}><SlidersHorizontal aria-hidden /> {t("Bağlantı ayarları", "Connection settings")}</Button>}
        {it.status !== "done" && <Button size="sm" variant="ghost" onClick={() => act(engine.progressOpen(it.id))}><Activity aria-hidden /> {t("İlerleme", "Progress")}</Button>}
        <Button size="sm" variant="ghost" onClick={() => onProperties(it)} title="Alt+Enter"><Info aria-hidden /> {t("Özellikler", "Properties")}</Button>
      </div>

      {it.needs_link && (
        <form onSubmit={submitLink} className="grid gap-1.5">
          <label htmlFor={linkId} className="text-xs font-medium">{t("Yeni bağlantı", "New link")}</label>
          <input ref={linkInput} id={linkId} className={cn(field, "h-8 text-xs")} value={link} spellCheck={false} placeholder={t("Sayfadan yeniden alıp yapıştırın", "Copy it again from the page and paste it here")} onChange={(e) => setLink(e.target.value)} />
          <Button size="sm" type="submit" disabled={!link.trim() || checking}>{checking ? t("Denetleniyor…", "Checking…") : t("Doğrula ve sürdür", "Verify and resume")}</Button>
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
            <dt className="text-muted-foreground">{t("Aynalar", "Mirrors")}</dt>
            <dd className="flex items-center gap-1"><Waypoints className="size-3" aria-hidden /> {mirrors}</dd>
          </>
        )}
      </dl>
      <p className="text-xs break-all text-muted-foreground select-text">{it.url}</p>

      <div className="grid gap-1">
        <label htmlFor={noteId} className="text-xs font-medium">{t("Açıklama", "Note")}</label>
        <textarea
          id={noteId}
          className="min-h-14 w-full rounded-md border border-border bg-transparent px-2 py-1.5 text-xs outline-none select-text focus-visible:ring-2 focus-visible:ring-ring"
          value={note}
          placeholder={t("Bu indirme için not (aramada da bulunur)", "A note for this download (also searchable)")}
          onChange={(e) => setNote(e.target.value)}
          onBlur={() => note !== (it.note ?? "") && act(engine.setNote(it.id, note || null))}
        />
      </div>

      <div className="mt-auto grid gap-1">
        <Button size="sm" variant="ghost" onClick={() => onDelete(false)}><Trash2 aria-hidden /> {t("Listeden kaldır", "Remove from list")}</Button>
        {it.status === "done" && !it.missing && (
          <Button size="sm" variant="ghost" className="text-destructive" onClick={() => onDelete(true)}><Trash2 aria-hidden /> {t("Dosyayla çöpe at", "Move file to Trash")}</Button>
        )}
      </div>
    </aside>
  );
}

/** Program dosyasının yerel güvenlik denetimi: imzalayanı ya da tehlikeyi söyler; belgelerde boş. */
function Safety({ path }: { path: string }) {
  const [r, setR] = useState<FileSafety | null>(null);
  useEffect(() => {
    let live = true;
    engine.checkFile(path).then((x) => live && setR(x), () => {});
    return () => void (live = false);
  }, [path]);
  if (!r) return null;
  if (r.danger)
    return (
      <p role="alert" className="flex gap-2 rounded-lg bg-destructive/10 p-2.5 text-xs text-destructive">
        <ShieldAlert className="mt-px size-4 shrink-0" aria-hidden />
        {r.finding === "broken_signature"
          ? t("Bu programın imzası bozuk; sonradan değiştirilmiş olabilir. Yeniden indirin ya da silin.", "This program's signature is broken; it may have been changed. Download it again or delete it.")
          : t("Bu dosya belge gibi görünüyor ama aslında bir program. Beklemediğiniz bir dosyaysa silin.", "This file looks like a document but is actually a program. Delete it if you did not expect it.")}
      </p>
    );
  return (
    <p className="-mt-2 flex items-center gap-1.5 text-xs text-muted-foreground">
      {r.signer ? <ShieldCheck className="size-3.5 shrink-0 text-success" aria-hidden /> : <ShieldAlert className="size-3.5 shrink-0" aria-hidden />}
      {r.signer ? t(`İmzalayan: ${r.signer}`, `Signed by ${r.signer}`) : t("Geliştiricisi doğrulanamadı", "Developer could not be verified")}
    </p>
  );
}
