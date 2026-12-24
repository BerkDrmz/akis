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
  /** Akış bu aracı resmî kaynağından indirip güncelleyebilir (yt-dlp, Deno, FFmpeg). */
  updatable: boolean;
  /** Resmî kaynak yoksa önerilen kurulum komutu. */
  hint: string | null;
}

/** Süren kurulum: inen ve toplam bayt. */
export interface ToolInstall {
  kind: ToolKind;
  done: number;
  total: number | null;
}

export interface ToolUpdate {
  kind: ToolKind;
  outcome: "installed" | "updated" | "up_to_date";
  path: string;
  version: string | null;
  sha256: string;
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
  /** Ses dilini kullanıcı seçti (yoksa özgün ses iner). */
  audio_lang_chosen: boolean;
  /** Son seçilen kalite: `best`, yükseklik (`1080`) ya da `audio`. */
  quality: string | null;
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
  audio_channels: number | null;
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
  max_height?: number | null;
  compatible?: boolean;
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

/** İndirme kaydındaki video seçimleri (`video_run::VideoSpec`). */
export interface VideoSpec {
  max_height?: number;
  format_id?: string;
  audio_only?: AudioOutputFormat;
}

/** Video komutlarının hatası: arayüz dilinde başlık ve açıklama, altında ham ayrıntı. */
export interface VideoError {
  message: string;
  code: string | null;
  title: string;
  why: string;
  raw: string | null;
}

export interface StreamDownloadOutcome {
  path: string;
  segments_total: number;
  segments_downloaded: number;
  bytes_written: number;
  /** Ses ayrı akıştaysa ve birleştirilemediyse ses dosyası. */
  audio_path?: string | null;
  /** Kullanıcıya gösterilecek uyarılar (ör. ses ayrı kaldı). */
  notes?: string[];
}

export interface LiveRecordOutcome {
  path: string;
  kept_ts_fallback: boolean;
  segments_recorded: number;
  segments_skipped?: number;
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

/** §13 #11–#13: Kural motoru, bildirim kanalları ve antivirüs tipleri. */
export interface PipelineCondition {
  host: string | null;
  extensions: string[];
  min_bytes: number | null;
  max_bytes: number | null;
  category: string | null;
  source_contains: string | null;
  url_regex: string | null;
  start_hour: number | null;
  end_hour: number | null;
}

export type PipelineAction =
  | { kind: "verify_checksum" }
  | { kind: "scan_antivirus" }
  | { kind: "extract_archive"; trash_after: boolean }
  | { kind: "rename_move"; dest_dir: string; name_template: string | null }
  | { kind: "notify"; channel_id: string; message_template: string | null }
  | { kind: "run_script"; program: string; args: string[]; approved: boolean; timeout_secs: number }
  /** #29: işlem hattı eklentisi biten dosyaya aynı klasörde yeni ad önerir. */
  | { kind: "plugin"; id: string };

export interface PipelineRule {
  id: string;
  name: string;
  enabled: boolean;
  condition: PipelineCondition;
  actions: PipelineAction[];
}

export type NotifyChannelKind = "webhook" | "ntfy" | "telegram" | "discord" | "smtp";

export interface NotifyChannel {
  id: string;
  name: string;
  kind: NotifyChannelKind;
  endpoint: string;
  target: string | null;
  has_secret: boolean;
  /** SMTP gönderen adresi; parola varsa oturum açma kullanıcı adı. */
  sender?: string | null;
}

export interface AntivirusConfig {
  enabled: boolean;
  custom_scanner_path: string | null;
  extra_args: string[];
  quarantine_infected: boolean;
}

export interface AvScanReport {
  verdict: "clean" | "infected" | "unavailable" | "error";
  scanner: string;
  detail: string;
}

export interface PipelineStepResult {
  action: string;
  ok: boolean;
  dry_run: boolean;
  detail: string;
}

export interface PipelineRunReport {
  rule_id: string;
  rule_name: string;
  matched: boolean;
  steps: PipelineStepResult[];
}

export interface PipelineLogEntry {
  at: number;
  download_id: number;
  file_name: string;
  rule_name: string;
  action: string;
  ok: boolean;
  detail: string;
}

export interface PipelineStateSnapshot {
  rules: PipelineRule[];
  channels: NotifyChannel[];
  antivirus: AntivirusConfig;
  detected_scanner: string | null;
  logs: PipelineLogEntry[];
}

/** §13 #18–#19: İçerik kopyası ve yan dosya özet/imza tipleri. */
export interface ContentDuplicate {
  other_id: number;
  other_name: string;
  other_url: string;
  other_path: string;
  sha256: string;
  same_url: boolean;
}

export interface SidecarDiscoveryReport {
  actual_sha256: string;
  checksum_source_url: string | null;
  expected_sha256: string | null;
  checksum_matched: boolean | null;
  signature_url: string | null;
  signature_status: "not_found" | "found_unverified" | "verified" | "failed";
  detail: string;
}

/** §13 #20–#21: İstatistik paneli ve olay zaman çizelgesi tipleri. */
export type StatsWindow = "day" | "week" | "month" | "all";

export interface HostStat {
  host: string;
  downloads: number;
  completed: number;
  failed: number;
  bytes: number;
  avg_bps: number;
}

export interface CategoryStat {
  category: string;
  count: number;
  bytes: number;
}

export interface StatsSummary {
  window: StatsWindow;
  total_downloads: number;
  completed: number;
  failed: number;
  active: number;
  success_rate_pct: number;
  total_bytes: number;
  total_active_secs: number;
  avg_bps: number;
  fastest_hosts: HostStat[];
  slowest_hosts: HostStat[];
  top_hosts_by_bytes: HostStat[];
  categories: CategoryStat[];
}

export interface TimelineEvent {
  at: number;
  kind: string;
  detail: string | null;
  source: "core" | "pipeline" | string;
  tone: "good" | "warn" | "info" | string;
  delta_ms: number | null;
}

/** §13 #15 & #30: Ölçülü bağlantı ve başka yöneticiden içe aktarma tipleri. */
export type MeteredPolicy =
  | { mode: "allow_all" }
  | { mode: "pause_all" }
  | { mode: "small_files_only"; max_mb: number };

export interface MeteredConfig {
  policy: MeteredPolicy;
  skip_helper_updates: boolean;
  manual_override: boolean | null;
}

export interface MeteredStatus {
  is_metered: boolean;
  source: string;
  reason: string;
}

export interface ManagerImportBatch {
  source: "aria2_session" | "j_downloader_crawljob" | "motrix_json" | "browser_history" | string;
  tasks: { url: string; name: string | null; dir: string | null; package: string | null }[];
  skipped: number;
}

export interface ImportIssue {
  kind: "unsupported_url" | "missing_url" | "limit_reached" | "filename_ignored";
  detail: string;
}

/** `import_manager_file` sonucu: toplu iş + eklenen / eklenemeyen sayılar ve seçili dilde nedenler. */
export interface ManagerImportReport extends ManagerImportBatch {
  issues: ImportIssue[];
  added: number;
  failed: number;
  dir_fallbacks: number;
  default_dir: string;
  problems: string[];
}
