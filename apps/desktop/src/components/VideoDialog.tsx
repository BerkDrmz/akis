import { useCallback, useEffect, useState } from "react";
import { Film, Images, ListVideo, Loader2, Radio, Square, Wrench } from "lucide-react";
import { Button } from "@/components/ui/button";
import { Dialog } from "@/components/ui/dialog";
import { GalleryTab } from "@/components/GalleryTab";
import { PlaylistTab } from "@/components/video/PlaylistTab";
import { missingTools, SetupCard } from "@/components/video/SetupCard";
import { useInstalls } from "@/components/video/useInstalls";
import { ToolsTab } from "@/components/video/ToolsTab";
import { VideoTab } from "@/components/video/VideoTab";
import { engine, errorText, type ActiveLiveRecording, type GallerySpec, type ToolStatus, type VideoPreferences } from "@/lib/engine";
import { t } from "@/lib/i18n";
import { cn } from "@/lib/utils";

export type MediaDialogTab = "video" | "playlist" | "gallery" | "tools";

/**
 * Video penceresi (I01–I14): video, oynatma listesi, galeri ve yardımcı araçlar. İndirmeler ana
 * listeye eklenir; ilerleme, duraklatma ve hata orada görünür.
 */
export function VideoDialog({
  initialUrl,
  initialTab,
  queueId = null,
  gallery,
  toolsOnly,
  onAdded,
  onClose,
}: {
  initialUrl?: string;
  initialTab?: MediaDialogTab;
  /** Üst çubukta "Sonra" seçiliyse o kuyruk. */
  queueId?: number | null;
  /** Listedeki galerinin seçimleri değiştiriliyor. */
  gallery?: GallerySpec;
  /** Ayarlar sayfası: yalnızca araçlar. */
  toolsOnly?: boolean;
  /** `id`: eklenen tek kayıt; listede seçilir. */
  onAdded?: (text: string, id?: number) => void;
  onClose: () => void;
}) {
  const [tab, setTab] = useState<MediaDialogTab>(initialTab ?? "video");
  const [dir, setDir] = useState("");
  const [prefs, setPrefs] = useState<VideoPreferences | null>(null);
  const [tools, setTools] = useState<ToolStatus[] | null>(null);
  const [live, setLive] = useState<ActiveLiveRecording[]>([]);
  const [notice, setNotice] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);

  const reloadTools = useCallback(() => {
    engine.toolsPresent().then(setTools, (e) => setError(errorText(e)));
  }, []);

  useEffect(() => {
    if (toolsOnly) return;
    const fail = (e: unknown) => setError(errorText(e));
    engine.defaultDir().then(setDir, fail);
    engine.videoPrefs().then(setPrefs, fail);
    engine.videoLiveList().then(setLive, fail);
    reloadTools();
    const off = engine.onLiveFinished((ev) => {
      setLive((cur) => cur.filter((x) => x.id !== ev.id));
      if (ev.error) setError(`${ev.title}: ${ev.error}`);
      else if (ev.outcome) setNotice(t(`Kayıt hazır: ${ev.outcome.path}`, `Recording ready: ${ev.outcome.path}`));
    });
    return () => void off.then((f) => f());
  }, [toolsOnly, reloadTools]);

  const savePrefs = useCallback((patch: Partial<VideoPreferences>) => {
    setPrefs((cur) => {
      if (!cur) return cur;
      const next = { ...cur, ...patch };
      engine.setVideoPrefs(next).catch((e) => setError(errorText(e)));
      return next;
    });
  }, []);

  const installs = useInstalls(reloadTools);

  if (toolsOnly)
    return (
      <Dialog title={t("Video araçları", "Video tools")} onClose={onClose} className="max-w-2xl">
        <ToolsTab installs={installs} onChanged={() => {}} />
      </Dialog>
    );

  const added = (text: string, id?: number) => (onAdded ? onAdded(text, id) : setNotice(text));
  const need = tab === "gallery" ? "gallery" : "video";
  const setup = tools && tab !== "tools" && missingTools(tools, need).length > 0;
  const shared = tools && prefs ? { initialUrl, dir, onDir: setDir, prefs, tools, queueId, onAdded: added } : null;
  return (
    <Dialog title={tab === "gallery" ? t("Galeri indir", "Download gallery") : t("Video indir", "Download video")} onClose={onClose} className="max-w-2xl">
      <div className="grid gap-4">
        <div role="tablist" aria-label={t("Bölümler", "Sections")} className="flex gap-1 rounded-lg bg-muted p-1 text-xs">
          {(
            [
              ["video", t("Video", "Video"), Film],
              ["playlist", t("Oynatma listesi", "Playlist"), ListVideo],
              ["gallery", t("Resim galerisi", "Image gallery"), Images],
              ["tools", t("Araçlar", "Tools"), Wrench],
            ] as const
          ).map(([id, label, Icon]) => (
            <button
              key={id}
              type="button"
              role="tab"
              aria-selected={tab === id}
              tabIndex={tab === id ? 0 : -1}
              onClick={() => (setTab(id), setNotice(null), setError(null))}
              className={cn(
                "flex flex-1 items-center justify-center gap-1.5 rounded-md px-3 py-1.5 font-medium transition-colors outline-none focus-visible:ring-2 focus-visible:ring-ring",
                tab === id ? "bg-background text-foreground shadow-sm" : "text-muted-foreground hover:text-foreground",
              )}
            >
              <Icon className="size-3.5" aria-hidden /> {label}
            </button>
          ))}
        </div>

        {error && <p role="alert" className="rounded-lg bg-destructive/8 px-3 py-2 text-xs text-destructive">{error}</p>}
        {notice && <p role="status" className="rounded-lg bg-success/10 px-3 py-2 text-xs break-words">{notice}</p>}

        {live.map((x) => (
          <div key={x.id} className="flex items-center gap-2.5 rounded-lg bg-rose-500/8 px-3 py-2 text-xs ring-1 ring-rose-500/20 ring-inset">
            <Radio className="size-4 shrink-0 animate-pulse text-rose-600 dark:text-rose-400" aria-hidden />
            <span className="min-w-0 flex-1 truncate">{t("Kaydediliyor: ", "Recording: ")}<span className="font-medium">{x.title}</span></span>
            <Button size="sm" variant="secondary" onClick={() => void engine.videoLiveStop(x.id).then(() => setNotice(t("Kayıt durduruluyor…", "Stopping the recording…")), (e) => setError(errorText(e)))}>
              <Square aria-hidden /> {t("Durdur ve kaydet", "Stop and save")}
            </Button>
          </div>
        ))}

        {setup && <SetupCard key={need} what={need} tools={tools} installs={installs} onDone={reloadTools} />}
        {!shared && tab !== "tools" && !error && (
          <p role="status" className="flex items-center gap-1.5 text-xs text-muted-foreground"><Loader2 className="size-3.5 animate-spin" aria-hidden /> {t("Hazırlanıyor…", "Getting ready…")}</p>
        )}
        {shared && tab === "video" && <VideoTab {...shared} savePrefs={savePrefs} onNotice={setNotice} onLive={(r) => setLive((cur) => [...cur, r])} onTools={() => setTab("tools")} />}
        {shared && tab === "playlist" && <PlaylistTab {...shared} />}
        {shared && tab === "gallery" && <GalleryTab {...shared} existing={gallery} savePrefs={savePrefs} />}
        {tab === "tools" && <ToolsTab installs={installs} onChanged={reloadTools} />}
      </div>
    </Dialog>
  );
}
