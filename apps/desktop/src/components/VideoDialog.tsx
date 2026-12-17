import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import {
  AlertTriangle,
  Download,
  Film,
  FolderOpen,
  Images,
  ListVideo,
  Loader2,
  Music,
  Radio,
  RefreshCw,
  RotateCcw,
  Scissors,
  ShieldAlert,
  Square,
  Subtitles,
  Wrench,
} from "lucide-react";
import { Button } from "@/components/ui/button";
import { Dialog, field } from "@/components/ui/dialog";
import { GalleryTab } from "@/components/GalleryTab";
import {
  engine,
  errorText,
  type ActiveLiveRecording,
  type AudioOutputFormat,
  type ClipMode,
  type PlaylistEntry,
  type ToolKind,
  type ToolsConfig,
  type ToolStatus,
  type VideoInfo,
  type VideoPreferences,
} from "@/lib/engine";
import { t } from "@/lib/i18n";
import { cn, formatBytes } from "@/lib/utils";

export type MediaDialogTab = "video" | "playlist" | "gallery" | "tools";

const COOKIE_BROWSERS = ["", "firefox", "chrome", "edge", "brave", "opera", "vivaldi", "chromium", "safari"] as const;

const AUDIO_FORMATS: { value: AudioOutputFormat; labelTr: string; labelEn: string }[] = [
  { value: "original", labelTr: "Özgün akış (kayıpsız kopya)", labelEn: "Original stream (remux)" },
  { value: "mp3_vbr", labelTr: "MP3 VBR (en yüksek kalite)", labelEn: "MP3 VBR (highest quality)" },
  { value: "mp3_320", labelTr: "MP3 320 kbps", labelEn: "MP3 320 kbps" },
  { value: "mp3_256", labelTr: "MP3 256 kbps", labelEn: "MP3 256 kbps" },
  { value: "mp3_192", labelTr: "MP3 192 kbps", labelEn: "MP3 192 kbps" },
  { value: "mp3_128", labelTr: "MP3 128 kbps", labelEn: "MP3 128 kbps" },
  { value: "opus_copy", labelTr: "Opus (kopya)", labelEn: "Opus (copy)" },
  { value: "flac", labelTr: "FLAC (kayıpsız)", labelEn: "FLAC (lossless)" },
];

function formatDuration(secs: number | null | undefined): string {
  if (secs == null || !Number.isFinite(secs) || secs < 0) return "";
  const total = Math.floor(secs);
  const h = Math.floor(total / 3600);
  const m = Math.floor((total % 3600) / 60);
  const s = total % 60;
  return h > 0
    ? `${h}:${String(m).padStart(2, "0")}:${String(s).padStart(2, "0")}`
    : `${m}:${String(s).padStart(2, "0")}`;
}

function parseTimeSec(raw: string): number | null {
  const s = raw.trim();
  if (!s) return null;
  if (/^\d+(\.\d+)?$/.test(s)) return Number(s);
  const parts = s.split(":").map((p) => Number(p));
  if (parts.some((n) => !Number.isFinite(n) || n < 0)) return null;
  if (parts.length === 2) return parts[0] * 60 + parts[1];
  if (parts.length === 3) return parts[0] * 3600 + parts[1] * 60 + parts[2];
  return null;
}

/**
 * Video, ses, altyazı, bölüm, kesim, oynatma listesi, canlı yayın ve yardımcı araçlar (I01–I14).
 */
export function VideoDialog({
  initialUrl,
  initialTab,
  onClose,
}: {
  initialUrl?: string;
  initialTab?: MediaDialogTab;
  onClose: () => void;
}) {
  const [tab, setTab] = useState<MediaDialogTab>(initialTab ?? "video");
  const [url, setUrl] = useState(initialUrl ?? "");
  const [dir, setDir] = useState<string>("");
  const [prefs, setPrefs] = useState<VideoPreferences | null>(null);
  const [tools, setTools] = useState<ToolStatus[]>([]);
  const [toolsCfg, setToolsCfg] = useState<ToolsConfig | null>(null);
  const [updatingTool, setUpdatingTool] = useState<ToolKind | null>(null);

  // Video çözümleme ve indirme durumu
  const [probing, setProbing] = useState(false);
  const [info, setInfo] = useState<VideoInfo | null>(null);
  const [audioOnly, setAudioOnly] = useState(false);
  const [audioFmt, setAudioFmt] = useState<AudioOutputFormat>("mp3_vbr");
  const [compatibleH264, setCompatibleH264] = useState(false);
  const [selectedFormatId, setSelectedFormatId] = useState<string>("");
  const [audioLang, setAudioLang] = useState<string>("");
  const [embedThumb, setEmbedThumb] = useState(true);
  const [subLangs, setSubLangs] = useState<string[]>([]);
  const [embedSubs, setEmbedSubs] = useState(false);
  const [embedChapters, setEmbedChapters] = useState(true);
  const [splitChapters, setSplitChapters] = useState(false);
  const [clipStart, setClipStart] = useState("");
  const [clipEnd, setClipEnd] = useState("");
  const [clipMode, setClipMode] = useState<ClipMode>("fast_keyframe");
  const [cookieBrowser, setCookieBrowser] = useState("");
  const [cookieProfile, setCookieProfile] = useState("");
  const [downloading, setDownloading] = useState(false);

  // Canlı yayın kayıtları (I10)
  const [liveList, setLiveList] = useState<ActiveLiveRecording[]>([]);

  // Oynatma listesi / kanal (I08)
  const [plUrl, setPlUrl] = useState(initialUrl ?? "");
  const [plTitle, setPlTitle] = useState("");
  const [plTotal, setPlTotal] = useState<number | null>(null);
  const [plHasMore, setPlHasMore] = useState(false);
  const [plEntries, setPlEntries] = useState<PlaylistEntry[]>([]);
  const [plSelected, setPlSelected] = useState<Set<string>>(new Set());
  const [plLoading, setPlLoading] = useState(false);
  const plStopRef = useRef(false);

  const [notice, setNotice] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);

  const loadMeta = useCallback(async () => {
    try {
      const [d, p, ts, tc, lv] = await Promise.all([
        engine.defaultDir(),
        engine.videoPrefs(),
        engine.toolsInspect(),
        engine.toolsConfig(),
        engine.videoLiveList(),
      ]);
      setDir(d);
      setPrefs(p);
      setCompatibleH264(p.prefer_compatible_h264);
      setAudioLang(p.default_audio_lang ?? "");
      setCookieBrowser(p.cookie_browser ?? "");
      setCookieProfile(p.cookie_profile ?? "");
      setTools(ts);
      setToolsCfg(tc);
      setLiveList(lv);
    } catch (e) {
      setError(errorText(e));
    }
  }, []);

  useEffect(() => {
    void loadMeta();
    let off: (() => void) | undefined;
    void engine
      .onLiveFinished((ev) => {
        setLiveList((cur) => cur.filter((x) => x.id !== ev.id));
        if (ev.error) {
          setError(`${ev.title}: ${ev.error}`);
        } else if (ev.outcome) {
          setNotice(
            ev.outcome.kept_ts_fallback
              ? t(
                  `Canlı kayıt .ts olarak korundu (${ev.outcome.segments_recorded} parça): ${ev.outcome.path}`,
                  `Live recording kept as .ts (${ev.outcome.segments_recorded} segments): ${ev.outcome.path}`,
                )
              : t(
                  `Canlı kayıt MP4 olarak kaydedildi: ${ev.outcome.path}`,
                  `Live recording saved as MP4: ${ev.outcome.path}`,
                ),
          );
        }
      })
      .then((u) => {
        off = u;
      });
    return () => off?.();
  }, [loadMeta]);

  const probe = useCallback(
    async (targetUrl?: string) => {
      const u = (targetUrl ?? url).trim();
      if (!u) return;
      setProbing(true);
      setError(null);
      setNotice(null);
      setInfo(null);
      try {
        const res = await engine.videoProbe(u, cookieBrowser || null, cookieProfile || null);
        setInfo(res);
        setSubLangs([]);
        const prefFmt = compatibleH264
          ? res.formats.find((f) => f.compatible_h264_aac)
          : res.formats.find((f) => !f.audio_only);
        setSelectedFormatId(prefFmt?.format_id ?? "");
        if (res.audio_languages.length > 0 && prefs?.default_audio_lang) {
          if (res.audio_languages.includes(prefs.default_audio_lang)) {
            setAudioLang(prefs.default_audio_lang);
          }
        }
      } catch (e) {
        setError(errorText(e));
      } finally {
        setProbing(false);
      }
    },
    [url, cookieBrowser, cookieProfile, compatibleH264, prefs?.default_audio_lang],
  );

  // İlk bağlantıyla açıldıysa otomatik çözümle (galeri veya m3u8 değilse).
  const autoProbedRef = useRef(false);
  useEffect(() => {
    if (initialUrl && initialTab !== "gallery" && !autoProbedRef.current && prefs) {
      autoProbedRef.current = true;
      if (!initialUrl.toLowerCase().includes(".m3u8")) {
        void probe(initialUrl);
      }
    }
  }, [initialUrl, initialTab, prefs, probe]);

  const visibleFormats = useMemo(() => {
    if (!info) return [];
    const list = info.formats.filter((f) => (audioOnly ? f.audio_only : !f.audio_only));
    const filtered = !audioOnly && compatibleH264 ? list.filter((f) => f.compatible_h264_aac) : list;
    return filtered.length > 0 ? filtered : list;
  }, [info, audioOnly, compatibleH264]);

  const selectedFmt = useMemo(
    () => visibleFormats.find((f) => f.format_id === selectedFormatId) ?? visibleFormats[0] ?? null,
    [visibleFormats, selectedFormatId],
  );

  const clipEstimateBytes = useMemo(() => {
    const s = parseTimeSec(clipStart);
    const e = parseTimeSec(clipEnd);
    if (s == null || e == null || e <= s || !info?.duration_secs || !selectedFmt?.filesize) return null;
    const ratio = Math.min(1, Math.max(0, (e - s) / info.duration_secs));
    return Math.round(selectedFmt.filesize * ratio);
  }, [clipStart, clipEnd, info?.duration_secs, selectedFmt?.filesize]);

  const startDownload = async () => {
    const u = url.trim();
    if (!u) return;
    if (info?.drm_protected) {
      setError(t("Bu içerik DRM ile korumalı; Akış korumalı içerikleri indirmez.", "This content is DRM-protected; Akış does not download DRM content."));
      return;
    }
    setDownloading(true);
    setError(null);
    setNotice(null);
    try {
      // Doğrudan HLS (.m3u8) akışıysa Akış'ın kendi paralel motoruyla indir (I09).
      if (u.toLowerCase().includes(".m3u8") && !info) {
        const res = await engine.videoDownloadHls(u, null, dir || null, 4);
        setNotice(
          t(
            `HLS akışı indirildi (${res.segments_downloaded}/${res.segments_total} parça, ${formatBytes(res.bytes_written)}): ${res.path}`,
            `HLS stream downloaded (${res.segments_downloaded}/${res.segments_total} segments, ${formatBytes(res.bytes_written)}): ${res.path}`,
          ) +
            (res.audio_path ? ` · ${t("Ses", "Audio")}: ${res.audio_path}` : "") +
            (res.notes?.length ? ` · ${res.notes.join(" · ")}` : ""),
        );
        return;
      }
      const s = parseTimeSec(clipStart);
      const e = parseTimeSec(clipEnd);
      const outPath = await engine.videoDownload({
        url: u,
        dir: dir || null,
        format_id: audioOnly ? null : selectedFmt?.format_id ?? null,
        audio_only: audioOnly ? audioFmt : null,
        audio_lang: audioLang || null,
        embed_thumbnail: embedThumb,
        subtitle_langs: subLangs,
        embed_subtitles: embedSubs,
        embed_chapters: embedChapters,
        split_chapters: splitChapters,
        clip_start_secs: s,
        clip_end_secs: e,
        clip_mode: s != null && e != null ? clipMode : null,
        cookie_browser: cookieBrowser || null,
        cookie_profile: cookieProfile || null,
      });
      setNotice(t(`İndirme tamamlandı: ${outPath}`, `Download complete: ${outPath}`));
    } catch (err) {
      setError(errorText(err));
    } finally {
      setDownloading(false);
    }
  };

  const startLive = async () => {
    const u = (info?.formats.find((f) => f.protocol.includes("m3u8"))?.direct_url ?? url).trim();
    if (!u) return;
    setError(null);
    try {
      const rec = await engine.videoLiveStart(u, info?.title ?? null, dir || null);
      setLiveList((cur) => [...cur, rec]);
      setNotice(t(`Canlı yayın kaydı başlatıldı: ${rec.title}`, `Live recording started: ${rec.title}`));
    } catch (e) {
      setError(errorText(e));
    }
  };

  const stopLive = async (id: number) => {
    try {
      await engine.videoLiveStop(id);
      setNotice(t("Kayıt durduruluyor ve MP4'e paketleniyor…", "Stopping recording and muxing to MP4…"));
    } catch (e) {
      setError(errorText(e));
    }
  };

  const loadPlaylistPage = async (reset: boolean) => {
    const u = plUrl.trim();
    if (!u) return;
    plStopRef.current = false;
    setPlLoading(true);
    setError(null);
    const startIdx = reset ? 1 : plEntries.length + 1;
    try {
      const page = await engine.videoProbePlaylist(u, startIdx, 50);
      if (plStopRef.current) return;
      setPlTitle(page.title);
      setPlTotal(page.total_count);
      setPlHasMore(page.has_more);
      const nextEntries = reset ? page.entries : [...plEntries, ...page.entries];
      setPlEntries(nextEntries);
      if (reset) {
        setPlSelected(new Set(page.entries.map((e) => e.url)));
      }
    } catch (e) {
      setError(errorText(e));
    } finally {
      setPlLoading(false);
    }
  };

  const downloadPlaylistSelected = async () => {
    const chosen = plEntries.filter((e) => plSelected.has(e.url));
    if (chosen.length === 0) return;
    setDownloading(true);
    setError(null);
    let ok = 0;
    for (const item of chosen) {
      try {
        await engine.videoDownload({
          url: item.url,
          dir: dir || null,
          audio_only: audioOnly ? audioFmt : null,
          audio_lang: audioLang || null,
          embed_thumbnail: embedThumb,
          cookie_browser: cookieBrowser || null,
          cookie_profile: cookieProfile || null,
        });
        ok += 1;
      } catch (e) {
        setError(`${item.title}: ${errorText(e)}`);
      }
    }
    setDownloading(false);
    setNotice(t(`${ok}/${chosen.length} öğe indirildi.`, `Downloaded ${ok}/${chosen.length} items.`));
  };

  const saveToolsCfg = async (next: ToolsConfig) => {
    try {
      const saved = await engine.setToolsConfig(next);
      setToolsCfg(saved);
      setTools(await engine.toolsInspect());
    } catch (e) {
      setError(errorText(e));
    }
  };

  const saveVideoPrefs = async (patch: Partial<VideoPreferences>) => {
    if (!prefs) return;
    try {
      const saved = await engine.setVideoPrefs({ ...prefs, ...patch });
      setPrefs(saved);
    } catch (e) {
      setError(errorText(e));
    }
  };

  const pickToolPath = async (kind: ToolKind) => {
    if (!toolsCfg) return;
    const chosen = await engine.toolsPickBinary(kind);
    if (!chosen) return;
    await saveToolsCfg({
      ...toolsCfg,
      custom_paths: { ...toolsCfg.custom_paths, [kind]: chosen },
    });
  };

  return (
    <Dialog
      title={t("Video, Ses, Galeri ve Yardımcı Araçlar", "Video, Audio, Galleries & Tools")}
      onClose={onClose}
      className="max-w-3xl"
    >
      <div className="grid gap-3 text-xs">
        <div role="tablist" className="flex gap-1 rounded-lg bg-muted p-1">
          {(
            [
              ["video", t("Video / Ses / Canlı", "Video / Audio / Live"), Film],
              ["playlist", t("Oynatma Listesi", "Playlist (50/page)"), ListVideo],
              ["gallery", t("Resim Galerisi", "Galleries"), Images],
              ["tools", t("Yardımcı Araçlar", "Helper Tools"), Wrench],
            ] as const
          ).map(([id, label, Icon]) => (
            <button
              key={id}
              type="button"
              role="tab"
              aria-selected={tab === id}
              onClick={() => setTab(id)}
              className={cn(
                "flex-1 rounded-md px-3 py-1.5 font-medium transition-colors",
                tab === id ? "bg-background text-foreground shadow-sm" : "text-muted-foreground hover:text-foreground",
              )}
            >
              <Icon className="mr-1.5 inline h-3.5 w-3.5" />
              {label}
            </button>
          ))}
        </div>

        {error && (
          <p className="rounded-md border border-destructive/40 bg-destructive/10 px-3 py-2 text-destructive">
            {error}
          </p>
        )}
        {notice && (
          <p className="rounded-md border border-emerald-500/40 bg-emerald-500/10 px-3 py-2 text-emerald-700 dark:text-emerald-300">
            {notice}
          </p>
        )}

        {/* Etkin canlı kayıtlar (I10) */}
        {liveList.length > 0 && (
          <div className="grid gap-1.5 rounded-lg border border-rose-500/40 bg-rose-500/5 p-2.5">
            <div className="flex items-center gap-1.5 font-medium text-rose-600 dark:text-rose-400">
              <Radio className="h-3.5 w-3.5 animate-pulse" />
              {t("Kaydediliyor…", "Recording live…")}
            </div>
            {liveList.map((lv) => (
              <div key={lv.id} className="flex items-center justify-between gap-2">
                <span className="truncate">{lv.title}</span>
                <Button size="sm" variant="destructive" onClick={() => void stopLive(lv.id)}>
                  <Square className="mr-1 h-3 w-3" />
                  {t("Durdur ve kaydet", "Stop and save")}
                </Button>
              </div>
            ))}
          </div>
        )}

        {tab === "video" && (
          <div className="grid gap-3">
            {/* Sadeleştirme: araçlar ilk açılışta sorulmuyor; yt-dlp eksikse burada önerilir. */}
            {tools.some((tl) => tl.kind === "yt_dlp" && !tl.path) && (
              <div role="status" className="flex items-center gap-3 rounded-lg border border-amber-500/30 bg-amber-500/10 px-3 py-2 text-xs">
                <Wrench className="size-4 shrink-0 text-amber-600 dark:text-amber-400" aria-hidden />
                <p className="min-w-0 flex-1">
                  {t(
                    "Video sitelerinden indirmek için yt-dlp gerekiyor; bu bilgisayarda bulunamadı. Siz istemeden kurulmaz.",
                    "Downloading from video sites needs yt-dlp, which wasn't found on this computer. It's never installed without your consent.",
                  )}
                </p>
                <Button size="sm" variant="secondary" className="shrink-0" onClick={() => setTab("tools")}>
                  {t("Yardımcı Araçlar…", "Helper Tools…")}
                </Button>
              </div>
            )}
            <div className="flex gap-2">
              <input
                type="url"
                value={url}
                onChange={(e) => setUrl(e.target.value)}
                onKeyDown={(e) => e.key === "Enter" && void probe()}
                placeholder={t("Video, ses veya .m3u8 akış adresi yapıştırın…", "Paste video, audio, or .m3u8 stream URL…")}
                className={cn(field, "flex-1")}
              />
              <Button onClick={() => void probe()} disabled={probing || !url.trim()}>
                {probing ? <Loader2 className="mr-1 h-3.5 w-3.5 animate-spin" /> : <RefreshCw className="mr-1 h-3.5 w-3.5" />}
                {t("Çözümle", "Probe")}
              </Button>
              <Button variant="secondary" onClick={() => void startLive()} disabled={!url.trim()} title={t("Canlı HLS akışını kaydet (I10)", "Record live HLS stream (I10)")}>
                <Radio className="mr-1 h-3.5 w-3.5 text-rose-500" />
                {t("Canlı kaydet", "Record live")}
              </Button>
            </div>

            {/* Çerez tarayıcı/profil ve klasör (I12) */}
            <div className="grid grid-cols-3 gap-2">
              <label className="grid gap-1">
                <span className="text-muted-foreground">{t("Çerez tarayıcısı (I12)", "Cookie browser (I12)")}</span>
                <select
                  value={cookieBrowser}
                  onChange={(e) => {
                    setCookieBrowser(e.target.value);
                    void saveVideoPrefs({ cookie_browser: e.target.value || null });
                  }}
                  className={field}
                >
                  <option value="">{t("Çerezsiz (varsayılan)", "No cookies (default)")}</option>
                  {COOKIE_BROWSERS.filter(Boolean).map((b) => (
                    <option key={b} value={b}>{b}</option>
                  ))}
                </select>
              </label>
              <label className="grid gap-1">
                <span className="text-muted-foreground">{t("Profil (isteğe bağlı)", "Profile (optional)")}</span>
                <input
                  value={cookieProfile}
                  onChange={(e) => setCookieProfile(e.target.value)}
                  onBlur={() => void saveVideoPrefs({ cookie_profile: cookieProfile.trim() || null })}
                  placeholder="Default"
                  className={field}
                />
              </label>
              <label className="grid gap-1">
                <span className="text-muted-foreground">{t("Hedef klasör", "Destination folder")}</span>
                <div className="flex gap-1">
                  <input value={dir} onChange={(e) => setDir(e.target.value)} className={cn(field, "min-w-0 flex-1")} />
                  <Button
                    size="sm"
                    variant="secondary"
                    onClick={async () => {
                      const picked = await engine.pickFolder(dir || null);
                      if (picked) setDir(picked);
                    }}
                  >
                    <FolderOpen className="h-3.5 w-3.5" />
                  </Button>
                </div>
              </label>
            </div>

            {/* Çözümlenen video ayrıntıları */}
            {info && (
              <div className="grid gap-3 rounded-lg border border-border p-3">
                <div className="flex items-start justify-between gap-2">
                  <div className="min-w-0">
                    <div className="flex items-center gap-2">
                      <h3 className="truncate text-sm font-semibold">{info.title}</h3>
                      {info.is_live && (
                        <span className="rounded bg-rose-500/15 px-1.5 py-0.5 text-[10px] font-semibold text-rose-600 dark:text-rose-400">
                          {t("CANLI", "LIVE")}
                        </span>
                      )}
                      {info.drm_protected && (
                        <span className="rounded bg-destructive/15 px-1.5 py-0.5 text-[10px] font-semibold text-destructive">
                          {t("Korumalı (DRM)", "Protected (DRM)")}
                        </span>
                      )}
                    </div>
                    <p className="text-muted-foreground">
                      {[info.uploader, formatDuration(info.duration_secs), info.chapters.length > 0 ? t(`${info.chapters.length} bölüm`, `${info.chapters.length} chapters`) : null]
                        .filter(Boolean)
                        .join(" · ")}
                    </p>
                  </div>
                </div>

                {info.drm_protected ? (
                  <div className="flex items-center gap-2 rounded-md border border-destructive/40 bg-destructive/10 p-2.5 text-destructive">
                    <ShieldAlert className="h-4 w-4 shrink-0" />
                    <span>
                      {t(
                        "Bu içerik DRM ile korumalıdır. Akış korumalı içerikleri indirmez ve atlatma denemez (I14).",
                        "This content is DRM-protected. Akış refuses to download or bypass DRM (I14).",
                      )}
                    </span>
                  </div>
                ) : (
                  <>
                    {/* Video / Yalnızca Ses seçimi (I02) */}
                    <div className="flex flex-wrap items-center gap-3">
                      <label className="flex items-center gap-1.5 font-medium">
                        <input type="radio" checked={!audioOnly} onChange={() => setAudioOnly(false)} />
                        <Film className="h-3.5 w-3.5" />
                        {t("Video", "Video")}
                      </label>
                      <label className="flex items-center gap-1.5 font-medium">
                        <input type="radio" checked={audioOnly} onChange={() => setAudioOnly(true)} />
                        <Music className="h-3.5 w-3.5" />
                        {t("Yalnızca ses", "Audio only")}
                      </label>
                      {!audioOnly && (
                        <label className="ml-auto flex items-center gap-1.5">
                          <input
                            type="checkbox"
                            checked={compatibleH264}
                            onChange={(e) => {
                              setCompatibleH264(e.target.checked);
                              void saveVideoPrefs({ prefer_compatible_h264: e.target.checked });
                            }}
                          />
                          {t("En uyumlu (H.264 + AAC)", "Most compatible (H.264 + AAC)")}
                        </label>
                      )}
                    </div>

                    {audioOnly ? (
                      <label className="grid gap-1">
                        <span className="text-muted-foreground">{t("Ses biçimi (I02)", "Audio format (I02)")}</span>
                        <select
                          value={audioFmt}
                          onChange={(e) => setAudioFmt(e.target.value as AudioOutputFormat)}
                          className={field}
                        >
                          {AUDIO_FORMATS.map((f) => (
                            <option key={f.value} value={f.value}>
                              {t(f.labelTr, f.labelEn)}
                            </option>
                          ))}
                        </select>
                      </label>
                    ) : (
                      <div className="grid gap-1">
                        <span className="text-muted-foreground">{t("Kalite seçimi (I02)", "Quality selection (I02)")}</span>
                        <div className="max-h-36 overflow-y-auto rounded-md border border-border">
                          {visibleFormats.map((f) => {
                            const active = (selectedFmt?.format_id ?? "") === f.format_id;
                            return (
                              <button
                                key={f.format_id}
                                type="button"
                                onClick={() => setSelectedFormatId(f.format_id)}
                                className={cn(
                                  "flex w-full items-center justify-between gap-2 border-b border-border/50 px-2.5 py-1.5 text-left last:border-b-0",
                                  active ? "bg-primary/10 font-medium text-foreground" : "hover:bg-muted/60",
                                )}
                              >
                                <span className="flex items-center gap-1.5">
                                  <span>{f.height ? `${f.height}p` : f.format_id}</span>
                                  <span className="text-muted-foreground">{f.ext.toUpperCase()}</span>
                                  {f.fps && f.fps >= 48 && <span className="rounded bg-muted px-1 text-[10px]">{Math.round(f.fps)}fps</span>}
                                  {f.hdr && <span className="rounded bg-amber-500/20 px-1 text-[10px] text-amber-700 dark:text-amber-300">HDR</span>}
                                  {f.compatible_h264_aac && <span className="rounded bg-emerald-500/15 px-1 text-[10px] text-emerald-700 dark:text-emerald-300">H.264</span>}
                                </span>
                                <span className="text-muted-foreground">
                                  {[f.vcodec, f.acodec].filter((c) => c && c !== "none").join(" + ")}
                                  {" · "}
                                  {f.filesize ? `${f.filesize_estimated ? "~" : ""}${formatBytes(f.filesize)}` : t("Bilinmiyor", "Unknown")}
                                </span>
                              </button>
                            );
                          })}
                        </div>
                      </div>
                    )}

                    {/* Ses dili (I03) + Kapak (I04) + Bölümler (I06) */}
                    <div className="grid grid-cols-2 gap-2">
                      <label className="grid gap-1">
                        <span className="text-muted-foreground">{t("Ses dili (I03)", "Audio language (I03)")}</span>
                        <select
                          value={audioLang}
                          onChange={(e) => {
                            setAudioLang(e.target.value);
                            void saveVideoPrefs({ default_audio_lang: e.target.value || null });
                          }}
                          className={field}
                        >
                          <option value="">{t("Varsayılan (özgün)", "Default (original)")}</option>
                          {info.audio_languages.map((l) => (
                            <option key={l} value={l}>{l}</option>
                          ))}
                        </select>
                      </label>
                      <div className="flex flex-col justify-end gap-1.5">
                        <label className="flex items-center gap-1.5">
                          <input type="checkbox" checked={embedThumb} onChange={(e) => setEmbedThumb(e.target.checked)} />
                          {t("Kapak görselini göm (I04)", "Embed cover art (I04)")}
                        </label>
                        {info.chapters.length > 0 && (
                          <div className="flex flex-wrap gap-3">
                            <label className="flex items-center gap-1.5">
                              <input type="checkbox" checked={embedChapters} onChange={(e) => setEmbedChapters(e.target.checked)} />
                              {t("Bölümleri göm", "Embed chapters")}
                            </label>
                            <label className="flex items-center gap-1.5">
                              <input type="checkbox" checked={splitChapters} onChange={(e) => setSplitChapters(e.target.checked)} />
                              {t("Bölümlere ayır (I06)", "Split chapters (I06)")}
                            </label>
                          </div>
                        )}
                      </div>
                    </div>

                    {/* Altyazılar (I05) */}
                    {info.subtitles.length > 0 && (
                      <div className="grid gap-1.5 rounded-md border border-border/70 p-2">
                        <div className="flex flex-wrap items-center justify-between gap-2">
                          <span className="flex items-center gap-1 font-medium">
                            <Subtitles className="h-3.5 w-3.5" />
                            {t(`Altyazılar (${info.subtitles.length})`, `Subtitles (${info.subtitles.length})`)}
                          </span>
                          <div className="flex flex-wrap gap-1">
                            <Button
                              size="sm"
                              variant="ghost"
                              onClick={() => setSubLangs([...new Set(info.subtitles.filter((s) => !s.automatic).map((s) => s.lang))])}
                            >
                              {t("Yükleyici", "Uploader")}
                            </Button>
                            <Button
                              size="sm"
                              variant="ghost"
                              onClick={() => setSubLangs([...new Set(info.subtitles.filter((s) => s.automatic).map((s) => s.lang))])}
                            >
                              {t("Otomatik", "Auto")}
                            </Button>
                            <Button
                              size="sm"
                              variant="ghost"
                              onClick={() => setSubLangs([...new Set(info.subtitles.map((s) => s.lang))])}
                            >
                              {t("Hepsi", "All")}
                            </Button>
                            <Button size="sm" variant="ghost" onClick={() => setSubLangs([])}>
                              {t("Temizle", "Clear")}
                            </Button>
                          </div>
                        </div>
                        {info.subtitle_count_warning && (
                          <p className="flex items-center gap-1 text-[11px] text-amber-600 dark:text-amber-400">
                            <AlertTriangle className="h-3 w-3 shrink-0" />
                            {t("20'den fazla altyazı dili bulundu; tümünü indirmek ekstra istek yapar.", "More than 20 subtitle tracks found; downloading all adds extra requests.")}
                          </p>
                        )}
                        <div className="flex max-h-20 flex-wrap gap-1 overflow-y-auto">
                          {info.subtitles.slice(0, 60).map((s, idx) => {
                            const checked = subLangs.includes(s.lang);
                            return (
                              <button
                                key={`${s.lang}-${s.automatic}-${idx}`}
                                type="button"
                                onClick={() =>
                                  setSubLangs((cur) => (cur.includes(s.lang) ? cur.filter((x) => x !== s.lang) : [...cur, s.lang]))
                                }
                                className={cn(
                                  "rounded border px-1.5 py-0.5 text-[11px]",
                                  checked ? "border-primary bg-primary/15 text-foreground" : "border-border text-muted-foreground",
                                )}
                              >
                                {s.lang}{s.automatic ? ` (${t("oto", "auto")})` : ""}
                              </button>
                            );
                          })}
                        </div>
                        <label className="flex items-center gap-1.5">
                          <input type="checkbox" checked={embedSubs} onChange={(e) => setEmbedSubs(e.target.checked)} />
                          {t("SRT olarak video dosyasına göm", "Convert to SRT and embed in video")}
                        </label>
                      </div>
                    )}

                    {/* Kısmi indirme / kesim (I07) */}
                    <div className="grid grid-cols-4 items-end gap-2 rounded-md border border-border/70 p-2">
                      <label className="grid gap-1">
                        <span className="flex items-center gap-1 text-muted-foreground">
                          <Scissors className="h-3 w-3" />
                          {t("Başlangıç", "Start")}
                        </span>
                        <input value={clipStart} onChange={(e) => setClipStart(e.target.value)} placeholder="0:30" className={field} />
                      </label>
                      <label className="grid gap-1">
                        <span className="text-muted-foreground">{t("Bitiş", "End")}</span>
                        <input value={clipEnd} onChange={(e) => setClipEnd(e.target.value)} placeholder="2:15" className={field} />
                      </label>
                      <label className="grid gap-1">
                        <span className="text-muted-foreground">{t("Kesim kipi (I07)", "Cut mode (I07)")}</span>
                        <select value={clipMode} onChange={(e) => setClipMode(e.target.value as ClipMode)} className={field}>
                          <option value="fast_keyframe">{t("Hızlı (anahtar kare)", "Fast (keyframe)")}</option>
                          <option value="exact_reencode">{t("Tam kesim (yeniden kodla)", "Exact (re-encode)")}</option>
                        </select>
                      </label>
                      <div className="text-right text-[11px] text-muted-foreground">
                        {clipEstimateBytes != null
                          ? t(`Tahmini: ~${formatBytes(clipEstimateBytes)}`, `Estimated: ~${formatBytes(clipEstimateBytes)}`)
                          : t("Tam video", "Full video")}
                      </div>
                    </div>
                  </>
                )}
              </div>
            )}

            <div className="flex justify-end gap-2">
              <Button variant="secondary" onClick={onClose}>{t("Kapat", "Close")}</Button>
              {info && info.subtitles.length > 0 && !info.drm_protected && (
                <Button
                  variant="secondary"
                  disabled={downloading}
                  onClick={async () => {
                    setDownloading(true);
                    setError(null);
                    try {
                      const outDir = await engine.videoDownloadSubtitlesOnly(url.trim(), subLangs, dir || null);
                      setNotice(t(`Altyazılar SRT olarak kaydedildi: ${outDir}`, `Subtitles saved as SRT: ${outDir}`));
                    } catch (e) {
                      setError(errorText(e));
                    } finally {
                      setDownloading(false);
                    }
                  }}
                >
                  <Subtitles className="mr-1.5 h-3.5 w-3.5" />
                  {t("Yalnızca altyazı", "Subtitles only")}
                </Button>
              )}
              <Button
                onClick={() => void startDownload()}
                disabled={downloading || !url.trim() || !!info?.drm_protected}
              >
                {downloading ? <Loader2 className="mr-1.5 h-3.5 w-3.5 animate-spin" /> : <Download className="mr-1.5 h-3.5 w-3.5" />}
                {t("İndir", "Download")}
              </Button>
            </div>
          </div>
        )}

        {tab === "playlist" && (
          <div className="grid gap-3">
            <div className="flex gap-2">
              <input
                type="url"
                value={plUrl}
                onChange={(e) => setPlUrl(e.target.value)}
                placeholder={t("Oynatma listesi veya kanal adresi…", "Playlist or channel URL…")}
                className={cn(field, "flex-1")}
              />
              <Button onClick={() => void loadPlaylistPage(true)} disabled={plLoading || !plUrl.trim()}>
                {plLoading ? <Loader2 className="mr-1 h-3.5 w-3.5 animate-spin" /> : <ListVideo className="mr-1 h-3.5 w-3.5" />}
                {t("İlk 50'yi listele", "List first 50")}
              </Button>
              {plLoading && (
                <Button variant="destructive" onClick={() => { plStopRef.current = true; setPlLoading(false); }}>
                  {t("Durdur", "Stop")}
                </Button>
              )}
            </div>

            {plEntries.length > 0 && (
              <>
                <div className="flex flex-wrap items-center justify-between gap-2 text-muted-foreground">
                  <span>
                    <strong className="text-foreground">{plTitle}</strong> · {plEntries.length}
                    {plTotal ? ` / ${plTotal}` : ""} · {plSelected.size} {t("seçili", "selected")}
                  </span>
                  <div className="flex gap-1">
                    <Button size="sm" variant="ghost" onClick={() => setPlSelected(new Set(plEntries.map((e) => e.url)))}>
                      {t("Tümü", "All")}
                    </Button>
                    <Button size="sm" variant="ghost" onClick={() => setPlSelected(new Set())}>
                      {t("Hiçbiri", "None")}
                    </Button>
                    {plHasMore && (
                      <Button size="sm" variant="secondary" onClick={() => void loadPlaylistPage(false)} disabled={plLoading}>
                        {t("Sonraki 50'yi yükle", "Load next 50")}
                      </Button>
                    )}
                  </div>
                </div>
                <div className="max-h-64 overflow-y-auto rounded-md border border-border">
                  {plEntries.map((e) => (
                    <label
                      key={`${e.index}-${e.url}`}
                      className="flex cursor-pointer items-center gap-2 border-b border-border/50 px-2.5 py-1.5 last:border-b-0 hover:bg-muted/50"
                    >
                      <input
                        type="checkbox"
                        checked={plSelected.has(e.url)}
                        onChange={(ev) =>
                          setPlSelected((cur) => {
                            const next = new Set(cur);
                            if (ev.target.checked) next.add(e.url);
                            else next.delete(e.url);
                            return next;
                          })
                        }
                      />
                      <span className="w-7 text-right text-muted-foreground tabular-nums">{e.index}.</span>
                      <span className="min-w-0 flex-1 truncate">{e.title}</span>
                      <span className="text-muted-foreground tabular-nums">{formatDuration(e.duration_secs)}</span>
                    </label>
                  ))}
                </div>
                <div className="flex justify-end gap-2">
                  <Button onClick={() => void downloadPlaylistSelected()} disabled={downloading || plSelected.size === 0}>
                    <Download className="mr-1.5 h-3.5 w-3.5" />
                    {t(`Seçilileri indir (${plSelected.size})`, `Download selected (${plSelected.size})`)}
                  </Button>
                </div>
              </>
            )}
          </div>
        )}

        {tab === "gallery" && (
          <GalleryTab
            initialUrl={initialUrl}
            defaultDir={dir}
            onNotice={(msg) => {
              setError(null);
              setNotice(msg);
            }}
            onError={(msg) => {
              setNotice(null);
              setError(msg);
            }}
          />
        )}

        {tab === "tools" && (
          <div className="grid gap-3">
            <div className="grid gap-2">
              {tools.map((tl) => (
                <div key={tl.kind} className="flex items-center justify-between gap-2 rounded-lg border border-border p-2.5">
                  <div className="min-w-0">
                    <div className="flex items-center gap-2">
                      <span className="font-medium">{tl.name}</span>
                      <span
                        className={cn(
                          "rounded px-1.5 py-0.5 text-[10px] font-medium",
                          tl.path ? "bg-emerald-500/15 text-emerald-700 dark:text-emerald-300" : "bg-amber-500/15 text-amber-700 dark:text-amber-300",
                        )}
                      >
                        {tl.path ? `${tl.source}${tl.in_use ? ` · ${t("kullanımda", "in use")}` : ""}` : t("Bulunamadı", "Missing")}
                      </span>
                    </div>
                    <p className="truncate text-[11px] text-muted-foreground">
                      {tl.path ??
                        (tl.updatable
                          ? t("Kurulu değil — Kur'a basın ya da yol seçin.", "Not installed — press Install or pick a path.")
                          : t("Kurulu değil — özel yol seçebilirsiniz.", "Not installed — you can pick a custom binary path."))}
                    </p>
                    {!tl.path && tl.hint && (
                      <p className="truncate text-[11px] text-muted-foreground">
                        {t("Kurmak için:", "To install:")} <code className="font-mono">{tl.hint}</code>
                      </p>
                    )}
                    {tl.version && <p className="truncate text-[10px] text-muted-foreground">{tl.version}</p>}
                  </div>
                  <div className="flex shrink-0 gap-1">
                    {tl.updatable && (
                      <Button
                        size="sm"
                        disabled={tl.in_use || updatingTool !== null}
                        title={t(
                          "Resmî sürüm sayfasından indirir, yayımlanan SHA-256 listesiyle doğrular.",
                          "Downloads from the official release page and checks the published SHA-256 list.",
                        )}
                        onClick={async () => {
                          setUpdatingTool(tl.kind);
                          setError(null);
                          try {
                            const u = await engine.toolsUpdate(tl.kind);
                            setTools(await engine.toolsInspect());
                            const v = u.version ?? "";
                            setNotice(
                              u.outcome === "up_to_date"
                                ? t(`${tl.name} zaten güncel (${v}).`, `${tl.name} is up to date (${v}).`)
                                : u.outcome === "installed"
                                  ? t(`${tl.name} kuruldu (${v}).`, `Installed ${tl.name} (${v}).`)
                                  : t(`${tl.name} güncellendi (${v}).`, `Updated ${tl.name} (${v}).`),
                            );
                          } catch (e) {
                            setError(errorText(e));
                          } finally {
                            setUpdatingTool(null);
                          }
                        }}
                      >
                        {updatingTool === tl.kind ? (
                          <Loader2 className="mr-1 h-3 w-3 animate-spin" />
                        ) : (
                          <Download className="mr-1 h-3 w-3" />
                        )}
                        {tl.source === "managed" ? t("Güncelle", "Update") : t("Kur", "Install")}
                      </Button>
                    )}
                    <Button size="sm" variant="secondary" onClick={() => void pickToolPath(tl.kind)}>
                      {t("Yol seç…", "Pick path…")}
                    </Button>
                    {tl.can_rollback && (
                      <Button
                        size="sm"
                        variant="ghost"
                        disabled={tl.in_use}
                        onClick={async () => {
                          try {
                            await engine.toolsRollback(tl.kind);
                            setTools(await engine.toolsInspect());
                            setNotice(t(`${tl.name} önceki sürüme döndürüldü.`, `Rolled back ${tl.name}.`));
                          } catch (e) {
                            setError(errorText(e));
                          }
                        }}
                      >
                        <RotateCcw className="mr-1 h-3 w-3" />
                        {t("Geri al", "Rollback")}
                      </Button>
                    )}
                  </div>
                </div>
              ))}
            </div>

            {toolsCfg && (
              <div className="grid gap-2 rounded-lg border border-border p-3">
                <div className="flex items-center justify-between gap-2">
                  <div className="min-w-0">
                    <span className="font-medium">{t("yt-dlp yapılandırma dosyası (I11)", "yt-dlp config file (I11)")}</span>
                    <p className="truncate text-[11px] text-muted-foreground">
                      {toolsCfg.yt_dlp_config_path ?? t("Varsayılan (yok)", "Default (none)")}
                    </p>
                  </div>
                  <Button
                    size="sm"
                    variant="secondary"
                    onClick={async () => {
                      const picked = await engine.toolsPickYtdlpConfig();
                      if (picked) await saveToolsCfg({ ...toolsCfg, yt_dlp_config_path: picked });
                    }}
                  >
                    {t("Dosya seç…", "Pick file…")}
                  </Button>
                </div>
                <label className="flex items-center gap-2">
                  <input
                    type="checkbox"
                    checked={toolsCfg.auto_update}
                    onChange={(e) => void saveToolsCfg({ ...toolsCfg, auto_update: e.target.checked })}
                  />
                  {t(
                    "Akış'ın kurduğu araçları günde bir kez kendiliğinden güncelle",
                    "Update tools installed by Akış automatically, once a day",
                  )}
                </label>
                <label className="flex items-center gap-2">
                  <input
                    type="checkbox"
                    checked={toolsCfg.skip_update_on_metered}
                    onChange={(e) => void saveToolsCfg({ ...toolsCfg, skip_update_on_metered: e.target.checked })}
                  />
                  {t("Ölçülü bağlantıda yardımcı araç güncellemelerini atla", "Skip helper tool auto-updates on metered connections")}
                </label>
              </div>
            )}
          </div>
        )}
      </div>
    </Dialog>
  );
}
