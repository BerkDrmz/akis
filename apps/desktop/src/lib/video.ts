import type { VideoFormat, VideoInfo, VideoSpec } from "@/lib/mediaTypes";
import { t } from "@/lib/i18n";

/** Oynatma listesi ya da kanal adresi (`video_run::looks_like_playlist_url`). */
export function isPlaylistUrl(raw: string): boolean {
  try {
    const u = new URL(raw.trim());
    const h = u.hostname.toLowerCase();
    if (h !== "youtube.com" && !h.endsWith(".youtube.com")) return false;
    return u.pathname === "/playlist" || /^\/(@|channel\/|c\/|user\/)/.test(u.pathname);
  } catch {
    return false;
  }
}

/** Pencerede sunulan kalite: `best`, yükseklik ya da `audio`. */
export type Quality = "best" | "audio" | `${number}`;

export interface QualityOption {
  id: Quality;
  label: string;
  /** Boyutun önündeki kısa bilgi. */
  note?: string;
  /** Beklenen boyut (bayt); bilinmiyorsa `null`. */
  size: number | null;
  height: number | null;
}

/** Dikey videoda da "1080p" kısa kenardır (yt-dlp `res` ile aynı). */
const res = (f: VideoFormat) => (f.width && f.height ? Math.min(f.width, f.height) : (f.height ?? 0));

/** Çekirdeğin seçimiyle aynı sıra: çözünürlük, kare hızı, MP4, doğrudan dosya (akış değil), H.264, sonra bit hızı. */
function pick(list: VideoFormat[]): VideoFormat | null {
  const h264 = (f: VideoFormat) => (f.vcodec?.startsWith("avc1") ? 1 : 0);
  const mp4 = (f: VideoFormat) => (f.ext === "mp4" ? 1 : 0);
  const direct = (f: VideoFormat) => (f.protocol.includes("m3u8") ? 0 : 1);
  return [...list].sort((a, b) => res(b) - res(a) || (b.fps ?? 0) - (a.fps ?? 0) || mp4(b) - mp4(a) || direct(b) - direct(a) || h264(b) - h264(a) || (b.tbr_kbps ?? 0) - (a.tbr_kbps ?? 0))[0] ?? null;
}

export function bestAudio(info: VideoInfo): VideoFormat | null {
  const every = info.formats.filter((f) => f.audio_only);
  // Çok kanallı izler yalnızca başka ses yoksa.
  const stereo = every.filter((f) => (f.audio_channels ?? 2) <= 2);
  const audio = stereo.length ? stereo : every;
  const aac = audio.filter((f) => f.ext === "m4a");
  return [...(aac.length ? aac : audio)].sort((a, b) => (b.tbr_kbps ?? 0) - (a.tbr_kbps ?? 0))[0] ?? null;
}

/** Bir biçimin sesiyle birlikte boyutu. */
export function sizeWithAudio(info: VideoInfo, f: VideoFormat | null): number | null {
  if (!f?.filesize) return null;
  return f.filesize + (f.video_only ? (bestAudio(info)?.filesize ?? 0) : 0);
}

const STEPS = [2160, 1440, 1080, 720, 480, 360];

/** Videonun gerçekten sunduğu kaliteler; en iyisi başta, yalnızca ses sonda. */
export function qualityOptions(info: VideoInfo, canMerge: boolean): QualityOption[] {
  const video = info.formats.filter((f) => !f.audio_only && (canMerge || !f.video_only));
  const out: QualityOption[] = [];
  const top = pick(video);
  const topRes = top ? res(top) : 0;
  if (top) out.push({ id: "best", label: t("En iyi", "Best"), note: topRes ? `${topRes}p` : undefined, size: sizeWithAudio(info, top), height: topRes || null });
  else if (!info.formats.length) out.push({ id: "best", label: t("En iyi", "Best"), size: null, height: null });
  for (const h of STEPS) {
    if (h >= topRes || !video.some((f) => res(f) === h)) continue;
    const f = pick(video.filter((x) => res(x) <= h));
    out.push({ id: `${h}`, label: `${h}p`, size: sizeWithAudio(info, f), height: h });
  }
  const audio = bestAudio(info);
  if (audio || top) out.push({ id: "audio", label: t("Yalnızca ses", "Audio only"), size: audio?.filesize ?? null, height: null });
  return out;
}

/** Kayıtlı tercih bu videoda yoksa altındaki en yakın kalite. */
export function defaultQuality(options: QualityOption[], saved: string | null | undefined): Quality {
  const want = saved || "1080";
  if (options.some((o) => o.id === want)) return want as Quality;
  const h = Number(want);
  if (Number.isFinite(h)) {
    const top = options.find((o) => o.id === "best");
    if (top && (top.height ?? 0) <= h) return "best";
    const below = options.find((o) => o.id !== "best" && o.height !== null && o.height <= h);
    if (below) return below.id;
  }
  return options[0]?.id ?? "best";
}

/** Aracın kısa adı. */
export const toolName = (x: { kind: string; name: string } | undefined) => (x?.kind === "js_runtime" ? "Deno" : (x?.name ?? ""));

/** Listedeki kaydın kalite etiketi. */
export function specLabel(v: VideoSpec): string {
  if (v.audio_only) return t("Yalnızca ses", "Audio only");
  if (v.format_id) return t("Elle seçildi", "Chosen manually");
  return v.max_height ? t(`En çok ${v.max_height}p`, `Up to ${v.max_height}p`) : t("En iyi", "Best");
}
