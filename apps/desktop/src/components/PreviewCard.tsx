import { useEffect, useId, useState } from "react";
import { AnimatePresence, motion } from "motion/react";
import { Eye, FileQuestion, Hand, RotateCcw } from "lucide-react";
import { FileGlyph } from "@/components/add/parts";
import { Button } from "@/components/ui/button";
import { engine, errorText, MIN_PREVIEW, type FileView } from "@/lib/engine";
import { dragOut } from "@/lib/drag";
import { type Item } from "@/lib/view";
import { cn, formatBytes } from "@/lib/utils";
import { t } from "@/lib/i18n";

const isMac = typeof navigator !== "undefined" && /Mac/.test(navigator.platform);

/** Ayrıntı panelinin başındaki önizleme (B05, B07, B08): küçük resim, diskte mi, sürükleme, indirilirken önizleme. */
export function PreviewCard({ it, act }: { it: Item; act: (p: Promise<unknown>) => void }) {
  if (it.status === "done") return it.missing ? <Missing it={it} act={act} /> : <Finished it={it} act={act} />;
  // Videonun yarısı açılamaz (görüntü ve ses ayrı iner); sıralı indirme de ona göre değil.
  if (it.settings.video || it.settings.gallery) return null;
  return <Unfinished it={it} />;
}

const frame = "relative grid aspect-[16/10] w-full shrink-0 place-items-center overflow-hidden rounded-xl bg-muted/50 ring-1 ring-border ring-inset";

function Finished({ it, act }: { it: Item; act: (p: Promise<unknown>) => void }) {
  const [view, setView] = useState<FileView | null>(null);
  useEffect(() => {
    let live = true;
    setView(null);
    engine
      .fileView(it.id)
      .then((v) => live && setView(v))
      .catch(() => live && setView({ exists: false, modified: null, thumbnail: null }));
    return () => {
      live = false;
    };
  }, [it.id, it.path, it.finished_at]);

  if (view && !view.exists) return <Missing it={it} act={act} />;
  // Galeri klasördür: Hızlı Bakış yalnızca klasör simgesi gösterir, doğrudan açılır.
  const quick = isMac && !it.settings.gallery;
  const open = () => act(quick ? engine.quickLook(it.id) : engine.openFile(it.path!));
  return (
    <button
      type="button"
      draggable
      onDragStart={(e) => {
        e.preventDefault();
        dragOut([it.id]).catch(() => {});
      }}
      onClick={open}
      className={cn(frame, "group cursor-grab outline-none focus-visible:ring-2 focus-visible:ring-ring active:cursor-grabbing")}
      aria-label={t(`${it.name ?? "Dosya"}: önizle ya da sürükleyip bırak`, `${it.name ?? "File"}: preview or drag and drop`)}
      title={quick ? t("Tıklayın: Hızlı Bakış · Sürükleyin: Finder'a, masaüstüne, e-postaya", "Click: Quick Look · Drag: to Finder, the desktop, email") : t("Tıklayın: aç · Sürükleyin: klasöre, masaüstüne, e-postaya", "Click: open · Drag: to a folder, the desktop, email")}
    >
      <AnimatePresence mode="wait" initial={false}>
        {view?.thumbnail ? (
          <motion.img
            key="thumb"
            src={view.thumbnail}
            alt=""
            draggable={false}
            className="absolute inset-0 size-full object-contain p-3 drop-shadow-sm"
            initial={{ opacity: 0, scale: 0.98 }}
            animate={{ opacity: 1, scale: 1 }}
            transition={{ duration: 0.25, ease: [0.22, 1, 0.36, 1] }}
          />
        ) : (
          <motion.span key="glyph" initial={{ opacity: 0 }} animate={{ opacity: view ? 1 : 0.5 }} className={cn(!view && "animate-pulse")}>
            <FileGlyph category={it.category} className="size-14" />
          </motion.span>
        )}
      </AnimatePresence>
      <span className="pointer-events-none absolute inset-x-2 bottom-2 flex items-center justify-center gap-1.5 rounded-lg bg-background/80 px-2 py-1 text-11 text-muted-foreground opacity-0 shadow-sm backdrop-blur transition-opacity duration-200 group-hover:opacity-100 group-focus-visible:opacity-100">
        <Eye className="size-3" aria-hidden /> {quick ? t("Hızlı Bakış", "Quick Look") : t("Aç", "Open")}
        <span aria-hidden>·</span>
        <Hand className="size-3" aria-hidden /> {t("Sürükleyin", "Drag")}
      </span>
    </button>
  );
}

function Missing({ it, act }: { it: Item; act: (p: Promise<unknown>) => void }) {
  // Dosya geri konduysa motor kaydı yeniden yayımlar ve kart kendiliğinden döner.
  useEffect(() => {
    if (it.missing) engine.fileView(it.id).catch(() => {});
  }, [it.id, it.missing]);
  return (
    <div className={cn(frame, "content-center gap-2 p-4 text-center")}>
      <span className="grid size-11 place-items-center rounded-2xl bg-background text-muted-foreground ring-1 ring-border ring-inset" aria-hidden>
        <FileQuestion className="size-5" strokeWidth={1.6} />
      </span>
      <div>
        <p className="text-xs font-medium">{t("Dosya diskte yok", "File is not on disk")}</p>
        <p className="text-11 text-muted-foreground">{t("Taşınmış ya da silinmiş olabilir.", "It may have been moved or deleted.")}</p>
      </div>
      <Button size="sm" variant="secondary" className="h-7 text-xs" onClick={() => act(engine.redownload(it.id))}>
        <RotateCcw aria-hidden /> {t("Yeniden indir", "Download again")}
      </Button>
    </div>
  );
}

function Unfinished({ it }: { it: Item }) {
  const [busy, setBusy] = useState(false);
  const [note, setNote] = useState<{ text: string; bad?: boolean } | null>(null);
  const seqId = useId();
  const on = !!it.settings.sequential;
  const ready = it.downloaded >= MIN_PREVIEW;
  useEffect(() => setNote(null), [it.id]);

  async function toggle() {
    setNote(null);
    try {
      await engine.setSequential(it.id, !on);
    } catch (e) {
      setNote({ text: errorText(e), bad: true });
    }
  }

  async function preview() {
    setBusy(true);
    setNote(null);
    try {
      const p = await engine.preview(it.id);
      setNote({
        text: p.total
          ? t(`İlk ${formatBytes(p.bytes)} açıldı (${Math.floor((p.bytes / p.total) * 100)}%).`, `Opened the first ${formatBytes(p.bytes)} (${Math.floor((p.bytes / p.total) * 100)}%).`)
          : t(`İlk ${formatBytes(p.bytes)} açıldı.`, `Opened the first ${formatBytes(p.bytes)}.`),
      });
    } catch (e) {
      setNote({ text: errorText(e), bad: true });
    } finally {
      setBusy(false);
    }
  }

  return (
    <div className="grid shrink-0 gap-2.5 rounded-xl bg-muted/40 p-3 ring-1 ring-border ring-inset">
      <div className="flex items-start gap-3">
        <FileGlyph category={it.category} className="size-10 rounded-xl" />
        <div className="grid min-w-0 flex-1 gap-0.5">
          <label htmlFor={seqId} className="flex cursor-pointer items-center justify-between gap-2 text-xs font-medium">
            {t("Sırayla indir", "Download in order")}
            <Toggle id={seqId} on={on} onChange={toggle} />
          </label>
          <p className="text-11 leading-snug text-muted-foreground">
            {on ? t("Bağlantılar dosyayı baştan sona alır; inen kısım oynatılabilir.", "Connections fetch the file from start to end; the downloaded part is playable.") : t("Açarsanız dosya baştan sona alınır ve inerken açılabilir.", "If you turn this on, the file is fetched from start to end and can be opened while downloading.")}
          </p>
        </div>
      </div>
      <Button size="sm" variant="secondary" className="h-7 text-xs" disabled={!ready || busy} onClick={preview} title={ready ? t("Yarım dosyanın inen başı varsayılan oynatıcıda açılır", "The downloaded beginning of the partial file opens in the default player") : t("Biraz daha inmesi gerekiyor", "It needs to download a bit more")}>
        <Eye aria-hidden /> {busy ? t("Hazırlanıyor…", "Preparing…") : t("İndirilirken önizle", "Preview while downloading")}
      </Button>
      <AnimatePresence initial={false}>
        {note && (
          <motion.p
            key={note.text}
            role={note.bad ? "alert" : "status"}
            className={cn("text-11 leading-snug", note.bad ? "text-destructive" : "text-muted-foreground")}
            initial={{ opacity: 0, height: 0 }}
            animate={{ opacity: 1, height: "auto" }}
            exit={{ opacity: 0, height: 0 }}
          >
            {note.text}
          </motion.p>
        )}
      </AnimatePresence>
      {on && !note && <p className="text-11 leading-snug text-muted-foreground">{t("Bazı MP4'ler dizinini sonda taşır; onlar bitmeden açılmayabilir. MKV, WebM ve MP3 genelde açılır.", "Some MP4s keep their index at the end and may not open until finished. MKV, WebM and MP3 usually do.")}</p>}
    </div>
  );
}

function Toggle({ id, on, onChange }: { id: string; on: boolean; onChange: () => void }) {
  return (
    <button
      id={id}
      type="button"
      role="switch"
      aria-checked={on}
      onClick={(e) => {
        e.preventDefault();
        onChange();
      }}
      className={cn("relative h-[18px] w-8 shrink-0 rounded-full transition-colors duration-200 outline-none focus-visible:ring-2 focus-visible:ring-ring", on ? "bg-primary" : "bg-muted-foreground/30")}
    >
      <motion.span
        className="absolute top-0.5 left-0.5 size-3.5 rounded-full bg-background shadow-sm"
        animate={{ x: on ? 14 : 0 }}
        transition={{ type: "spring", stiffness: 520, damping: 34 }}
        aria-hidden
      />
    </button>
  );
}
