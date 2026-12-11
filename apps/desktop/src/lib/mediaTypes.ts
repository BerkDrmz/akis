/** M6: Video, ses, canlı yayın ve yardımcı araç tipleri (I01–I14). */

export type ToolKind = "yt_dlp" | "ffmpeg" | "ffprobe" | "gallery_dl" | "js_runtime";

export interface ToolsConfig {
  custom_paths: Partial<Record<ToolKind, string>>;
  yt_dlp_config_path: string | null;
  auto_update: boolean;
  skip_update_on_metered: boolean;
}

export interface ToolStatus {
  kind: ToolKind;
  name: string;
  path: string | null;
  source: "custom" | "managed" | "system" | "missing" | string;
  version: string | null;
  can_rollback: boolean;
  in_use: boolean;
}

export type AudioOutputFormat =
  | "original"
  | "mp3_vbr"
  | "mp3_320"
  | "mp3_256"
  | "mp3_192"
  | "mp3_128"
  | "opus_copy"
  | "flac";

export type ClipMode = "fast_keyframe" | "exact_reencode";

export interface VideoPreferences {
  default_audio_lang: string | null;
  prefer_compatible_h264: boolean;
  cookie_browser: string | null;
  cookie_profile: string | null;
  ua_verified_at: number;
}

export interface VideoFormat {
  format_id: string;
  ext: string;
  width: number | null;
  height: number | null;
  fps: number | null;
  vcodec: string | null;
  acodec: string | null;
  hdr: boolean;
  filesize: number | null;
  filesize_estimated: boolean;
  language: string | null;
  tbr_kbps: number | null;
  protocol: string;
  direct_url: string | null;
  compatible_h264_aac: boolean;
  audio_only: boolean;
  video_only: boolean;
}

export interface SubtitleTrack {
  lang: string;
  name: string | null;
  automatic: boolean;
  url: string | null;
  ext: string;
}

export interface VideoChapter {
  index: number;
  title: string;
  start_secs: number;
  end_secs: number;
}

export interface VideoInfo {
  id: string;
  url: string;
  title: string;
  safe_title: string;
  uploader: string | null;
  duration_secs: number | null;
  thumbnail: string | null;
  is_live: boolean;
  drm_protected: boolean;
  formats: VideoFormat[];
  audio_languages: string[];
  subtitles: SubtitleTrack[];
  subtitle_count_warning: boolean;
  chapters: VideoChapter[];
  used_ua: string | null;
}

export interface PlaylistEntry {
  index: number;
  id: string;
  title: string;
  url: string;
  duration_secs: number | null;
  uploader: string | null;
}

export interface PlaylistPage {
  title: string;
  start_index: number;
  total_count: number | null;
  has_more: boolean;
  entries: PlaylistEntry[];
}

export interface VideoDownloadRequest {
  url: string;
  dir?: string | null;
  format_id?: string | null;
  audio_only?: AudioOutputFormat | null;
  audio_lang?: string | null;
  embed_thumbnail?: boolean;
  subtitle_langs?: string[];
  embed_subtitles?: boolean;
  embed_chapters?: boolean;
  split_chapters?: boolean;
  clip_start_secs?: number | null;
  clip_end_secs?: number | null;
  clip_mode?: ClipMode | null;
  cookies_header?: string | null;
  cookie_browser?: string | null;
  cookie_profile?: string | null;
}

export interface StreamDownloadOutcome {
  path: string;
  segments_total: number;
  segments_downloaded: number;
  bytes_written: number;
}

export interface LiveRecordOutcome {
  path: string;
  kept_ts_fallback: boolean;
  segments_recorded: number;
  duration_secs: number | null;
}

export interface ActiveLiveRecording {
  id: number;
  url: string;
  title: string;
  started_at: number;
}

export interface LiveFinishedEvent {
  id: number;
  title: string;
  outcome: LiveRecordOutcome | null;
  error: string | null;
}

/** M6: Resim galerileri tipleri (J01–J02). */
export type GalleryStatus = "idle" | "running" | "stopped" | "done" | "failed";

export interface GalleryRecord {
  id: number;
  url: string;
  site: string;
  title: string;
  dir: string;
  max_files: number | null;
  seen_urls: string[];
  downloaded_count: number;
  total_known: number;
  status: GalleryStatus;
  last_error: string | null;
  created_at: number;
  updated_at: number;
}

export interface GalleryStartRequest {
  url: string;
  title?: string | null;
  dir?: string | null;
  max_files?: number | null;
}

export interface GalleryRunOutcome {
  record: GalleryRecord;
  newly_downloaded: number;
  skipped_existing: number;
  stopped_early: boolean;
}

/** M6: Uzaktan kontrol ve Cihaza Gönder tipleri (N01, N03). */
export interface RemoteConfig {
  enabled: boolean;
  listen_addr: string;
  port: number;
  device_name: string;
  store_restricted: boolean;
}

export interface PairedDeviceView {
  id: string;
  name: string;
  paired_at: number;
  last_seen: number;
}

export interface RemotePeer {
  id: string;
  name: string;
  base_url: string;
  fingerprint: string;
  paired_at: number;
}

export interface DiscoveryState {
  service_type: string;
  ephemeral_id: string;
  active: boolean;
  active_until: number;
}

export interface PairingCodeInfo {
  code: string;
  expires_at: number;
  qr_uri: string;
  fingerprint: string;
  port: number;
}

export interface RemoteStatus {
  config: RemoteConfig;
  running: boolean;
  listen_addr: string | null;
  fingerprint: string;
  devices: PairedDeviceView[];
  peers: RemotePeer[];
  discovery: DiscoveryState | null;
}

export interface SendOutcome {
  mode: string;
  remote_id: string | null;
  bytes_sent: number;
  sha256: string | null;
}

export type UrlTargetKind = "magnet" | "gallery" | "video" | "web_page" | "direct_file";
