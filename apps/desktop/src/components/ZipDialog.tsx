import { useEffect, useId, useMemo, useRef, useState } from "react";
import { AnimatePresence, motion } from "motion/react";
import { Check, FileArchive, FolderOpen, Loader2, Lock, Search, ShieldCheck } from "lucide-react";
import { Button } from "@/components/ui/button";
import { Dialog, field } from "@/components/ui/dialog";
import { engine, errorText, type ZipEntry, type ZipExtracted, type ZipListing } from "@/lib/engine";
import { cn, formatBytes } from "@/lib/utils";
import { locale, plural, t } from "@/lib/i18n";

/** Bu kadar satırdan fazlası çizilmez; arama daraltır. */
const SHOWN = 1500;

type Phase = { kind: "loading" } | { kind: "error"; text: string } | { kind: "ready" } | { kind: "working" } | { kind: "done"; files: ZipExtracted[] };

const baseName = (p: string) => p.replace(/[\\/]+$/, "").split(/[\\/]/).pop() ?? p;
const folderOf = (p: string) => {
  const parts = p.split(/[\\/]/);
  parts.pop();
  return parts.join("/");
};

/** Uzun klasör yolunun son üç parçası. */
const shortDir = (d: string) => {
  const parts = d.split(/[\\/]/).filter(Boolean);
  return parts.length > 3 ? `…/${parts.slice(-3).join("/")}` : d;
};

/**
 * ZIP önizleme (A06): arşivin içindekiler listesi sunucudan aralık istekleriyle okunur, arşiv
 * inmez. Seçilen dosyalar indirilip açılır ve her biri arşivdeki CRC-32 ile doğrulanır.
 */
export function ZipDialog({ url, name, onClose }: { url: string; name?: string; onClose: () => void }) {
  const [phase, setPhase] = useState<Phase>({ kind: "loading" });
  const [listing, setListing] = useState<ZipListing | null>(null);
  const [picked, setPicked] = useState<Set<number>>(new Set());
  const [query, setQuery] = useState("");
  const [dir, setDir] = useState<string | null>(null);
  const [got, setGot] = useState<Map<number, number>>(new Map());
  const [error, setError] = useState<string | null>(null);
  const alive = useRef(true);
  const searchId = useId();

  useEffect(() => {
    alive.current = true;
    engine.defaultDir().then((d) => alive.current && setDir((x) => x ?? d));
    engine
      .zipList(url)
      .then((l) => {
        if (!alive.current) return;
        setListing(l);
        setPhase({ kind: "ready" });
      })
      .catch((e) => alive.current && setPhase({ kind: "error", text: errorText(e) }));
    return () => {
      alive.current = false;
    };
  }, [url]);

  const files = useMemo(() => listing?.entries.filter((e) => !e.dir) ?? [], [listing]);
  const shown = useMemo(() => {
    const q = query.trim().toLocaleLowerCase(locale());
    const hit = q ? files.filter((e) => e.path.toLocaleLowerCase(locale()).includes(q)) : files;
    return { rows: hit.slice(0, SHOWN), total: hit.length };
  }, [files, query]);
  const choosable = shown.rows.filter((e) => e.supported);
  const allOn = choosable.length > 0 && choosable.every((e) => picked.has(e.index));
  const chosen = files.filter((e) => picked.has(e.index));
  const sum = (k: "size" | "compressed") => chosen.reduce((a, e) => a + e[k], 0);
  const busy = phase.kind === "working";
  const doneIdx = phase.kind === "done" ? new Set(phase.files.map((f) => f.index)) : null;

  function toggle(e: ZipEntry) {
    if (!e.supported || busy) return;
    setPicked((s) => {
      const n = new Set(s);
      if (n.has(e.index)) n.delete(e.index);
      else n.add(e.index);
      return n;
    });
  }

  async function extract() {
    if (!chosen.length) return;
    setError(null);
    setGot(new Map());
    setPhase({ kind: "working" });
    try {
      const out = await engine.zipExtract(url, chosen.map((e) => e.index), dir, (index, bytes) => {
        if (alive.current) setGot((m) => new Map(m).set(index, bytes));
      });
      if (alive.current) setPhase({ kind: "done", files: out });
    } catch (e) {
      if (!alive.current) return;
      const text = errorText(e);
      setError(text === "duraklatıldı" ? t("Vazgeçildi. Yarımdaki dosya silindi; bitenler klasörde.", "Canceled. The partial file was deleted; finished files are in the folder.") : text);
      setPhase({ kind: "ready" });
    }
  }

  function close() {
    if (busy) engine.cancelZip();
    onClose();
  }

  const title = name ?? (listing ? baseName(new URL(listing.url).pathname) : t("Arşiv", "Archive"));

  return (
    <Dialog title={t("Arşivin içine bak", "Peek inside archive")} onClose={close} className="max-w-2xl">
      <header className="-mt-1 mb-4 flex items-center gap-3">
        <span className="grid size-10 shrink-0 place-items-center rounded-xl bg-primary/10 text-primary">
          <FileArchive className="size-5" aria-hidden />
        </span>
        <div className="min-w-0">
          <p className="truncate text-13 font-semibold" title={title}>{decodeURIComponent(title)}</p>
          <p className="text-xs text-muted-foreground">
            {listing ? t(`${files.length} dosya · arşiv ${formatBytes(listing.size)} · yalnızca seçtikleriniz iner`, `${files.length} ${plural(files.length, "", "file", "files")} · archive ${formatBytes(listing.size)} · only what you select is downloaded`) : t("İçindekiler okunuyor…", "Reading contents…")}
          </p>
        </div>
      </header>

      {phase.kind === "loading" && (
        <div className="grid gap-2" aria-busy="true" aria-label={t("İçindekiler okunuyor", "Reading contents")}>
          {[0.7, 0.5, 0.8, 0.6].map((w, i) => (
            <span key={i} className="h-8 animate-pulse rounded-lg bg-muted" style={{ width: `${w * 100}%` }} />
          ))}
        </div>
      )}

      {phase.kind === "error" && (
        <div role="alert" className="grid gap-1 rounded-xl bg-destructive/6 p-3 ring-1 ring-destructive/15 ring-inset">
          <p className="text-13 font-semibold">{t("Arşivin içi okunamadı", "Couldn't read the archive")}</p>
          <p className="text-xs leading-relaxed text-muted-foreground">{phase.text}</p>
        </div>
      )}

      {listing && phase.kind !== "loading" && phase.kind !== "error" && (
        <>
          <div className="mb-2 flex items-center gap-2">
            <label className="flex shrink-0 items-center gap-2 px-1 text-xs text-muted-foreground">
              <input type="checkbox" checked={allOn} disabled={busy || !choosable.length} onChange={() => setPicked((s) => {
                const n = new Set(s);
                for (const e of choosable) {
                  if (allOn) n.delete(e.index);
                  else n.add(e.index);
                }
                return n;
              })} />
              {query ? t("Bulunanları seç", "Select matches") : t("Tümünü seç", "Select all")}
            </label>
            {files.length > 8 && (
              <div className="relative ml-auto w-56">
                <label htmlFor={searchId} className="sr-only">{t("Arşivde ara", "Search archive")}</label>
                <Search className="pointer-events-none absolute top-1/2 left-2.5 size-3.5 -translate-y-1/2 text-muted-foreground" aria-hidden />
                <input id={searchId} className={cn(field, "h-8 pl-8 text-xs")} placeholder={t("Arşivde ara", "Search archive")} value={query} spellCheck={false} onChange={(e) => setQuery(e.target.value)} />
              </div>
            )}
          </div>

          <ul className="max-h-[min(40vh,22rem)] overflow-y-auto rounded-xl border border-border" aria-label={t("Arşivdeki dosyalar", "Files in archive")}>
            {shown.rows.map((e) => {
              const on = picked.has(e.index);
              const part = got.get(e.index);
              const ok = doneIdx?.has(e.index);
              const folder = folderOf(e.path);
              return (
                <li key={e.index} className="border-b border-border/60 last:border-b-0">
                  <label className={cn("relative flex items-center gap-3 px-3 py-2 transition-colors", e.supported && !busy ? "cursor-pointer hover:bg-muted/50" : "", !e.supported && "opacity-55", on && "bg-primary/4")}>
                    <input type="checkbox" checked={on} disabled={!e.supported || busy} onChange={() => toggle(e)} aria-describedby={`zip-${e.index}`} />
                    <span className="min-w-0 flex-1">
                      <span className="block truncate text-13" title={e.path}>{baseName(e.path)}</span>
                      {folder && <span className="block truncate text-11 text-muted-foreground">{folder}</span>}
                    </span>
                    <span id={`zip-${e.index}`} className="flex shrink-0 items-center gap-2 text-xs text-muted-foreground tabular-nums">
                      {e.encrypted ? (
                        <span className="flex items-center gap-1"><Lock className="size-3" aria-hidden /> {t("şifreli", "encrypted")}</span>
                      ) : !e.supported ? (
                        t("açılamıyor", "can't be opened")
                      ) : null}
                      {formatBytes(e.size)}
                      {ok && <Check className="size-3.5 text-success" aria-label={t("açıldı", "extracted")} />}
                    </span>
                    {busy && on && part !== undefined && (
                      <motion.span
                        className="absolute bottom-0 left-0 h-0.5 bg-primary"
                        initial={false}
                        animate={{ width: `${e.compressed ? Math.min(100, (part / e.compressed) * 100) : 100}%` }}
                        transition={{ ease: "easeOut", duration: 0.2 }}
                        aria-hidden
                      />
                    )}
                  </label>
                </li>
              );
            })}
            {!shown.rows.length && <li className="px-3 py-6 text-center text-xs text-muted-foreground">{query ? t("Aramaya uyan dosya yok", "No files match the search") : t("Arşiv boş", "Archive is empty")}</li>}
          </ul>
          {shown.total > shown.rows.length && (
            <p className="mt-1.5 text-11 text-muted-foreground">{t(`İlk ${SHOWN} dosya gösteriliyor (${shown.total} dosyadan); aramayla daraltın.`, `Showing the first ${SHOWN} files (of ${shown.total}); narrow it with search.`)}</p>
          )}

          <div className="mt-4 flex items-center gap-3">
            <button
              type="button"
              className="flex min-w-0 flex-1 items-center gap-1.5 rounded-lg px-2 py-1 text-xs text-muted-foreground transition-colors hover:bg-muted hover:text-foreground disabled:pointer-events-none"
              disabled={busy}
              onClick={async () => {
                const d = await engine.pickFolder(dir);
                if (d) setDir(d);
              }}
              title={dir ? `${dir}\n${t("Açılacak klasörü değiştir", "Change extraction folder")}` : t("Açılacak klasörü değiştir", "Change extraction folder")}
            >
              <FolderOpen className="size-3.5 shrink-0" aria-hidden />
              <span className="truncate">{dir ? shortDir(dir) : "…"}</span>
            </button>
            <span className="shrink-0 text-xs text-muted-foreground tabular-nums" aria-live="polite">
              {chosen.length ? t(`${chosen.length} dosya · ${formatBytes(sum("size"))} · ${formatBytes(sum("compressed"))} inecek`, `${chosen.length} ${plural(chosen.length, "", "file", "files")} · ${formatBytes(sum("size"))} · ${formatBytes(sum("compressed"))} to download`) : t("Dosya seçin", "Select files")}
            </span>
            {busy ? (
              <Button variant="secondary" onClick={() => engine.cancelZip()}>
                <Loader2 className="animate-spin" aria-hidden /> {t("Vazgeç", "Cancel")}
              </Button>
            ) : (
              <Button onClick={extract} disabled={!chosen.length}>
                <FileArchive aria-hidden /> {t("İndir ve aç", "Download and extract")}
              </Button>
            )}
          </div>

          <AnimatePresence initial={false}>
            {(phase.kind === "done" || error) && (
              <motion.div initial={{ opacity: 0, height: 0 }} animate={{ opacity: 1, height: "auto" }} exit={{ opacity: 0, height: 0 }} className="overflow-hidden">
                {phase.kind === "done" ? (
                  <div role="status" className="mt-3 flex items-center gap-3 rounded-xl bg-success/8 p-3 ring-1 ring-success/20 ring-inset">
                    <ShieldCheck className="size-4 shrink-0 text-success" aria-hidden />
                    <p className="min-w-0 flex-1 text-xs leading-relaxed">
                      <span className="font-semibold">{t(`${phase.files.length} dosya açıldı.`, `${phase.files.length} ${plural(phase.files.length, "", "file", "files")} extracted.`)}</span> {t("Her biri arşivdeki CRC-32 ile doğrulandı.", "Each was verified against the CRC-32 in the archive.")}
                    </p>
                    {phase.files[0] && (
                      <Button size="sm" variant="secondary" onClick={() => engine.reveal(phase.files[0].path)}>
                        <FolderOpen aria-hidden /> {t("Klasörde göster", "Show in folder")}
                      </Button>
                    )}
                  </div>
                ) : (
                  <p role="alert" className="mt-3 text-xs text-destructive">{error}</p>
                )}
              </motion.div>
            )}
          </AnimatePresence>
        </>
      )}

      <p className="mt-4 border-t border-border pt-3 text-11 leading-relaxed text-muted-foreground">
        {t("Arşivin tamamı indirilmez: sunucudan yalnızca içindekiler listesi ve seçilen dosyaların baytları istenir. Arşivdeki klasör yapısı korunmaz; dosyalar seçilen klasöre kendi adlarıyla yazılır.", "The whole archive isn't downloaded: only the contents list and the bytes of the selected files are requested from the server. The archive's folder structure isn't preserved; files are written to the chosen folder under their own names.")}
      </p>
    </Dialog>
  );
}
