import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { motion } from "motion/react";
import { Clock, Download, Film, Loader2, Radio, Search, ShieldAlert } from "lucide-react";
import { Button } from "@/components/ui/button";
import { field } from "@/components/ui/dialog";
import { engine, type ActiveLiveRecording, type AudioOutputFormat, type ToolStatus, type VideoDownloadRequest, type VideoInfo, type VideoPreferences } from "@/lib/engine";
import { locale, t } from "@/lib/i18n";
import { cn, formatBytes } from "@/lib/utils";
import { defaultQuality, qualityOptions, sizeWithAudio, type Quality } from "@/lib/video";
import { audioFormats, Check, Disclosure, FolderRow, formatDuration, parseTime, ProblemCard, problemOf, QualityPicker, small, type Problem } from "./parts";

const COOKIE_BROWSERS: [string, string][] = [
  ["safari", "Safari"],
  ["chrome", "Chrome"],
  ["firefox", "Firefox"],
  ["edge", "Edge"],
  ["brave", "Brave"],
  ["opera", "Opera"],
  ["vivaldi", "Vivaldi"],
  ["chromium", "Chromium"],
];

type Props = {
  initialUrl?: string;
  dir: string;
  onDir: (d: string) => void;
  prefs: VideoPreferences;
  savePrefs: (patch: Partial<VideoPreferences>) => void;
  tools: ToolStatus[];
  queueId: number | null;
  onAdded: (text: string, id?: number) => void;
  onNotice: (text: string) => void;
  onLive: (r: ActiveLiveRecording) => void;
  onTools: () => void;
};

/** "en" → "İngilizce"; tanınmayan kod olduğu gibi. */
function langName(code: string): string {
  try {
    return new Intl.DisplayNames([locale()], { type: "language", fallback: "code" }).of(code.replace(/-orig$/, "")) ?? code;
  } catch {
    return code;
  }
}

/** Tek video: adres → önizleme → kalite → İndir. Ayrıntılar "Daha fazla seçenek"te. */
export function VideoTab({ initialUrl, dir, onDir, prefs, savePrefs, tools, queueId, onAdded, onNotice, onLive, onTools }: Props) {
  const has = (k: ToolStatus["kind"]) => tools.some((x) => x.kind === k && x.path);
  const ready = has("yt_dlp");
  const ffmpeg = has("ffmpeg");
  const [url, setUrl] = useState(initialUrl ?? "");
  const [probed, setProbed] = useState("");
  const [probing, setProbing] = useState(false);
  const [info, setInfo] = useState<VideoInfo | null>(null);
  const [thumb, setThumb] = useState<string | null>(null);
  const [problem, setProblem] = useState<Problem | null>(null);
  const [adding, setAdding] = useState(false);

  /** Bu video için elle seçilen; yoksa son tercih (araç kurulunca sunulan kaliteler değişir). */
  const [chosen, setChosen] = useState<Quality | null>(null);
  const [audioFmt, setAudioFmt] = useState<AudioOutputFormat>("mp3_vbr");
  const [formatId, setFormatId] = useState("");
  const [audioLang, setAudioLang] = useState("");
  const [cover, setCover] = useState(true);
  const [chapters, setChapters] = useState(true);
  const [split, setSplit] = useState(false);
  const [subs, setSubs] = useState<string[]>([]);
  const [embedSubs, setEmbedSubs] = useState(true);
  const [from, setFrom] = useState("");
  const [to, setTo] = useState("");
  const [exact, setExact] = useState(false);
  const [profile, setProfile] = useState(prefs.cookie_profile ?? "");
  const turn = useRef(0);

  const probe = useCallback(
    async (target: string, browser: string | null, prof: string | null) => {
      const u = target.trim();
      if (!u) return;
      const mine = ++turn.current;
      setProbing(true);
      setProblem(null);
      setInfo(null);
      setThumb(null);
      setProbed(u);
      try {
        const res = await engine.videoProbe(u, browser, prof);
        if (turn.current !== mine) return;
        setInfo(res);
        setSubs([]);
        setFormatId("");
        setAudioLang(prefs.audio_lang_chosen && prefs.default_audio_lang && res.audio_languages.includes(prefs.default_audio_lang) ? prefs.default_audio_lang : "");
        setChosen(null);
        if (res.thumbnail) void engine.videoThumbnail(res.thumbnail).then((d) => turn.current === mine && setThumb(d), () => {});
      } catch (e) {
        if (turn.current === mine) setProblem(problemOf(e));
      } finally {
        if (turn.current === mine) setProbing(false);
      }
    },
    [prefs],
  );
  const stop = () => {
    turn.current++;
    setProbing(false);
    setProbed("");
    void engine.videoProbeCancel();
  };
  const again = () => void probe(url, prefs.cookie_browser, prefs.cookie_profile);

  // Adresle açıldıysa (ya da araçlar yeni kurulduysa) beklemeden çözümlenir.
  const auto = useRef(false);
  useEffect(() => {
    // Elle yazılırken ilk harfte aranmaz; Enter ya da "Videoyu bul" beklenir.
    if (!ready || auto.current || !url.trim() || url !== initialUrl) return;
    auto.current = true;
    void probe(url, prefs.cookie_browser, prefs.cookie_profile);
  }, [ready, url, initialUrl, probe, prefs.cookie_browser, prefs.cookie_profile]);
  // Pencere kapanınca süren çözümleme durur.
  useEffect(
    () => () => {
      turn.current++;
      void engine.videoProbeCancel();
    },
    [],
  );

  const options = useMemo(() => (info ? qualityOptions(info, ffmpeg) : []), [info, ffmpeg]);
  const quality = chosen && options.some((o) => o.id === chosen) ? chosen : defaultQuality(options, prefs.quality);
  const audioOnly = quality === "audio";
  const start = parseTime(from);
  const end = parseTime(to);
  const clip = start !== null && end !== null && end > start;
  const clipBad = (from.trim() !== "" || to.trim() !== "") && !clip;
  const scale = clip && info?.duration_secs ? Math.min(1, (end - start) / info.duration_secs) : 1;
  const manual = info?.formats.find((f) => f.format_id === formatId) ?? null;
  const videoFormats = useMemo(() => [...(info?.formats ?? [])].filter((f) => !f.audio_only && (ffmpeg || !f.video_only)).reverse(), [info, ffmpeg]);
  const langs = useMemo(() => {
    const seen = new Map<string, boolean>();
    for (const s of info?.subtitles ?? []) seen.set(s.lang, (seen.get(s.lang) ?? true) && s.automatic);
    const all = [...seen].map(([code, automatic]) => ({ code, automatic, name: langName(code) }));
    return all.sort((a, b) => Number(a.automatic) - Number(b.automatic) || a.name.localeCompare(b.name, locale()));
  }, [info]);
  // Otomatik çeviriler yüzü aşabilir: yükleyenin altyazıları ve yaygın olanlar düğme, kalanı listede.
  const near = (code: string) => ["tr", "en", info?.audio_languages[0]?.split("-")[0]].includes(code);
  const chips = langs.filter((l) => !l.automatic || near(l.code) || subs.includes(l.code));
  const others = langs.filter((l) => !chips.includes(l));

  const pickQuality = (q: Quality) => {
    setChosen(q);
    setFormatId("");
    savePrefs({ quality: q });
  };

  const request = (): VideoDownloadRequest => ({
    url: probed || url.trim(),
    dir: dir || null,
    max_height: !audioOnly && quality !== "best" ? Number(quality) : null,
    compatible: prefs.prefer_compatible_h264,
    format_id: audioOnly ? null : formatId || null,
    audio_only: audioOnly ? (ffmpeg ? audioFmt : "original") : null,
    audio_lang: audioLang || null,
    embed_thumbnail: cover,
    subtitle_langs: subs,
    embed_subtitles: ffmpeg && embedSubs && subs.length > 0 && !audioOnly,
    embed_chapters: chapters && !!info?.chapters.length,
    split_chapters: split,
    clip_start_secs: clip ? start : null,
    clip_end_secs: clip ? end : null,
    clip_mode: clip ? (exact ? "exact_reencode" : "fast_keyframe") : null,
    cookie_browser: prefs.cookie_browser,
    cookie_profile: prefs.cookie_profile,
  });

  async function download(queue: number | null) {
    if (!info || clipBad) return;
    setAdding(true);
    setProblem(null);
    try {
      const rec = await engine.videoAdd(request(), info.title, queue);
      onAdded(queue === null ? t("Video indiriliyor", "Downloading the video") : t("Video sıraya eklendi", "Video added to the queue"), rec.id);
    } catch (e) {
      setProblem(problemOf(e));
      setAdding(false);
    }
  }

  async function record() {
    const u = info?.formats.find((f) => f.protocol.includes("m3u8"))?.direct_url ?? probed;
    if (!u) return;
    setProblem(null);
    try {
      onLive(await engine.videoLiveStart(u, info?.title ?? null, dir || null));
    } catch (e) {
      setProblem(problemOf(e));
    }
  }

  async function onlySubs() {
    setAdding(true);
    setProblem(null);
    try {
      const out = await engine.videoDownloadSubtitlesOnly(probed, subs, dir || null);
      onNotice(t(`Altyazılar kaydedildi: ${out}`, `Subtitles saved: ${out}`));
    } catch (e) {
      setProblem(problemOf(e));
    } finally {
      setAdding(false);
    }
  }

  const stale = probed !== "" && url.trim() !== probed;
  return (
    <div className="grid gap-4">
      <form
        className="flex gap-2"
        onSubmit={(e) => {
          e.preventDefault();
          again();
        }}
      >
        <input
          type="url"
          aria-label={t("Video adresi", "Video address")}
          value={url}
          disabled={!ready}
          onChange={(e) => setUrl(e.target.value)}
          onPaste={(e) => {
            const text = e.clipboardData.getData("text").trim();
            if (!/^https?:\/\/\S+$/i.test(text)) return;
            e.preventDefault();
            auto.current = true;
            setUrl(text);
            void probe(text, prefs.cookie_browser, prefs.cookie_profile);
          }}
          placeholder={t("Video sayfasının adresini yapıştırın", "Paste the address of the video page")}
          spellCheck={false}
          className={cn(field, "flex-1")}
        />
        {probing ? (
          <Button type="button" variant="secondary" onClick={stop}>{t("Vazgeç", "Cancel")}</Button>
        ) : (
          (!info || stale) && (
            <Button type="submit" disabled={!ready || !url.trim()}>
              <Search aria-hidden /> {t("Videoyu bul", "Find video")}
            </Button>
          )
        )}
      </form>

      {problem && (
        <ProblemCard p={problem}>
          <Button size="sm" onClick={again}>{t("Yeniden dene", "Try again")}</Button>
          {(problem.code === "video_tool" || problem.code === "video_failed") && (
            <Button size="sm" variant="secondary" onClick={onTools}>{t("Araçları güncelle", "Update tools")}</Button>
          )}
        </ProblemCard>
      )}
      {problem?.code === "video_login" && <Cookies prefs={prefs} savePrefs={savePrefs} profile={profile} setProfile={setProfile} />}

      {probing && (
        <div role="status" aria-label={t("Video bilgisi alınıyor", "Getting video details")} className="flex gap-4">
          <div className="aspect-video w-44 shrink-0 animate-pulse rounded-lg bg-muted" />
          <div className="grid flex-1 content-start gap-2 pt-1">
            <div className="h-4 w-4/5 animate-pulse rounded bg-muted" />
            <div className="h-3 w-2/5 animate-pulse rounded bg-muted" />
            <p className="mt-2 flex items-center gap-1.5 text-xs text-muted-foreground">
              <Loader2 className="size-3.5 animate-spin" aria-hidden /> {t("Video bilgisi alınıyor…", "Getting video details…")}
            </p>
          </div>
        </div>
      )}

      {info && !probing && (
        <motion.div initial={{ opacity: 0, y: 6 }} animate={{ opacity: 1, y: 0 }} transition={{ duration: 0.22, ease: [0.2, 0.9, 0.3, 1] }} className="grid gap-4">
          <div className="flex gap-4">
            <div className="relative aspect-video w-44 shrink-0 overflow-hidden rounded-lg bg-muted">
              {thumb ? <img src={thumb} alt="" className="size-full object-cover" /> : <Film className="absolute inset-0 m-auto size-6 text-muted-foreground/50" aria-hidden />}
              {info.is_live ? (
                <span className="absolute right-1.5 bottom-1.5 rounded bg-rose-600 px-1.5 py-0.5 text-10h font-semibold text-white">{t("CANLI", "LIVE")}</span>
              ) : (
                info.duration_secs !== null && <span className="absolute right-1.5 bottom-1.5 rounded bg-black/75 px-1.5 py-0.5 text-10h font-medium text-white tabular-nums">{formatDuration(info.duration_secs)}</span>
              )}
            </div>
            <div className="min-w-0 self-center">
              <h3 className="line-clamp-3 text-sm leading-snug font-semibold select-text">{info.title}</h3>
              {info.uploader && <p className="mt-1 truncate text-xs text-muted-foreground">{info.uploader}</p>}
            </div>
          </div>

          {info.drm_protected ? (
            <p className="flex items-center gap-2 rounded-xl bg-destructive/6 p-3 text-xs text-destructive ring-1 ring-destructive/15 ring-inset">
              <ShieldAlert className="size-4 shrink-0" aria-hidden />
              {t("Bu video kopya korumalı (DRM). Akış korumalı içerikleri indirmez.", "This video is copy-protected (DRM). Akış does not download protected content.")}
            </p>
          ) : info.is_live ? (
            <>
              <p className="text-xs text-muted-foreground">{t("Yayın sürerken kaydedilir; durdurduğunuzda dosya hazır olur.", "It records while the stream is live; the file is ready when you stop.")}</p>
              <FolderRow dir={dir} onDir={onDir} />
            </>
          ) : (
            <>
              <QualityPicker options={options} value={formatId ? ("" as Quality) : quality} onChange={pickQuality} scale={scale} />
              {manual && (
                <p className="text-xs text-muted-foreground">
                  {t("Elle seçilen biçim: ", "Chosen format: ")}
                  {manual.height ? `${manual.height}p` : manual.format_id} {manual.ext.toUpperCase()} · {sizeWithAudio(info, manual) ? `~${formatBytes(sizeWithAudio(info, manual)! * scale)}` : t("boyut bilinmiyor", "size unknown")}
                </p>
              )}
              {audioOnly && ffmpeg && (
                <label className="grid grid-cols-[7rem_1fr] items-center gap-2 text-xs">
                  <span className="text-muted-foreground">{t("Ses biçimi", "Audio format")}</span>
                  <select value={audioFmt} onChange={(e) => setAudioFmt(e.target.value as AudioOutputFormat)} className={small}>
                    {audioFormats().map((f) => (
                      <option key={f.value} value={f.value}>{f.label}</option>
                    ))}
                  </select>
                </label>
              )}
              <FolderRow dir={dir} onDir={onDir} />

              <Disclosure label={t("Daha fazla seçenek", "More options")} hint={t("altyazı, kesim, ses dili, oturum", "subtitles, trim, audio language, sign-in")}>
                {langs.length > 0 && (
                  <fieldset className="grid gap-2">
                    <legend className="mb-1.5 text-xs font-medium">{t("Altyazılar", "Subtitles")}</legend>
                    <div className="flex max-h-28 flex-wrap items-center gap-1.5 overflow-y-auto">
                      {chips.map(({ code: l, automatic, name }) => {
                        const on = subs.includes(l);
                        return (
                          <button
                            key={l}
                            type="button"
                            aria-pressed={on}
                            onClick={() => setSubs((c) => (on ? c.filter((x) => x !== l) : [...c, l]))}
                            className={cn("rounded-full px-2.5 py-1 text-11 ring-1 outline-none ring-inset focus-visible:ring-2 focus-visible:ring-ring", on ? "bg-primary/10 text-primary ring-primary" : "text-muted-foreground ring-border hover:bg-accent")}
                          >
                            {name}
                            {automatic && ` · ${t("otomatik", "auto")}`}
                          </button>
                        );
                      })}
                      {others.length > 0 && (
                        <select aria-label={t("Başka altyazı dili ekle", "Add another subtitle language")} value="" onChange={(e) => e.target.value && setSubs((c) => [...c, e.target.value])} className={cn(small, "h-7 w-auto")}>
                          <option value="">{t(`Başka dil… (${others.length})`, `Other language… (${others.length})`)}</option>
                          {others.map((l) => (
                            <option key={l.code} value={l.code}>{l.name}</option>
                          ))}
                        </select>
                      )}
                    </div>
                    {subs.length > 0 && (
                      <div className="flex flex-wrap items-center gap-3">
                        {!audioOnly && ffmpeg && <Check checked={embedSubs} onChange={setEmbedSubs}>{t("Videonun içine de ekle", "Also embed in the video")}</Check>}
                        <Button size="sm" variant="ghost" className="ml-auto h-7" disabled={adding} onClick={() => void onlySubs()}>{t("Yalnızca altyazıyı indir", "Download subtitles only")}</Button>
                      </div>
                    )}
                  </fieldset>
                )}

                {ffmpeg && (
                  <fieldset className="grid gap-2">
                    <legend className="mb-1.5 text-xs font-medium">{t("Yalnızca bir bölümünü indir", "Download only a part")}</legend>
                    <div className="flex items-center gap-2 text-xs">
                      <input aria-label={t("Başlangıç", "Start")} value={from} onChange={(e) => setFrom(e.target.value)} placeholder="0:30" className={cn(small, "w-24")} />
                      <span className="text-muted-foreground">–</span>
                      <input aria-label={t("Bitiş", "End")} value={to} onChange={(e) => setTo(e.target.value)} placeholder="2:15" className={cn(small, "w-24")} />
                      {clip && <Check checked={exact} onChange={setExact}>{t("Tam bu saniyelerden kes (daha yavaş)", "Cut at the exact seconds (slower)")}</Check>}
                    </div>
                    {clipBad && <p className="text-xs text-destructive">{t("Başlangıç ve bitişi birlikte yazın; bitiş daha büyük olmalı.", "Enter both start and end; end must be later.")}</p>}
                  </fieldset>
                )}

                <fieldset className="grid gap-2">
                  <legend className="mb-1.5 text-xs font-medium">{t("Dosya", "File")}</legend>
                  {ffmpeg && <Check checked={cover} onChange={setCover}>{t("Kapak resmini ekle", "Add cover image")}</Check>}
                  {ffmpeg && info.chapters.length > 0 && <Check checked={chapters} onChange={setChapters}>{t(`Bölüm işaretlerini ekle (${info.chapters.length})`, `Add chapter markers (${info.chapters.length})`)}</Check>}
                  {ffmpeg && info.chapters.length > 0 && <Check checked={split} onChange={setSplit}>{t("Her bölümü ayrıca dosya yap", "Also save each chapter as a file")}</Check>}
                  {!audioOnly && ffmpeg && <Check checked={prefs.prefer_compatible_h264} onChange={(v) => savePrefs({ prefer_compatible_h264: v })}>{t("Eski cihazlarda da açılsın (H.264, en çok 1080p)", "Also plays on older devices (H.264, up to 1080p)")}</Check>}
                </fieldset>

                <div className="grid grid-cols-2 gap-3">
                  {info.audio_languages.length > 1 && (
                    <label className="grid gap-1 text-xs">
                      <span className="text-muted-foreground">{t("Ses dili", "Audio language")}</span>
                      <select
                        value={audioLang}
                        onChange={(e) => {
                          setAudioLang(e.target.value);
                          savePrefs({ default_audio_lang: e.target.value || null, audio_lang_chosen: true });
                        }}
                        className={small}
                      >
                        <option value="">{t("Özgün", "Original")}</option>
                        {info.audio_languages.map((l) => (
                          <option key={l} value={l}>{langName(l)}</option>
                        ))}
                      </select>
                    </label>
                  )}
                  {!audioOnly && videoFormats.length > 0 && (
                    <label className="grid gap-1 text-xs">
                      <span className="text-muted-foreground">{t("Biçimi elle seç", "Choose format manually")}</span>
                      <select value={formatId} onChange={(e) => setFormatId(e.target.value)} className={small}>
                        <option value="">{t("Kendiliğinden (önerilen)", "Automatic (recommended)")}</option>
                        {videoFormats.map((f) => (
                          <option key={f.format_id} value={f.format_id}>
                            {[f.height ? `${f.height}p${f.fps && f.fps >= 48 ? Math.round(f.fps) : ""}` : f.format_id, f.ext.toUpperCase(), f.vcodec?.split(".")[0], f.hdr ? "HDR" : null, f.filesize ? formatBytes(f.filesize) : null].filter(Boolean).join(" · ")}
                          </option>
                        ))}
                      </select>
                    </label>
                  )}
                </div>

                <Cookies prefs={prefs} savePrefs={savePrefs} profile={profile} setProfile={setProfile} />
              </Disclosure>
            </>
          )}
        </motion.div>
      )}

      {!info && !probing && !problem && ready && (
        <p className="text-xs leading-relaxed text-muted-foreground">{t("YouTube, Instagram, TikTok, X, Vimeo, Twitch ve 1000'den fazla site. Adresi yapıştırınca kaliteler kendiliğinden gelir.", "YouTube, Instagram, TikTok, X, Vimeo, Twitch and 1,000+ more sites. Paste the address and the available qualities appear.")}</p>
      )}

      {info && !probing && !info.drm_protected && (
        <div data-dialog-footer className="flex items-center justify-end gap-2 pt-3">
          {info.is_live ? (
            <Button onClick={() => void record()}><Radio aria-hidden /> {t("Kaydı başlat", "Start recording")}</Button>
          ) : (
            <>
              {queueId === null && (
                <Button variant="ghost" disabled={adding || clipBad} onClick={() => void download(1)}><Clock aria-hidden /> {t("Sonra indir", "Download later")}</Button>
              )}
              <Button disabled={adding || clipBad || stale} onClick={() => void download(queueId)}>
                {adding ? <Loader2 className="animate-spin" aria-hidden /> : <Download aria-hidden />}
                {queueId === null ? t("İndir", "Download") : t("Sıraya ekle", "Add to queue")}
              </Button>
            </>
          )}
        </div>
      )}
    </div>
  );
}

/** Oturum isteyen videolar: girişin yapıldığı tarayıcı. Çerezler saklanmaz, yalnızca indirirken okunur. */
function Cookies({ prefs, savePrefs, profile, setProfile }: { prefs: VideoPreferences; savePrefs: (p: Partial<VideoPreferences>) => void; profile: string; setProfile: (v: string) => void }) {
  return (
    <div className="grid gap-1.5">
      <div className="grid grid-cols-2 gap-3">
        <label className="grid gap-1 text-xs">
          <span className="text-muted-foreground">{t("Oturum açık olan tarayıcı", "Browser where you're signed in")}</span>
          <select value={prefs.cookie_browser ?? ""} onChange={(e) => savePrefs({ cookie_browser: e.target.value || null })} className={small}>
            <option value="">{t("Kullanma", "Don't use")}</option>
            {COOKIE_BROWSERS.map(([id, name]) => (
              <option key={id} value={id}>{name}</option>
            ))}
          </select>
        </label>
        {prefs.cookie_browser && (
          <label className="grid gap-1 text-xs">
            <span className="text-muted-foreground">{t("Tarayıcı profili (isteğe bağlı)", "Browser profile (optional)")}</span>
            <input value={profile} onChange={(e) => setProfile(e.target.value)} onBlur={() => savePrefs({ cookie_profile: profile.trim() || null })} placeholder="Default" className={small} />
          </label>
        )}
      </div>
      <p className="text-11 text-muted-foreground">{t("Yalnızca giriş isteyen videolar için. Çerezler indirme sırasında okunur, Akış'ta saklanmaz.", "Only for videos that need sign-in. Cookies are read while downloading and never stored in Akış.")}</p>
    </div>
  );
}
