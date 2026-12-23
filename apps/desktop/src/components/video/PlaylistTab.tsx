import { useEffect, useRef, useState } from "react";
import { Download, ListVideo, Loader2 } from "lucide-react";
import { Button } from "@/components/ui/button";
import { field } from "@/components/ui/dialog";
import { engine, type PlaylistEntry, type ToolStatus, type VideoPreferences } from "@/lib/engine";
import { t } from "@/lib/i18n";
import { cn } from "@/lib/utils";
import { FolderRow, formatDuration, ProblemCard, problemOf, small, type Problem } from "./parts";

/** Oynatma listesi ya da kanal: seçilen videolar ana listeye, sıraya eklenir. */
export function PlaylistTab({ initialUrl, dir, onDir, prefs, tools, queueId, onAdded }: { initialUrl?: string; dir: string; onDir: (d: string) => void; prefs: VideoPreferences; tools: ToolStatus[]; queueId: number | null; onAdded: (text: string) => void }) {
  const ready = tools.some((x) => x.kind === "yt_dlp" && x.path);
  const ffmpeg = tools.some((x) => x.kind === "ffmpeg" && x.path);
  const [url, setUrl] = useState(initialUrl ?? "");
  const [title, setTitle] = useState("");
  const [total, setTotal] = useState<number | null>(null);
  const [more, setMore] = useState(false);
  const [entries, setEntries] = useState<PlaylistEntry[]>([]);
  const [picked, setPicked] = useState<Set<string>>(new Set());
  const [quality, setQuality] = useState(prefs.quality ?? "1080");
  const [loading, setLoading] = useState(false);
  const [adding, setAdding] = useState(false);
  const [problem, setProblem] = useState<Problem | null>(null);
  const turn = useRef(0);

  const load = async (reset: boolean) => {
    const u = url.trim();
    if (!u) return;
    const mine = ++turn.current;
    setLoading(true);
    setProblem(null);
    if (reset) setEntries([]);
    try {
      const page = await engine.videoProbePlaylist(u, reset ? 1 : entries.length + 1, 50);
      if (turn.current !== mine) return;
      setTitle(page.title);
      setTotal(page.total_count);
      setMore(page.has_more);
      setEntries((cur) => (reset ? page.entries : [...cur, ...page.entries]));
      setPicked((cur) => new Set([...(reset ? [] : cur), ...page.entries.map((e) => e.url)]));
    } catch (e) {
      if (turn.current === mine) setProblem(problemOf(e));
    } finally {
      if (turn.current === mine) setLoading(false);
    }
  };
  const stop = () => {
    turn.current++;
    setLoading(false);
    void engine.videoProbeCancel();
  };
  const auto = useRef(false);
  useEffect(() => {
    if (!ready || auto.current || !url.trim()) return;
    auto.current = true;
    void load(true);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [ready]);
  useEffect(
    () => () => {
      turn.current++;
      void engine.videoProbeCancel();
    },
    [],
  );

  async function addAll() {
    const chosen = entries.filter((e) => picked.has(e.url));
    setAdding(true);
    setProblem(null);
    let ok = 0;
    // Hepsi birden başlarsa site engeller: sıraya girer, kuyruk sınırıyla iner.
    const queue = queueId ?? 1;
    for (const e of chosen) {
      try {
        await engine.videoAdd(
          {
            url: e.url,
            dir: dir || null,
            max_height: quality !== "best" && quality !== "audio" ? Number(quality) : null,
            audio_only: quality === "audio" ? (ffmpeg ? "mp3_vbr" : "original") : null,
            embed_thumbnail: true,
            cookie_browser: prefs.cookie_browser,
            cookie_profile: prefs.cookie_profile,
          },
          e.title,
          queue,
        );
        ok++;
      } catch (err) {
        setProblem(problemOf(err));
      }
    }
    if (ok > 0 && queueId === null) await engine.startQueue(queue).catch((e) => setProblem(problemOf(e)));
    setAdding(false);
    if (ok === chosen.length) onAdded(t(`${ok} video sıraya eklendi`, `${ok} ${ok === 1 ? "video" : "videos"} added to the queue`));
  }

  const link = "rounded text-xs text-muted-foreground outline-none hover:text-foreground focus-visible:ring-2 focus-visible:ring-ring";
  return (
    <div className="grid gap-4">
      <form
        className="flex gap-2"
        onSubmit={(e) => {
          e.preventDefault();
          void load(true);
        }}
      >
        <input type="url" aria-label={t("Liste adresi", "Playlist address")} value={url} disabled={!ready} onChange={(e) => setUrl(e.target.value)} placeholder={t("Oynatma listesi ya da kanal adresi", "Playlist or channel address")} spellCheck={false} className={cn(field, "flex-1")} />
        {loading ? (
          <Button type="button" variant="secondary" onClick={stop}>{t("Vazgeç", "Cancel")}</Button>
        ) : (
          <Button type="submit" variant={entries.length ? "secondary" : "default"} disabled={!ready || !url.trim()}><ListVideo aria-hidden /> {t("Listele", "List")}</Button>
        )}
      </form>
      {problem && <ProblemCard p={problem} />}
      {loading && entries.length === 0 && (
        <p role="status" className="flex items-center gap-1.5 text-xs text-muted-foreground"><Loader2 className="size-3.5 animate-spin" aria-hidden /> {t("Videolar listeleniyor…", "Listing videos…")}</p>
      )}
      {entries.length > 0 && (
        <>
          <div className="flex items-baseline gap-3">
            <h3 className="min-w-0 truncate text-sm font-semibold">{title}</h3>
            <span className="shrink-0 text-xs text-muted-foreground tabular-nums">{t(`${picked.size} / ${total ?? entries.length} seçili`, `${picked.size} / ${total ?? entries.length} selected`)}</span>
            <span className="ml-auto flex shrink-0 gap-3">
              <button type="button" className={link} onClick={() => setPicked(new Set(entries.map((e) => e.url)))}>{t("Tümünü seç", "Select all")}</button>
              <button type="button" className={link} onClick={() => setPicked(new Set())}>{t("Hiçbiri", "None")}</button>
            </span>
          </div>
          <div className="max-h-72 overflow-y-auto rounded-lg ring-1 ring-border ring-inset">
            {entries.map((e) => (
              <label key={`${e.index}-${e.url}`} className="flex cursor-pointer items-center gap-2.5 px-3 py-1.5 text-xs hover:bg-accent">
                <input
                  type="checkbox"
                  className="accent-primary"
                  checked={picked.has(e.url)}
                  onChange={(ev) =>
                    setPicked((cur) => {
                      const next = new Set(cur);
                      if (ev.target.checked) next.add(e.url);
                      else next.delete(e.url);
                      return next;
                    })
                  }
                />
                <span className="w-6 text-right text-muted-foreground tabular-nums">{e.index}</span>
                <span className="min-w-0 flex-1 truncate">{e.title}</span>
                <span className="text-muted-foreground tabular-nums">{formatDuration(e.duration_secs)}</span>
              </label>
            ))}
            {more && (
              <button type="button" disabled={loading} onClick={() => void load(false)} className="flex w-full items-center justify-center gap-1.5 py-2 text-xs font-medium text-primary outline-none hover:bg-accent focus-visible:ring-2 focus-visible:ring-ring focus-visible:ring-inset disabled:opacity-60">
                {loading && <Loader2 className="size-3.5 animate-spin" aria-hidden />} {t("50 video daha göster", "Show 50 more")}
              </button>
            )}
          </div>
          <label className="grid grid-cols-[7rem_1fr] items-center gap-2 text-xs">
            <span className="text-muted-foreground">{t("Kalite", "Quality")}</span>
            <select value={quality} onChange={(e) => setQuality(e.target.value)} className={small}>
              <option value="best">{t("En iyi", "Best")}</option>
              {[2160, 1440, 1080, 720, 480, 360].map((h) => (
                <option key={h} value={h}>{t(`En çok ${h}p`, `Up to ${h}p`)}</option>
              ))}
              <option value="audio">{ffmpeg ? t("Yalnızca ses (MP3)", "Audio only (MP3)") : t("Yalnızca ses", "Audio only")}</option>
            </select>
          </label>
          <FolderRow dir={dir} onDir={onDir} />
          <div data-dialog-footer className="flex justify-end pt-3">
            <Button disabled={adding || picked.size === 0} onClick={() => void addAll()}>
              {adding ? <Loader2 className="animate-spin" aria-hidden /> : <Download aria-hidden />} {t(`${picked.size} videoyu indir`, `Download ${picked.size} ${picked.size === 1 ? "video" : "videos"}`)}
            </Button>
          </div>
        </>
      )}
    </div>
  );
}
