import { Channel, invoke } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import { applyLanguage } from "@/lib/i18n";
import type {
  ActiveLiveRecording,
  AntivirusConfig,
  AvScanReport,
  ContentDuplicate,
  DiscoveryState,
  GallerySpec,
  GalleryStartRequest,
  LiveFinishedEvent,
  ManagerImportReport,
  MeteredConfig,
  MeteredStatus,
  NotifyChannel,
  PairingCodeInfo,
  PipelineRule,
  PipelineRunReport,
  PipelineStateSnapshot,
  PlaylistPage,
  RemoteConfig,
  RemoteStatus,
  SendOutcome,
  SidecarDiscoveryReport,
  StatsSummary,
  StatsWindow,
  StreamDownloadOutcome,
  TimelineEvent,
  ToolKind,
  ToolsConfig,
  ToolStatus,
  ToolInstall,
  ToolUpdate,
  UrlTargetKind,
  VideoDownloadRequest,
  VideoInfo,
  VideoPreferences,
  VideoSpec,
} from "@/lib/mediaTypes";
export * from "@/lib/mediaTypes";

export type Status = "queued" | "running" | "paused" | "done" | "failed";

/** Oturum açılışında başlatma (P01); durum işletim sisteminden okunur. */
export type LoginItem = { state: "on" | "off" | "needs_approval" } | { state: "unavailable"; reason: string };

/** `akis_core::explain::Code`. */
export type ErrorCode =
  | "bad_url" | "insecure" | "auth" | "forbidden" | "not_found" | "proxy_auth" | "rate_limited" | "server" | "http"
  | "bad_range" | "changed" | "link_mismatch" | "link_expired" | "checksum" | "cert" | "cert_time" | "proxy" | "interface"
  | "dns" | "dns_temp" | "timeout" | "conn_refused" | "conn_reset" | "offline" | "stalled" | "network"
  | "disk_full" | "permission" | "bad_path" | "disk"
  | "video_tool" | "video_login" | "video_unavailable" | "video_unsupported" | "video_failed"
  | "gallery_tool" | "gallery_login" | "gallery_empty" | "gallery_partial" | "gallery_failed" | "unknown";

/** `akis_core::explain::Fix`: arayüz her birini bir eyleme bağlar. */
export type FixKind = "retry" | "new_link" | "sign_in" | "connection_settings" | "certificate" | "clock" | "network_settings" | "restart" | "relocate" | "reveal_folder" | "diagnose" | "allow_site" | "video_tools" | "video_options" | "gallery_options";

export interface FixAction {
  kind: FixKind;
  label: string;
}

export interface Explanation {
  code: ErrorCode;
  title: string;
  why: string;
  fixes: FixAction[];
  network: boolean;
}

export type StepState = "running" | "ok" | "warn" | "fail" | "skip";

/** Ağ teşhisinin bir adımı (`manager::Step`). */
export interface DiagnoseStep {
  id: "route" | "proxy" | "dns" | "connect" | "tls" | "inspect" | "clock" | "http";
  label: string;
  state: StepState;
  detail: string;
  fix: FixAction | null;
}

/** `akis_core::state::Record` ile aynı biçim. */
export interface Record {
  id: number;
  url: string;
  dir: string;
  name: string | null;
  status: Status;
  size: number | null;
  downloaded: number;
  connections: number;
  expected_sha256: string | null;
  sha256: string | null;
  path: string | null;
  error: string | null;
  /** Hata açıklayıcının kodu (`explain::Code`); bilgi iletilerinde yok. */
  error_code: ErrorCode | null;
  created_at: number;
  updated_at: number;
  finished_at: number | null;
  settings: DownloadSettings;
  /** Bağlantının süresi dolmuş görünüyor; yeni adres bekleniyor. */
  needs_link: boolean;
  queue_id: number | null;
  queue_pos: number | null;
  category: string | null;
  note: string | null;
  /** Tamamlanmış ama dosya diskte yok. */
  missing: boolean;
  /** Doğrulanan özetler: sunucunun bildirdikleri ve kullanıcının yapıştırdıkları. */
  checks: Check[];
  /** Sürerken verilen ad; bitince uygulanır. */
  pending_name: string | null;
  /** Yeniden indirmede değiştirilecek eski dosya. */
  replaces: string | null;
  /** Son denemenin başladığı an (ms). */
  started_at: number | null;
  /** İndirmede geçen süre (ms; süren deneme hariç). */
  active_ms: number;
}

/** Bitmiş dosyanın diskteki durumu ve küçük resmi (B05). */
export interface FileView {
  exists: boolean;
  modified: number | null;
  /** `data:` adresi. */
  thumbnail: string | null;
}

/** İndirilirken önizleme (B07): açılan dosya ya da yarım dosyanın başının kopyası. */
export interface Preview {
  path: string;
  bytes: number;
  total: number | null;
  complete: boolean;
}

/** Önizleme için gereken en az kesintisiz baş (`MIN_PREVIEW`). */
export const MIN_PREVIEW = 512 * 1024;

export type Algo = "md5" | "sha1" | "sha256" | "sha512" | "crc32";
export const ALGOS: { id: Algo; label: string }[] = [
  { id: "md5", label: "MD5" },
  { id: "sha1", label: "SHA-1" },
  { id: "sha256", label: "SHA-256" },
  { id: "sha512", label: "SHA-512" },
  { id: "crc32", label: "CRC32" },
];
export const algoLabel = (a: Algo) => ALGOS.find((x) => x.id === a)?.label ?? a;

export interface Check {
  algo: Algo;
  expected: string;
  source: "server" | "user";
  ok: boolean;
}

export interface Sum {
  algo: Algo;
  label: string;
  value: string;
}

export interface LogEntry {
  at: number;
  kind: string;
  detail: string | null;
}

export type DoubleClick = "open" | "folder" | "properties";
/** Silmeden önce sor (P02): yalnızca dosyalar çöpe atılırken, her zaman ya da hiç. */
export type ConfirmDelete = "files" | "always" | "never";

export const MAIN_QUEUE = 1;

/** `akis_core::state::Queue` ile aynı biçim. */
export interface Queue {
  id: number;
  name: string;
  kind: "main" | "sync" | "user";
  max_active: number;
  running: boolean;
  schedule: Schedule;
  /** Sonraki zamanlanmış başlatma / durdurma (Unix ms). */
  next_start: number | null;
  next_stop: number | null;
}

/** `akis_core::schedule` ile aynı biçim (E03–E05). */
export type Repeat = { kind: "once"; date: string } | { kind: "daily" } | { kind: "days"; days: number[] };
export interface Trigger {
  /** Gece yarısından beri dakika. */
  at: number;
  repeat: Repeat;
}
export type AfterQueue =
  | { kind: "nothing" }
  | { kind: "open"; path: string }
  | { kind: "quit" }
  | { kind: "sleep" }
  | { kind: "hibernate" }
  | { kind: "shutdown" };
export interface Schedule {
  on_launch: boolean;
  start: Trigger | null;
  stop: Trigger | null;
  retries: number;
  keep_awake: boolean;
  when_done: AfterQueue;
}
export const emptySchedule = (): Schedule => ({ on_launch: false, start: null, stop: null, retries: 0, keep_awake: false, when_done: { kind: "nothing" } });

/** Kuyruk ya da tek indirme bitince geri sayımla bekleyen iş (E05, C04). */
export interface AfterPending {
  queue: string;
  is_download?: boolean;
  action: AfterQueue;
  deadline_ms: number;
}

/** `akis_core::categories::Category` ile aynı biçim. */
export interface Category {
  id: string;
  name: string;
  extensions: string[];
  sites: string[];
  dir: string | null;
  builtin: boolean;
}

export type DuplicatePolicy = "ask" | "number" | "replace" | "reuse";

/** `add` hatası: yinelenen bağlantıda var olan kayıt da gelir. */
export interface AddError {
  message: string;
  duplicate: Record | null;
  /** H01/H02: Bağlantıyı çözen site modülü ya da Debrid hesabı. */
  resolved_by?: string | null;
}

export const isAddError = (e: unknown): e is AddError => typeof e === "object" && e !== null && "message" in e;
export const errorText = (e: unknown) => (isAddError(e) ? e.message : String(e));

/** Kural veya indirme için proxy seçimi; `null` = genel ağ ayarı. */
export type RuleProxy = { mode: "direct" } | { mode: "manual"; url: string } | null;

/** `akis_core::rules::DownloadSettings` ile aynı biçim. */
export interface DownloadSettings {
  connections: number | null;
  user_agent: string | null;
  headers: [string, string][];
  proxy: RuleProxy;
  mirrors: string[];
  /** Video sayfası: yt-dlp ile bu seçimlerle iner. */
  video?: VideoSpec;
  /** Resim galerisi: gallery-dl listeler, resimler kendi klasörüne iner. */
  gallery?: GallerySpec;
  /** Baştan sona sırayla indir (indirilirken önizleme için). */
  sequential?: boolean;
  /** FTP'de pasif kip kapalı: veri bağlantısını sunucu açar (proxy ile çalışmaz). */
  ftp_active?: boolean;
  /** Gizli pencereden geldi (B16): listede kalır, çerezleri kaydedilmez. */
  private?: boolean;
}

/** `akis_core::rules::SiteRule` ile aynı biçim. */
export interface SiteRule {
  site: string;
  user_agent: string | null;
  headers: [string, string][];
  connections: number | null;
  proxy: RuleProxy;
  trusted_certs: string[];
  /** Yalnızca bu sitede şifresiz HTTP (genel ayar kapalıyken de). */
  allow_http?: boolean;
}

export type Language = "system" | "tr" | "en";

export interface Preferences {
  connections: number;
  /** Hız artıyorsa bağlantı sayısı kendiliğinden artar. */
  auto_connections: boolean;
  allow_more_connections: boolean;
  ignore_mtime: boolean;
  duplicates: DuplicatePolicy;
  category_folders: boolean;
  /** Son seçilen klasör kategorinin klasörü olsun (F02). */
  remember_category_folder: boolean;
  close_to_tray: boolean;
  notify_done: boolean;
  notify_failed: boolean;
  notify_queue: boolean;
  user_agent: UaMode;
  /** Eklerken dosya bilgisi penceresi (A05). */
  file_info: boolean;
  /** Panodaki dosya bağlantılarını öner (A08, varsayılan kapalı). */
  watch_clipboard: boolean;
  /** Listede çift tıklayınca. */
  double_click: DoubleClick;
  /** Liste sütunları: sıra, görünürlük, genişlik (B02). Boşsa varsayılan. */
  columns: ColumnPref[];
  /** macOS: pencere kapalıyken Dock simgesini gizle (P01). */
  minimize_to_tray: boolean;
  hide_dock: boolean;
  /** Pencereyi göster/gizle genel kısayolu, ör. "Alt+Shift+KeyD"; yalnızca setToggleShortcut değiştirir. */
  toggle_shortcut: string | null;
  /** Silme onayı (P02). */
  confirm_delete: ConfirmDelete;
  /** Açılışta ve günde bir güncelleme denetimi (P06). */
  check_updates: boolean;
  /** İnen dosyaya internetten gelme işareti (F04, varsayılan açık). */
  mark_origin: boolean;
  /** Dosya tarihi sunucunun bildirdiği tarih (F03, varsayılan kapalı). */
  server_time: boolean;
  /** Arayüz dili; "system": sistem dili Türkçeyse Türkçe, değilse İngilizce. */
  language: Language;
  /** Şifresiz HTTP/FTP'ye izin (varsayılan kapalı). */
  allow_insecure_http: boolean;
  /** Gelişmiş özellikler menülerde görünsün (Sadeleştirme Aşama 5, varsayılan kapalı). */
  show_advanced: boolean;
}

/** Güncelleme durumu (P06). */
export type UpdateInstall = { mode: "auto" } | { mode: "manual"; reason: string };
/** Çökme, panik ve donma raporları (P07); yalnızca bu bilgisayarda durur. */
export type CrashReport = { id: string; kind: "crash" | "hang" | "panic"; time: string; dump_bytes: number | null; new: boolean };
export type CrashReports = { reports: CrashReport[]; can_send: boolean; logs: boolean };

/** Bu açılışın çizim yolu (P08). */
export type RenderInfo = {
  software: boolean;
  reason: "user" | "no_gpu" | "fallback" | null;
  /** Kayıtlı tercih (bir sonraki açılış için). */
  hardware: boolean;
  /** Kapalılığın sebebi çizilemeyen açılışlar. */
  fallback: boolean;
  restart_needed: boolean;
  /** WebView'in grafik kartı kullanımı kapatılabilir mi (macOS'ta hayır). */
  can_disable: boolean;
  renderer: string | null;
};

export type UpdateStatus =
  | { state: "unavailable"; reason: string }
  | { state: "idle" }
  | { state: "checking" }
  | { state: "current"; version: string; checked_at: number }
  | { state: "available"; version: string; current: string; notes: string | null; install: UpdateInstall }
  | { state: "downloading"; version: string; done: number; total: number | null }
  | { state: "restarting"; version: string }
  | { state: "failed"; message: string };

/** Menü çubuğu ve Yardım düğmesi eylemleri (P12). */
export type MenuAction = "about" | "general" | "sidebar" | "drop_target" | "mini" | "guide" | "recipes" | "shortcuts" | "troubleshoot" | "report" | "updates";

/** Bağlantı Toplayıcı (G01–G08, `grabber.rs`). */
export type PackageKind =
  | "archive"
  | "folder"
  | "page"
  | "hugging_face"
  | "github_release"
  | "google_drive"
  | "click_n_load"
  | "misc";

export type LinkStatus = "unchecked" | "online" | "offline" | "login_required" | "busy";

export interface GrabItem {
  url: string;
  name: string;
  size: number | null;
  sha256: string | null;
  status: LinkStatus;
  is_html: boolean;
  checked: boolean;
  package_hint: string | null;
  package_kind: PackageKind | null;
}

export interface GrabPackage {
  id: string;
  name: string;
  kind: PackageKind;
  items: GrabItem[];
  note: string | null;
}

export interface GrabResult {
  packages: GrabPackage[];
  notices: string[];
}

export interface GrabOptions {
  depth?: number;
  extensions?: string[];
  hf_token?: string | null;
  drive_cookie?: string | null;
}

export interface GrabCheck {
  status: LinkStatus;
  size: number | null;
  is_html: boolean;
}

export interface GrabPackageSubmit {
  name: string;
  dir: string | null;
  use_category_folders: boolean;
  archive_password: string | null;
  extract_after: boolean;
  trash_archives: boolean;
  items: { url: string; name: string | null; sha256: string | null }[];
}

export interface GrabAddSummary {
  added: number;
  skipped: number;
  errors: string[];
}

/** Otomasyon, aria2 JSON-RPC ve MCP (M03, M04, M05). */
export interface AutomationApiConfig {
  enabled: boolean;
  port: number;
}

export interface Aria2Config {
  enabled: boolean;
  port: number;
  allow_lan: boolean;
}

export interface AutomationStatus {
  api: AutomationApiConfig;
  api_running: boolean;
  api_error: string | null;
  api_token: string;
  aria2: Aria2Config;
  aria2_running: boolean;
  aria2_error: string | null;
  aria2_secret: string;
  cli_path: string;
}

/** BitTorrent ve RSS (K01–K08, `torrent.rs`, `torrent_rss.rs`). */
export type TorrentState = "downloading" | "seeding" | "paused" | "checking" | "done" | "error";

/** Dosya önceliği: yüksekler önce, düşükler en son iner. */
export type FilePriority = "low" | "normal" | "high";

/** İzlenen klasörün bu oturumdaki durumu (`torrent_watch.rs`). */
export interface TorrentWatchStatus {
  added: number;
  last_added: string | null;
  errors: { file: string; invalid: boolean; message: string }[];
  dir_error: string | null;
}

export interface TorrentFileEntry {
  index: number;
  rel_path: string;
  display_name: string;
  size: number;
  selected: boolean;
  /** Eski kayıtta yoksa "normal". */
  priority?: FilePriority;
  owned_by_akis: boolean;
  completed_bytes: number;
  /** BEP 47 dolgu dosyası: gösterilmez, seçilmez. */
  pad?: boolean;
}

export interface TorrentTracker {
  url: string;
  status: string;
  seeders: number | null;
  leechers: number | null;
  peers: number;
  last_error: string | null;
}

export interface TorrentPeer {
  ip: string;
  port: number;
  client: string;
  down_bps: number;
  up_bps: number;
  progress: number;
  /** "TCP", "uTP", WebSeed için "HTTP"; bağlanılmamış eşte boş. */
  transport?: string;
}

export interface TorrentRecord {
  id: number;
  info_hash: string;
  info_hash_v2: string | null;
  name: string;
  save_dir: string;
  no_outer_folder: boolean;
  use_existing_files: boolean;
  sequential: boolean;
  state: TorrentState;
  total_size: number;
  downloaded_bytes: number;
  uploaded_bytes: number;
  seeding_secs: number;
  piece_length: number;
  piece_count: number;
  pieces_have: boolean[];
  files: TorrentFileEntry[];
  trackers: TorrentTracker[];
  peers: TorrentPeer[];
  is_multi_file: boolean;
  error: string | null;
  added_at: number;
  /** Gizli torrent: DHT ve eş değişimi kullanılmaz. */
  private?: boolean;
  /** Anlık hız (bayt/sn); yalnızca motor çalışırken dolu. */
  down_bps?: number;
  up_bps?: number;
  /** BEP 19 WebSeed adresleri (HTTP aynaları). */
  web_seeds?: string[];
}

export interface TorrentAddOptions {
  save_dir?: string | null;
  no_outer_folder?: boolean;
  use_existing_files?: boolean;
  start_paused?: boolean;
  sequential?: boolean;
  selected_files?: number[] | null;
}

/** Yönlendiricide port açma (NAT-PMP / PCP) durumu. */
export interface PortMapStatus {
  enabled: boolean;
  active: boolean;
  protocol: string | null;
  gateway: string | null;
  internal_port: number;
  external_port: number | null;
  external_ip: string | null;
  udp: boolean;
  error: string | null;
}

/** #16: S3 uyumlu depolama profili (gizli anahtar anahtar deposunda, burada yok). */
export interface S3Profile {
  endpoint: string;
  region: string;
  access_key: string;
  path_style: boolean;
}

export interface TorrentSettings {
  seed_after_finish: boolean;
  seed_ratio_limit: number | null;
  seed_minutes_limit: number | null;
  global_upload_limit_kib: number | null;
  associate_magnet: boolean;
  associate_torrent: boolean;
  save_torrent_links_as_file: boolean;
  incoming_enabled: boolean;
  upnp_enabled: boolean;
  utp_enabled: boolean;
  dht_enabled: boolean;
  local_peer_discovery: boolean;
  announce_local_network: boolean;
  socks5_proxy: string | null;
  bind_interface: string | null;
  blocklist_path: string | null;
  public_trackers: string[];
  custom_trackers: string[];
  max_open_files: number;
  /** Gelen bağlantı portu (doluysa sonraki 9 port denenir). */
  listen_port?: number;
  /** Buraya atılan .torrent dosyaları kendiliğinden eklenir; boşsa kapalı. */
  watch_dir?: string | null;
  watch_start_paused?: boolean;
}

export type RssMatchMode = "wildcard" | "regex";

export interface RssFeed {
  id: string;
  name: string;
  url: string;
  enabled: boolean;
  last_checked: number | null;
  last_error: string | null;
}

export interface RssRule {
  id: string;
  name: string;
  enabled: boolean;
  include: string;
  exclude: string;
  mode: RssMatchMode;
  episode_filter: string | null;
  dedupe_episodes: boolean;
  save_dir: string | null;
  add_paused: boolean;
  feed_ids: string[];
  seen_keys: string[];
}

export interface RssState {
  feeds: RssFeed[];
  rules: RssRule[];
}

export interface RssPollSummary {
  checked_feeds: number;
  matched_items: number;
  added_torrents: number;
  errors: string[];
}

/** Debrid hesapları ve site modülleri (H01–H02, `hosts.rs`). */
export type DebridProvider = "real_debrid" | "all_debrid" | "premiumize" | "tor_box" | "mega_debrid";

export interface DebridAccount {
  id: string;
  provider: DebridProvider;
  label: string;
  username: string | null;
  enabled: boolean;
  priority: number;
}

export interface DeviceAuthStart {
  provider: DebridProvider;
  user_code: string;
  device_code: string;
  verification_url: string;
  expires_in: number;
  interval: number;
  check_code: string | null;
}

export interface ResolvedLink {
  url: string;
  filename: string | null;
  size: number | null;
  headers: [string, string][];
  resolved_by: string;
  note: string | null;
}

/** Arşiv çıkarma, test ve onarma (G10, `extract.rs`). */
export type ArchiveKind = "zip" | "tar" | "tar_gz" | "tar_xz" | "single_gz" | "single_xz" | "seven_zip" | "rar";
export type ExtractTarget = "subfolder_if_multiple" | "always_subfolder" | "direct";

export interface ArchiveSettings {
  auto_extract: boolean;
  trash_after_extract: boolean;
  auto_test: boolean;
  max_test_bytes: number;
  target: ExtractTarget;
  in_place: boolean;
  seven_zip_path: string | null;
  passwords: string[];
}

export interface ExtractOutcome {
  kind: ArchiveKind;
  output_dir: string;
  extracted_files: number;
  used_password: string | null;
  trashed_archives: string[];
}

export interface DamagedZipEntry {
  name: string;
  local_header_offset: number;
  compressed_size: number;
  uncompressed_size: number;
  expected_crc32: number;
  method: number;
  reason: string;
}

export interface ArchiveTestReport {
  ok: boolean;
  skipped_too_large: boolean;
  kind: ArchiveKind;
  checked_entries: number;
  damaged_entries: DamagedZipEntry[];
  used_password: string | null;
  message: string;
}

export interface ZipRepairReport {
  repaired: number;
  failed: string[];
  total_damaged: number;
}

/** Click'n'Load yerel sunucusu (G09, port 9666). */
export type CnlDecision = "allow" | "block" | "not_now";

export interface CnlStatus {
  enabled: boolean;
  running: boolean;
  port: number;
  error: string | null;
  allowed: string[];
  blocked: string[];
}

export interface CnlSubmission {
  id: number;
  site: string;
  package: string;
  urls: string[];
  dropped_local: number;
  truncated: boolean;
  password: string | null;
}

/** Sesler (O07, `sounds.rs`). */
export type SoundCue = "done" | "failed" | "queue_started" | "queue_stopped";
export interface CueSetting {
  on: boolean;
  file: string | null;
}
export interface Sounds {
  enabled: boolean;
  done: CueSetting;
  failed: CueSetting;
  queue_started: CueSetting;
  queue_stopped: CueSetting;
}

/** Görünüm (O01, `appearance.rs`). */
export type ColorScheme = "system" | "light" | "dark";
export type FontChoice = "system" | "rounded" | "serif" | "mono" | "custom";
export type Appearance = {
  scheme: ColorScheme;
  /** Etkin tema kimliği (O02); hazır temalardan biri ya da kullanıcı teması. */
  theme: string;
  /** Arayüz boyutu, yüzde (100–200). */
  zoom: number;
  font: FontChoice;
  font_name: string;
  /** Yazı boyutu, yüzde (85–140). */
  text: number;
  system_smoothing: boolean;
  reduce_motion: boolean;
};

/** Tema sistemi (O02, `theme.rs`). */
export type ThemeDensity = "compact" | "normal" | "comfortable";
export type ControlStyle = "soft" | "outline" | "solid";
export type IconMode = "outline" | "bold" | "minimal";
export interface ResolvedPalette {
  background: string;
  foreground: string;
  muted: string;
  muted_foreground: string;
  border: string;
  primary: string;
  primary_foreground: string;
  secondary: string;
  secondary_foreground: string;
  accent: string;
  accent_foreground: string;
  destructive: string;
  success: string;
  ring: string;
}
export interface ResolvedMetrics {
  radius: number;
  density: ThemeDensity;
  border_width: number;
}
export interface ResolvedControls {
  style: ControlStyle;
  focus_ring: number;
}
export interface ResolvedTheme {
  id: string;
  name: string;
  name_en: string;
  author: string | null;
  builtin: boolean;
  high_contrast: boolean;
  light: ResolvedPalette;
  dark: ResolvedPalette;
  metrics: ResolvedMetrics;
  controls: ResolvedControls;
  icons: IconMode;
}
export interface ThemeSummary {
  id: string;
  name: string;
  name_en: string;
  author: string | null;
  builtin: boolean;
  high_contrast: boolean;
  light_bg: string;
  light_primary: string;
  light_border: string;
  dark_bg: string;
  dark_primary: string;
  dark_border: string;
}

/** "İndirme tamamlandı" penceresi (C05, `done.rs`). */
export type DoneItem = { id: number; name: string; size: number | null; dir: string; exists: boolean; category: string | null };

/** İlk açılış penceresi (P10). */
export type SetupTool = { id: "yt-dlp" | "ffmpeg" | "gallery-dl" | "js"; name: string; path: string | null; allowed: boolean };
export type SetupBrowser = { id: string; name: string; remind: boolean };
export type SetupInfo = { first_run: boolean; tools: SetupTool[]; browsers: SetupBrowser[] };

/** Taşınabilir kip (P04): veriler programın yanındaki `akis-data` klasöründe. */
export interface PortableInfo {
  dir: string | null;
  /** macOS uygulamayı geçici bir yoldan çalıştırıyor; taşınabilir klasör bulunamaz. */
  translocated: boolean;
}

/** Ayar aktarımının özeti (P03). */
export interface SettingsSummary {
  preferences: boolean;
  network: boolean;
  site_rules: number | null;
  categories: number | null;
  appearance?: boolean;
  /** Dışarıda bırakılan ya da uygulanmayan şeyler (Türkçe cümleler). */
  notes: string[];
}

/** İçe aktarılmayı bekleyen ayar metni. */
export interface IncomingSettings {
  text: string;
  summary: SettingsSummary;
}

export interface ColumnPref {
  id: string;
  visible: boolean;
  width: number | null;
}

export type UaMode = { mode: "browser" } | { mode: "akis" } | { mode: "custom"; value: string };

/** `akis_core::download::LinkInfo` */
export interface LinkInfo {
  url: string;
  name: string;
  size: number | null;
  content_type: string | null;
  resumable: boolean;
  protocol: string;
  ttfb_ms: number;
  html: boolean;
}
export interface TargetCheck {
  dir_exists: boolean;
  exists: boolean;
  free: number | null;
  enough: boolean;
  problem: string | null;
}
export interface Inspection {
  info: LinkInfo;
  category: string | null;
  dir: string;
  target: TargetCheck;
  login: string | null;
  duplicate: Record | null;
  /** H01/H02: Bağlantıyı çözen site modülü ya da Debrid hesabı. */
  resolved_by?: string | null;
}
export interface InspectError {
  /** Arayüz dilinde açıklama. */
  message: string;
  login_required: boolean;
  user: string | null;
  /** Bilgi alınamasa da adresten tahmin edilen klasör ve kategori. */
  dir?: string | null;
  category?: string | null;
  /** Eklenip başlarken yeniden denenince geçebilir mi (ret kararlarında hayır). */
  retryable?: boolean;
}
/** ZIP önizleme (A06): arşivdeki bir girdi. */
export interface ZipEntry {
  index: number;
  path: string;
  size: number;
  compressed: number;
  crc32: number;
  dir: boolean;
  encrypted: boolean;
  supported: boolean;
}
/** Adı ya da türü ZIP arşivi gösteriyor mu. */
/** ftp://, ftps://, ftpes:// (ZIP önizlemesi gibi aralık isteğine dayalı işler yalnızca HTTP'de). */
export const isFtp = (url?: string | null) => /^ftp(e?s)?:\/\//i.test(url ?? "");
export const isZip = (name?: string | null, type?: string | null) => /\.zip$/i.test(name ?? "") || /\b(x-)?zip(-compressed)?\b/i.test(type ?? "");
export interface ZipListing {
  url: string;
  size: number;
  entries: ZipEntry[];
}
export interface ZipExtracted {
  index: number;
  path: string;
  size: number;
}
export const isInspectError = (e: unknown): e is InspectError => typeof e === "object" && e !== null && "login_required" in e;
export interface Recent {
  urls: string[];
  dirs: string[];
}
export interface Login {
  origin: string;
  path_prefix?: string | null;
  user: string;
}
export interface Unsupported {
  link: string;
  reason: string;
}
export interface Extracted {
  links: string[];
  unsupported: Unsupported[];
}
export interface ListEntry {
  url: string;
  referer?: string | null;
  user_agent?: string | null;
  cookie?: string | null;
  name?: string | null;
}
export interface ImportedList {
  entries: ListEntry[];
  unsupported: Unsupported[];
}
export interface BulkOptions {
  dir?: string | null;
  queue_id?: number | null;
  start?: boolean;
  keep_duplicates?: boolean;
  category?: string | null;
}
export interface AddSummary {
  added: number[];
  skipped: string[];
  failed: Unsupported[];
}
export interface Wildcard {
  from: string;
  to: string;
  width: number;
}

export interface HostProfile {
  host: string;
  max_connections: number | null;
  ttfb_ms: number | null;
  protocol: string | null;
  ranges: boolean | null;
  backoff_until: number | null;
  backoff_level: number;
  updated_at: number;
  /** Son HTTP indirmesinde görülen CDN (C03). */
  cdn?: string | null;
}

/** Sunucunun yeri (C03). `country` ISO iki harf; CDN varken şirketin kayıt yeridir. */
export interface ServerLocation {
  host: string;
  ip: string | null;
  country: string | null;
  rtt_ms: number | null;
  distance: "local" | "near" | "medium" | "far" | null;
  proxy: string | null;
  cdn: string | null;
  source: string;
}

export interface CertCheck {
  host: string;
  sha256: string;
  valid: boolean;
  error: string | null;
}

/** Dış komuttan (IDM `/d`) gelen, onay bekleyen ekleme. */
export interface Prefill {
  url: string;
  dir: string | null;
  name: string | null;
  queue: boolean;
}

export const emptySettings = (): DownloadSettings => ({ connections: null, user_agent: null, headers: [], proxy: null, mirrors: [] });

/** `Ad: değer` satırları ↔ çiftler. */
export const headersToText = (h: [string, string][]) => h.map(([k, v]) => `${k}: ${v}`).join("\n");
export function headersFromText(t: string): [string, string][] {
  return t
    .split("\n")
    .map((l) => l.trim())
    .filter(Boolean)
    .map((l) => {
      const i = l.indexOf(":");
      return (i > 0 ? [l.slice(0, i).trim(), l.slice(i + 1).trim()] : [l, ""]) as [string, string];
    });
}

/** `akis_core::manager::Event` ile aynı biçim (+ kabuğun `resync` olayı). */
/** Canlı bağlantı satırı (`akis_core::download::LiveConn`, C01). */
export interface LiveConn {
  id: number;
  start: number;
  pos: number;
  end: number;
  bps: number;
}

/** Canlı indirme ayrıntısı (`akis_core::download::LiveDetail`, C01). */
export type Stage = "preparing" | "downloading" | "waiting" | "merging" | "converting";
export interface LiveDetail {
  /** Video işinin adımı; düz indirmede yok. */
  stage?: Stage;
  /** Galeride inen ve bulunan resim sayısı. */
  items?: [number, number];
  resumable: boolean;
  protocol: string;
  done_ranges: [number, number][];
  conns: LiveConn[];
}

/** Tek indirme bitince yapılacak iş (`progress.rs`, C04). */
export interface FileSafety {
  finding: "disguised" | "double_extension" | "broken_signature" | "unsigned" | "signed";
  danger: boolean;
  signer: string | null;
}
export type AfterDownload = "nothing" | "open_file" | "reveal_folder" | "quit" | "sleep" | "hibernate" | "shutdown";

/** İlerleme penceresi ayarları (`progress.rs`, C01, C04). */
export interface ProgressSettings {
  show_on_start: boolean;
  start_minimized: boolean;
  show_details: boolean;
}

/** İlerleme penceresi ilk verisi (`progress.rs`, C01, C04). */
export interface ProgressSnapshot {
  record: Record;
  detail: LiveDetail | null;
  bps: number;
  connections: number;
  settings: ProgressSettings;
  after: AfterDownload;
}

/** Tarayıcı entegrasyonu (M3, `browsers.rs`). */
export type BrowserFamily = "chromium" | "firefox" | "safari";
export type VideoBtnSize = "small" | "medium" | "large" | "auto";
export interface BrowserConfig {
  enabled: boolean;
  paused_browsers: string[];
  extensions: string[];
  min_size_kb: number;
  excluded_sites: string[];
  capture_inline: boolean;
  use_browser_proxy: boolean;
  video_button_size: VideoBtnSize;
  hide_video_fullscreen: boolean;
  video_site_rules: string[];
  extra_chromium_ids: string[];
}
export interface BrowserStatus {
  id: string;
  name: string;
  family: BrowserFamily;
  detected: boolean;
  installed: boolean;
  manifest_path: string | null;
  sandbox_note: string | null;
  /** Uzantı bu tarayıcıdan ses verdiyse sürümü. */
  linked: string | null;
  /** Uzantının yükleneceği tarayıcı sayfası ve klasör. */
  extensions_page: string | null;
  extension_dir: string | null;
}
/** Uzantının pencerede açılmasını istediği iş (`ipc.rs` `InboxItem`). */
export type BrowserInboxItem = { kind: "batch"; urls: string[] } | { kind: "video"; url: string };
export interface DiagCheck {
  id: string;
  label: string;
  ok: boolean;
  detail: string;
}
export interface BrowserDiagnostic {
  checks: DiagCheck[];
  can_repair: boolean;
  host_path: string;
  socket_path: string;
}

/** Yüzen bırakma hedefinden gelen veri (A10, `drop_target.rs`). */
export interface DropPayload {
  text: string | null;
  file: string | null;
}

/** Mini penceredeki torrent satırı (`torrent.rs` `TorrentBrief`): yalnızca seçili dosyalar sayılır. */
export interface TorrentBrief {
  id: number;
  name: string;
  state: TorrentState;
  total: number;
  done: number;
  bps: number;
}

/** Mini pencere (`mini.rs`). */
export interface MiniSnapshot {
  active: Record[];
  active_total: number;
  paused: Record[];
  torrents: TorrentBrief[];
}

export type EngineEvent =
  | { kind: "updated"; record: Record }
  | { kind: "progress"; id: number; downloaded: number; total: number | null; bps: number; connections: number; name: string | null; detail?: LiveDetail | null }
  | { kind: "removed"; id: number }
  | { kind: "queues"; queues: Queue[] }
  | { kind: "queuedone"; id: number; name: string; launched: number; when_done: AfterQueue }
  | { kind: "afterqueue"; pending: AfterPending | null }
  | { kind: "prefill"; request: Prefill }
  | { kind: "notice"; text: string }
  | { kind: "clipboard"; links: string[] }
  | { kind: "dragout"; dropped: boolean }
  | { kind: "update"; status: UpdateStatus }
  | { kind: "resync" };

export type DnsServer = { kind: "cloudflare" } | { kind: "google" } | { kind: "quad9" } | { kind: "custom"; ip: string; name: string; path?: string | null };

/** `akis_core::net::NetworkConfig` ile aynı biçim. */
export interface NetworkConfig {
  proxy: { mode: "none" } | { mode: "system" } | { mode: "pac"; url: string } | { mode: "manual"; url: string };
  no_proxy: string;
  dns: { mode: "system" } | { mode: "doh"; server: DnsServer } | { mode: "dot"; server: DnsServer };
  interface: string | null;
}

export interface TestReport {
  url: string;
  status: number;
  millis: number;
  body: string;
}

export interface AddRequest {
  url: string;
  dir?: string | null;
  name?: string | null;
  connections?: number;
  sha256?: string;
  settings?: DownloadSettings;
  queue?: boolean;
  queue_id?: number | null;
  category?: string | null;
  note?: string | null;
  on_duplicate?: DuplicatePolicy | null;
}

/** Menü çubuğu paneli (`manager::Panel`). */
export interface PanelSnapshot {
  active: Record[];
  /** Süren ve sıradakilerin toplamı; `active` kısaltılmış olabilir. */
  active_total: number;
  recent: Record[];
}

const PAGE = 1000;

// Büyük listede bellek (docs/PERF.md): kayıtların çoğunda ayarlar varsayılan, özet listesi boş ve
// klasör aynıdır. Bunlar kayıt başına ayrı nesne/dize yerine tek, donmuş bir örneği paylaşır.
// Bu nesneler hiçbir yerde yerinde değiştirilmez; değiştirilirse donmuş nesne hatayı hemen gösterir.
const PLAIN_SETTINGS: DownloadSettings = Object.freeze({
  connections: null,
  user_agent: null,
  headers: Object.freeze([]) as unknown as [string, string][],
  proxy: null,
  mirrors: Object.freeze([]) as unknown as string[],
});
const NO_CHECKS = Object.freeze([]) as unknown as Check[];
const isPlain = (s: DownloadSettings) =>
  s.connections === null && s.user_agent === null && s.proxy === null && !s.sequential && !s.ftp_active && !s.private && s.headers.length === 0 && s.mirrors.length === 0;

function compact(r: Record, dirs: Map<string, string>) {
  if (isPlain(r.settings)) r.settings = PLAIN_SETTINGS;
  if (r.checks.length === 0) r.checks = NO_CHECKS;
  const d = dirs.get(r.dir);
  if (d === undefined) dirs.set(r.dir, r.dir);
  else r.dir = d;
}

export const engine = {
  /** Tüm liste, 1.000'erlik sayfalarla (docs/PERF.md). */
  list: async () => {
    const all: Record[] = [];
    const dirs = new Map<string, string>();
    let after: [number, number] | null = null;
    for (;;) {
      const page: Record[] = await invoke<Record[]>("list_downloads", { after, limit: PAGE });
      for (const r of page) {
        compact(r, dirs);
        all.push(r);
      }
      if (page.length < PAGE) return all;
      const last = page[page.length - 1];
      after = [last.created_at, last.id];
    }
  },
  add: (req: AddRequest) => invoke<Record>("add_download", { req }),
  pause: (id: number) => invoke<boolean>("pause_download", { id }),
  /** Sonu olmayan akış: durdur, gelen kısmı dosya olarak sakla (C02). Boyut biliniyorsa false. */
  stopAndKeep: (id: number) => invoke<boolean>("stop_and_keep", { id }),
  resume: (id: number) => invoke<Record>("resume_download", { id }),
  remove: (id: number, deletePartial: boolean) => invoke<void>("remove_download", { id, deletePartial }),
  reveal: (path: string) => invoke<void>("reveal_in_folder", { path }),
  defaultDir: () => invoke<string>("default_download_dir"),
  setDownloadDir: (dir: string) => invoke<string>("setup_set_download_dir", { dir }),
  getNetwork: () => invoke<NetworkConfig>("get_network"),
  setNetwork: (cfg: NetworkConfig) => invoke<void>("set_network", { cfg }),
  testNetwork: (cfg: NetworkConfig) => invoke<TestReport>("test_network", { cfg }),
  interfaces: () => invoke<string[]>("list_interfaces"),
  restart: (id: number) => invoke<Record>("restart_download", { id }),
  startQueue: (id: number = MAIN_QUEUE) => invoke<number>("start_queue", { id }),
  stopQueue: (id: number) => invoke<number>("stop_queue", { id }),
  queues: () => invoke<Queue[]>("list_queues"),
  createQueue: (name: string, maxActive: number) => invoke<Queue>("create_queue", { name, maxActive }),
  updateQueue: (id: number, name: string, maxActive: number) => invoke<Queue>("update_queue", { id, name, maxActive }),
  setQueueSchedule: (id: number, schedule: Schedule) => invoke<Queue>("set_queue_schedule", { id, schedule }),
  canHibernate: () => invoke<boolean>("can_hibernate"),
  notificationPermission: () => invoke<"granted" | "denied" | "unknown" | "unsigned" | "always">("notification_permission"),
  openNotificationSettings: () => invoke<void>("open_notification_settings"),
  loginItem: () => invoke<LoginItem>("login_item"),
  setToggleShortcut: (shortcut: string | null) => invoke<Preferences>("set_toggle_shortcut", { shortcut }),
  toggleShortcutActive: () => invoke<boolean>("toggle_shortcut_active"),
  setLoginItem: (on: boolean) => invoke<LoginItem>("set_login_item", { on }),
  openLoginItemsSettings: () => invoke<void>("open_login_items_settings"),
  afterQueuePending: () => invoke<AfterPending | null>("after_queue_pending"),
  cancelAfterQueue: () => invoke<void>("cancel_after_queue"),
  runAfterQueueNow: () => invoke<void>("run_after_queue_now"),
  deleteQueue: (id: number) => invoke<void>("delete_queue", { id }),
  moveToQueue: (ids: number[], queue: number | null) => invoke<void>("move_to_queue", { ids, queue }),
  reorderQueue: (queue: number, ids: number[]) => invoke<void>("reorder_queue", { queue, ids }),
  categories: () => invoke<Category[]>("get_categories"),
  setCategories: (list: Category[]) => invoke<Category[]>("set_categories", { list }),
  restoreCategories: () => invoke<Category[]>("restore_categories"),
  setCategory: (ids: number[], category: string | null) => invoke<void>("set_category", { ids, category }),
  setNote: (id: number, note: string | null) => invoke<Record>("set_note", { id, note }),
  deleteDownloads: (ids: number[], withFile: boolean) => invoke<number>("delete_downloads", { ids, withFile }),
  undoDelete: (ids: number[]) => invoke<Record[]>("undo_delete", { ids }),
  deleteMissing: () => invoke<number[]>("delete_missing"),
  undoWindowMs: () => invoke<number>("undo_window_ms"),
  pauseAll: () => invoke<number>("pause_all"),
  openFile: (path: string) => invoke<void>("open_file", { path }),
  /** Yerel güvenlik denetimi; söylenecek bir şey yoksa `null`. */
  checkFile: (path: string) => invoke<FileSafety | null>("check_file", { path }),
  relocate: (id: number, dir: string | null, name: string | null) => invoke<Record>("relocate_download", { id, dir, name }),
  redownload: (id: number) => invoke<Record>("redownload", { id }),
  checksums: (id: number, algos: Algo[]) => invoke<Sum[]>("compute_checksums", { id, algos }),
  verify: (id: number, value: string) => invoke<Check>("verify_checksum", { id, value }),
  history: (id: number) => invoke<LogEntry[]>("download_history", { id }),
  openWith: (id: number) => invoke<boolean>("open_with", { id }),
  quickLook: (id: number) => invoke<void>("quick_look", { id }),
  fileView: (id: number) => invoke<FileView>("file_view", { id }),
  preview: (id: number) => invoke<Preview>("preview_download", { id }),
  setSequential: (id: number, on: boolean) => invoke<Record>("set_sequential", { id, on }),
  dragOut: (ids: number[]) => invoke<number>("drag_out", { ids }),
  titleBarHeight: () => invoke<number>("title_bar_height"),
  explanations: () => invoke<Explanation[]>("explanations"),
  /** Adımlar geldikçe `onStep`; hepsi bitince çözülür. */
  diagnose: (url: string, onStep: (s: DiagnoseStep) => void) => {
    const ch = new Channel<DiagnoseStep>();
    ch.onmessage = onStep;
    return invoke<void>("diagnose", { url, onStep: ch });
  },
  /** ZIP'in içindekiler listesi (arşiv inmez). Hata: InspectError. */
  zipList: (url: string) => invoke<ZipListing>("zip_list", { url }),
  /** Seçilen girdileri indirip açar, CRC-32 ile doğrular. `onProgress(sıra, inen sıkıştırılmış bayt)`. */
  zipExtract: (url: string, indices: number[], dir: string | null, onProgress: (index: number, bytes: number) => void) => {
    const ch = new Channel<{ index: number; bytes: number }>();
    ch.onmessage = (p) => onProgress(p.index, p.bytes);
    return invoke<ZipExtracted[]>("zip_extract", { url, indices, dir, onProgress: ch });
  },
  cancelZip: () => invoke<void>("cancel_zip"),
  openClockSettings: () => invoke<void>("open_clock_settings"),
  refreshLink: (id: number, url: string) => invoke<Record>("refresh_link", { id, url }),
  updateSettings: (id: number, settings: DownloadSettings) => invoke<Record>("update_download_settings", { id, settings }),
  getRules: () => invoke<SiteRule[]>("get_site_rules"),
  setRules: (rules: SiteRule[]) => invoke<void>("set_site_rules", { rules }),
  getPreferences: () => invoke<Preferences>("get_preferences"),
  /** Kaydeder; dil değiştiyse tüm pencereler yeni dille yeniden yüklenir. */
  setPreferences: (prefs: Preferences) => invoke<void>("set_preferences", { prefs }).then(() => applyLanguage(prefs.language)),
  /** Ayarları dosyaya yazar (P03); vazgeçilirse null. */
  exportSettingsFile: () => invoke<[string, SettingsSummary] | null>("export_settings_file"),
  copySettings: () => invoke<SettingsSummary>("copy_settings"),
  /** Dosya seçtirip denetler; uygulamaz. */
  pickSettingsFile: () => invoke<IncomingSettings | null>("pick_settings_file"),
  /** Panodaki metni denetler; uygulamaz. */
  pasteSettings: () => invoke<IncomingSettings>("paste_settings"),
  importSettings: (text: string) => invoke<SettingsSummary>("import_settings", { text }),
  portableInfo: () => invoke<PortableInfo>("portable_info"),
  updateStatus: () => invoke<UpdateStatus>("update_status"),
  checkUpdate: () => invoke<UpdateStatus>("check_update"),
  installUpdate: () => invoke<void>("install_update"),
  crashReports: () => invoke<CrashReports>("crash_reports"),
  crashReport: (id: string) => invoke<string>("crash_report", { id }),
  markCrashReportsSeen: () => invoke<void>("mark_crash_reports_seen"),
  deleteCrashReport: (id: string) => invoke<void>("delete_crash_report", { id }),
  copyCrashReport: (id: string) => invoke<void>("copy_crash_report", { id }),
  /** Sorun bildir (P12): sürüm, sistem ve süzülmüş son günlük satırları. */
  problemReport: () => invoke<string>("problem_report"),
  revealCrashReport: (id: string) => invoke<void>("reveal_crash_report", { id }),
  revealLogs: () => invoke<void>("reveal_logs"),
  sendCrashReport: (id: string, dump: boolean) => invoke<void>("send_crash_report", { id, dump }),
  renderReady: (renderer?: string, software?: boolean) => invoke<RenderInfo>("render_ready", { renderer, software }),
  renderInfo: () => invoke<RenderInfo>("render_info"),
  /** Kenar çubuğu, seçili görünüm, sıralama (P11); biçimi `lib/uistate.ts` belirler. */
  doneItems: () => invoke<DoneItem[]>("done_items"),
  doneClose: () => invoke<void>("done_close"),
  doneFocusable: (on: boolean) => invoke<void>("done_focusable", { on }),
  donePointerInside: () => invoke<boolean>("done_pointer_inside"),
  doneAct: (id: number, action: "open" | "reveal", keep: boolean) => invoke<void>("done_act", { id, action, keep }),
  /** `minutes` yoksa Akış yeniden açılana kadar. */
  doneMute: (minutes: number | null) => invoke<void>("done_mute", { minutes }),
  doneEnabled: () => invoke<boolean>("done_enabled"),
  setDoneEnabled: (enabled: boolean) => invoke<void>("set_done_enabled", { enabled }),
  onDoneChanged: (cb: () => void): Promise<UnlistenFn> => listen("akis://done-changed", () => cb()),
  sounds: () => invoke<Sounds>("sounds_get"),
  setSounds: (sounds: Sounds) => invoke<Sounds>("sounds_set", { sounds }),
  pickSound: () => invoke<string | null>("sounds_pick"),
  previewSound: (cue: SoundCue, file: string | null) => invoke<void>("sounds_preview", { cue, file }),
  progressOpen: (id: number) => invoke<void>("progress_open", { id }),
  progressClose: (id: number) => invoke<void>("progress_close", { id }),
  progressSnapshot: (id: number) => invoke<ProgressSnapshot>("progress_snapshot", { id }),
  progressSetAfter: (id: number, action: AfterDownload) => invoke<AfterDownload>("progress_set_after", { id, action }),
  progressSetDetails: (id: number, show: boolean) => invoke<ProgressSettings>("progress_set_details", { id, show }),
  progressSettings: () => invoke<ProgressSettings>("progress_settings_get"),
  setProgressSettings: (settings: ProgressSettings) => invoke<ProgressSettings>("progress_settings_set", { settings }),
  miniToggle: () => invoke<boolean>("mini_toggle"),
  miniClose: () => invoke<void>("mini_close"),
  miniIsOpen: () => invoke<boolean>("mini_is_open"),
  miniSnapshot: () => invoke<MiniSnapshot>("mini_snapshot"),
  miniFit: (height: number) => invoke<void>("mini_fit", { height }),
  onMiniState: (cb: (open: boolean) => void): Promise<UnlistenFn> => listen<boolean>("akis://mini-state", (m) => cb(m.payload)),
  dropTargetOpen: () => invoke<void>("drop_target_open"),
  dropTargetClose: () => invoke<void>("drop_target_close"),
  dropTargetToggle: () => invoke<boolean>("drop_target_toggle"),
  dropTargetIsOpen: () => invoke<boolean>("drop_target_is_open"),
  dropTargetSubmit: (text: string | null, file: string | null) => invoke<void>("drop_target_submit", { text, file }),
  dropTargetTake: () => invoke<DropPayload | null>("drop_target_take"),
  onDropPayload: (cb: (p: DropPayload) => void): Promise<UnlistenFn> => listen<DropPayload>("akis://drop", (m) => cb(m.payload)),
  onDropTargetState: (cb: (open: boolean) => void): Promise<UnlistenFn> => listen<boolean>("akis://drop-target-state", (m) => cb(m.payload)),
  browserList: () => invoke<BrowserStatus[]>("browser_list"),
  browserConfig: () => invoke<BrowserConfig>("browser_config_get"),
  setBrowserConfig: (config: BrowserConfig) => invoke<BrowserConfig>("browser_config_set", { config }),
  browserInstall: (id: string) => invoke<BrowserStatus>("browser_install", { id }),
  browserUninstall: (id: string) => invoke<BrowserStatus>("browser_uninstall", { id }),
  browserDiagnose: () => invoke<BrowserDiagnostic>("browser_diagnose"),
  browserRepair: () => invoke<number>("browser_repair"),
  browserOpenExtensions: (id: string) => invoke<void>("browser_open_extensions", { id }),
  browserRevealExtension: (id: string) => invoke<void>("browser_reveal_extension", { id }),
  onBrowsersChanged: (cb: () => void): Promise<UnlistenFn> => listen("akis://browsers-changed", () => cb()),
  cnlStatus: () => invoke<CnlStatus>("cnl_status"),
  cnlSetEnabled: (enabled: boolean) => invoke<CnlStatus>("cnl_set_enabled", { enabled }),
  cnlPending: () => invoke<CnlSubmission[]>("cnl_pending"),
  cnlDecide: (id: number, decision: CnlDecision) => invoke<CnlSubmission | null>("cnl_decide", { id, decision }),
  cnlRemoveSite: (site: string) => invoke<CnlStatus>("cnl_remove_site", { site }),
  archiveSettings: () => invoke<ArchiveSettings>("archive_settings_get"),
  setArchiveSettings: (settings: ArchiveSettings) => invoke<ArchiveSettings>("archive_settings_set", { settings }),
  detect7Zip: () => invoke<string | null>("archive_detect_7zip"),
  pick7Zip: () => invoke<string | null>("archive_pick_7zip"),
  extractDownload: (id: number, password?: string | null) =>
    invoke<ExtractOutcome>("archive_extract_download", { id, password: password ?? null }),
  testDownloadArchive: (id: number, password?: string | null) =>
    invoke<ArchiveTestReport>("archive_test_download", { id, password: password ?? null }),
  repairDamagedZip: (id: number) => invoke<ZipRepairReport>("archive_repair_zip", { id }),
  torrentList: () => invoke<TorrentRecord[]>("torrent_list"),
  torrentSettings: () => invoke<TorrentSettings>("torrent_settings_get"),
  setTorrentSettings: (settings: TorrentSettings) => invoke<TorrentSettings>("torrent_settings_set", { settings }),
  torrentPortStatus: () => invoke<PortMapStatus>("torrent_port_status"),
  torrentAddMagnet: (magnet: string, options?: TorrentAddOptions | null) =>
    invoke<TorrentRecord>("torrent_add_magnet", { magnet, options: options ?? null }),
  torrentAddFile: (path: string, options?: TorrentAddOptions | null) =>
    invoke<TorrentRecord>("torrent_add_file", { path, options: options ?? null }),
  torrentPickFile: () => invoke<string | null>("torrent_pick_file"),
  torrentPickBlocklist: () => invoke<string | null>("torrent_pick_blocklist"),
  torrentSetFiles: (id: number, selected: number[]) => invoke<TorrentRecord>("torrent_set_files", { id, selected }),
  torrentSetFilePriority: (id: number, files: number[], priority: FilePriority) =>
    invoke<TorrentRecord>("torrent_set_file_priority", { id, files, priority }),
  torrentWatchStatus: () => invoke<TorrentWatchStatus>("torrent_watch_status"),
  torrentPickWatchDir: (start: string | null) => invoke<string | null>("torrent_pick_watch_dir", { start }),
  torrentRenameFile: (id: number, fileIndex: number, stem: string, ext: string) =>
    invoke<TorrentRecord>("torrent_rename_file", { id, fileIndex, stem, ext }),
  torrentRecheck: (id: number) => invoke<TorrentRecord>("torrent_recheck", { id }),
  torrentReannounce: (id: number) => invoke<TorrentRecord>("torrent_reannounce", { id }),
  torrentAddTracker: (id: number, url: string) => invoke<TorrentRecord>("torrent_add_tracker", { id, url }),
  torrentSetSequential: (id: number, sequential: boolean) =>
    invoke<TorrentRecord>("torrent_set_sequential", { id, sequential }),
  torrentSetState: (id: number, state: TorrentState) => invoke<TorrentRecord>("torrent_set_state", { id, state }),
  torrentDelete: (id: number, withFiles: boolean) => invoke<number>("torrent_delete", { id, withFiles }),
  torrentCopyMagnet: (id: number) => invoke<string>("torrent_copy_magnet", { id }),
  torrentRssState: () => invoke<RssState>("torrent_rss_state"),
  torrentRssSaveFeed: (feed: RssFeed) => invoke<RssState>("torrent_rss_save_feed", { feed }),
  torrentRssDeleteFeed: (id: string) => invoke<RssState>("torrent_rss_delete_feed", { id }),
  torrentRssSaveRule: (rule: RssRule) => invoke<RssState>("torrent_rss_save_rule", { rule }),
  torrentRssDeleteRule: (id: string) => invoke<RssState>("torrent_rss_delete_rule", { id }),
  torrentRssPoll: () => invoke<RssPollSummary>("torrent_rss_poll"),
  automationStatus: () => invoke<AutomationStatus>("automation_status"),
  /** Yalnızca ayarlara bakar; anahtar zincirine dokunmaz (açılışta güvenli). */
  automationInUse: () => invoke<boolean>("automation_in_use"),
  automationSetApi: (config: AutomationApiConfig) => invoke<AutomationStatus>("automation_set_api", { config }),
  automationRotateApiToken: () => invoke<AutomationStatus>("automation_rotate_api_token"),
  automationSetAria2: (config: Aria2Config) => invoke<AutomationStatus>("automation_set_aria2", { config }),
  automationRotateAria2Secret: () => invoke<AutomationStatus>("automation_rotate_aria2_secret"),
  automationSchemaJson: () => invoke<string>("automation_schema_json"),
  /** Araçlar kurulu mu; sürüm sorulmadan hemen döner. */
  toolsPresent: () => invoke<ToolStatus[]>("tools_present"),
  toolsInspect: () => invoke<ToolStatus[]>("tools_inspect"),
  toolsConfig: () => invoke<ToolsConfig>("tools_config_get"),
  setToolsConfig: (config: ToolsConfig) => invoke<ToolsConfig>("tools_config_set", { config }),
  toolsPickBinary: (kind: ToolKind) => invoke<string | null>("tools_pick_binary", { kind }),
  toolsPickYtdlpConfig: () => invoke<string | null>("tools_pick_ytdlp_config"),
  toolsRollback: (kind: ToolKind) => invoke<string>("tools_rollback", { kind }),
  toolsInstalling: () => invoke<ToolInstall[]>("tools_installing"),
  toolsUpdate: (kind: ToolKind) => invoke<ToolUpdate>("tools_update", { kind }),
  videoPrefs: () => invoke<VideoPreferences>("video_prefs_get"),
  setVideoPrefs: (prefs: VideoPreferences) => invoke<VideoPreferences>("video_prefs_set", { prefs }),
  videoLooksLikeUrl: (url: string) => invoke<boolean>("video_looks_like_url", { url }),
  classifyUrl: (url: string) => invoke<UrlTargetKind>("classify_url", { url }),
  videoClipEstimate: (
    totalBytes: number | null,
    durationSecs: number | null,
    tbrKbps: number | null,
    startSecs: number,
    endSecs: number,
  ) => invoke<number | null>("video_clip_estimate", { totalBytes, durationSecs, tbrKbps, startSecs, endSecs }),
  videoProbe: (url: string, cookieBrowser?: string | null, cookieProfile?: string | null) =>
    invoke<VideoInfo>("video_probe", { url, cookieBrowser: cookieBrowser ?? null, cookieProfile: cookieProfile ?? null }),
  videoProbePlaylist: (url: string, startIndex: number, pageSize = 50) =>
    invoke<PlaylistPage>("video_probe_playlist", { url, startIndex, pageSize }),
  videoProbeCancel: () => invoke<void>("video_probe_cancel"),
  /** Kapak resmi, `data:` adresi. */
  videoThumbnail: (url: string) => invoke<string | null>("video_thumbnail", { url }),
  /** Videoyu ana listeye ekler; `queueId` verilirse sıraya koyar. */
  videoAdd: (req: VideoDownloadRequest, title?: string | null, queueId?: number | null) =>
    invoke<Record>("video_add", { req, title: title ?? null, queueId: queueId ?? null }),
  videoDownloadHls: (url: string, name?: string | null, dir?: string | null, concurrency = 4) =>
    invoke<StreamDownloadOutcome>("video_download_hls", { url, name: name ?? null, dir: dir ?? null, concurrency }),
  videoLiveList: () => invoke<ActiveLiveRecording[]>("video_live_list"),
  videoLiveStart: (url: string, title?: string | null, dir?: string | null) =>
    invoke<ActiveLiveRecording>("video_live_start", { url, title: title ?? null, dir: dir ?? null }),
  videoLiveStop: (id: number) => invoke<boolean>("video_live_stop", { id }),
  onLiveFinished: (cb: (ev: LiveFinishedEvent) => void): Promise<UnlistenFn> =>
    listen<LiveFinishedEvent>("akis://live-finished", (m) => cb(m.payload)),
  galleryLooksLikeUrl: (url: string) => invoke<boolean>("gallery_looks_like_url", { url }),
  /** Galeriyi ana listeye ekler; aynı adres yeniden verilirse yalnızca yeni resimler iner. */
  galleryAdd: (req: GalleryStartRequest, queueId?: number | null) => invoke<Record>("gallery_add", { req, queueId: queueId ?? null }),
  remoteStatus: () => invoke<RemoteStatus>("remote_status"),
  /** Yalnızca ayarlara bakar; anahtar zincirine dokunmaz (açılışta güvenli). */
  remoteInUse: () => invoke<boolean>("remote_in_use"),
  remoteSetConfig: (config: RemoteConfig) => invoke<RemoteStatus>("remote_set_config", { config }),
  remoteGenerateCode: (hostHint?: string | null) =>
    invoke<PairingCodeInfo>("remote_generate_code", { hostHint: hostHint ?? null }),
  remoteSetSendWindow: (open: boolean) => invoke<DiscoveryState | null>("remote_set_send_window", { open }),
  remoteUnpairDevice: (deviceId: string) => invoke<RemoteStatus>("remote_unpair_device", { deviceId }),
  remotePairPeer: (baseUrl: string, code: string, fingerprint?: string | null) =>
    invoke<RemoteStatus>("remote_pair_peer", { baseUrl, code, fingerprint: fingerprint ?? null }),
  remoteRemovePeer: (peerId: string) => invoke<RemoteStatus>("remote_remove_peer", { peerId }),
  remoteSendToPeer: (peerId: string, target: string) => invoke<SendOutcome>("remote_send_to_peer", { peerId, target }),
  pipelineState: () => invoke<PipelineStateSnapshot>("pipeline_state"),
  pipelineSaveRules: (rules: PipelineRule[]) => invoke<PipelineStateSnapshot>("pipeline_save_rules", { rules }),
  pipelineSaveChannel: (channel: NotifyChannel, secret?: string | null) =>
    invoke<PipelineStateSnapshot>("pipeline_save_channel", { channel, secret: secret ?? null }),
  pipelineDeleteChannel: (id: string) => invoke<PipelineStateSnapshot>("pipeline_delete_channel", { id }),
  pipelineTestChannel: (id: string) => invoke<string>("pipeline_test_channel", { id }),
  pipelineSaveAntivirus: (config: AntivirusConfig) => invoke<PipelineStateSnapshot>("pipeline_save_antivirus", { config }),
  pipelinePickScanner: () => invoke<string | null>("pipeline_pick_scanner"),
  pipelineScanDownload: (id: number) => invoke<AvScanReport>("pipeline_scan_download", { id }),
  pipelineDryRun: (url: string, filename?: string | null, category?: string | null, sizeBytes?: number | null) =>
    invoke<PipelineRunReport[]>("pipeline_dry_run", {
      url,
      filename: filename ?? null,
      category: category ?? null,
      sizeBytes: sizeBytes ?? null,
    }),
  integrityFindDuplicates: (id: number) => invoke<ContentDuplicate[]>("integrity_find_duplicates", { id }),
  integrityVerifySidecar: (id: number) => invoke<SidecarDiscoveryReport>("integrity_verify_sidecar", { id }),
  statsSummary: (window: StatsWindow) => invoke<StatsSummary>("stats_summary", { window }),
  downloadTimeline: (id: number) => invoke<TimelineEvent[]>("download_timeline", { id }),
  meteredStatus: () => invoke<MeteredStatus>("metered_status"),
  meteredConfig: () => invoke<MeteredConfig>("metered_config_get"),
  setMeteredConfig: (config: MeteredConfig) => invoke<MeteredConfig>("metered_config_set", { config }),
  videoDownloadSubtitlesOnly: (url: string, langs: string[], dir?: string | null) =>
    invoke<string>("video_download_subtitles_only", { url, langs, dir: dir ?? null }),
  importManagerFile: (queue = true) => invoke<ManagerImportReport | null>("import_manager_file", { queue }),
  onCnlRequest: (cb: (sub: CnlSubmission) => void): Promise<UnlistenFn> =>
    listen<CnlSubmission>("akis://cnl-request", (m) => cb(m.payload)),
  onCnlOpen: (cb: (sub: CnlSubmission) => void): Promise<UnlistenFn> =>
    listen<CnlSubmission>("akis://cnl-open", (m) => cb(m.payload)),
  browserInboxTake: () => invoke<BrowserInboxItem[]>("browser_inbox_take"),
  onBrowserInbox: (cb: () => void): Promise<UnlistenFn> => listen("akis://browser-inbox", () => cb()),
  appearance: () => invoke<Appearance>("appearance"),
  setAppearance: (value: Appearance) => invoke<Appearance>("set_appearance", { value }),
  onAppearance: (cb: (a: Appearance) => void): Promise<UnlistenFn> => listen<Appearance>("akis://appearance", (m) => cb(m.payload)),
  themesList: () => invoke<ThemeSummary[]>("themes_list"),
  themeActive: () => invoke<ResolvedTheme>("theme_active"),
  themeImportFile: () => invoke<ThemeSummary | null>("theme_import_file"),
  themeImportClipboard: () => invoke<ThemeSummary>("theme_import_clipboard"),
  themeExportFile: (id: string) => invoke<string | null>("theme_export_file", { id }),
  themeCopy: (id: string) => invoke<void>("theme_copy", { id }),
  themeDelete: (id: string) => invoke<void>("theme_delete", { id }),
  onTheme: (cb: (theme: ResolvedTheme) => void): Promise<UnlistenFn> => listen<ResolvedTheme>("akis://theme", (m) => cb(m.payload)),
  uiState: () => invoke<unknown>("ui_state"),
  setUiState: (state: unknown) => invoke<void>("set_ui_state", { state }),
  setupInfo: () => invoke<SetupInfo>("setup_info"),
  /** Seçimleri kaydeder; `null` seçim yapılmadan kapatıldı demektir. */
  setupFinish: (tools: string[] | null, browsers: string[] | null) => invoke<void>("setup_finish", { tools, browsers }),
  setHardwareAcceleration: (on: boolean) => invoke<RenderInfo>("set_hardware_acceleration", { on }),
  restartForRender: () => invoke<void>("restart_for_render"),
  hosts: () => invoke<HostProfile[]>("list_hosts"),
  forgetHost: (host: string) => invoke<boolean>("forget_host", { host }),
  checkCertificate: (url: string) => invoke<CertCheck>("check_certificate", { url }),
  serverLocation: (id: number) => invoke<ServerLocation>("server_location", { id }),
  trustCertificate: (host: string, sha256: string) => invoke<void>("trust_certificate", { host, sha256 }),
  allowHttpSite: (host: string) => invoke<void>("allow_http_site", { host }),
  httpAllowed: (urls: string[]) => invoke<boolean[]>("http_allowed", { urls }),
  takePending: () => invoke<Prefill | null>("take_pending"),
  inspect: (url: string, name?: string | null, settings?: DownloadSettings | null) => invoke<Inspection>("inspect_link", { url, name: name ?? null, settings: settings ?? null }),
  checkTarget: (dir: string, name: string, size: number | null) => invoke<TargetCheck>("check_target", { dir, name, size }),
  recent: () => invoke<Recent>("recent_items"),
  rememberRecent: (url: string | null, dir: string | null) => invoke<Recent>("remember_recent", { url, dir }),
  clearRecent: () => invoke<void>("clear_recent"),
  logins: () => invoke<Login[]>("list_logins"),
  saveLogin: (url: string, user: string, password: string, pathPrefix?: string | null) =>
    invoke<Login>("save_login", { url, user, password, pathPrefix: pathPrefix ?? null }),
  forgetLogin: (origin: string, pathPrefix?: string | null) =>
    invoke<void>("forget_login", { origin, pathPrefix: pathPrefix ?? null }),
  portableVaultUnlock: (passphrase: string) => invoke<boolean>("portable_vault_unlock", { passphrase }),
  s3Profile: () => invoke<S3Profile | null>("s3_profile_get"),
  setS3Profile: (profile: S3Profile, secret: string | null) => invoke<S3Profile>("s3_profile_set", { profile, secret }),
  clearS3Profile: () => invoke<void>("s3_profile_clear"),
  debridAccounts: () => invoke<DebridAccount[]>("debrid_accounts"),
  debridSave: (provider: DebridProvider, label: string, apiKey: string, username?: string | null) =>
    invoke<DebridAccount>("debrid_save", { provider, label, apiKey, username: username ?? null }),
  debridSetEnabled: (id: string, enabled: boolean) => invoke<DebridAccount[]>("debrid_set_enabled", { id, enabled }),
  debridDelete: (id: string) => invoke<DebridAccount[]>("debrid_delete", { id }),
  debridDeviceStart: (provider: DebridProvider) => invoke<DeviceAuthStart>("debrid_device_start", { provider }),
  debridDevicePoll: (start: DeviceAuthStart) => invoke<DebridAccount | null>("debrid_device_poll", { start }),
  debridOpenAuthUrl: (provider: DebridProvider, url: string) => invoke<void>("debrid_open_auth_url", { provider, url }),
  debridSendMagnet: (magnet: string) => invoke<string>("debrid_send_magnet", { magnet }),
  resolveLink: (url: string, cookie?: string | null, directBypass = false) =>
    invoke<ResolvedLink | null>("resolve_link", { url, cookie: cookie ?? null, directBypass }),
  extractLinks: (text: string) => invoke<Extracted>("extract_links", { text }),
  expandTemplate: (template: string, wildcard: Wildcard | null) => invoke<string[]>("expand_template", { template, wildcard }),
  addMany: (entries: ListEntry[], options: BulkOptions) => invoke<AddSummary>("add_many", { entries, options }),
  browserUserAgent: () => invoke<string>("browser_user_agent"),
  pickFolder: (start: string | null) => invoke<string | null>("pick_folder", { start }),
  importList: () => invoke<ImportedList | null>("import_list"),
  /** Bırakılan dosyalardan liste olarak okunabilen ilki (içe aktarıcı eklentilerin uzantıları dahil). */
  findListFile: async (paths: string[]) => {
    const exts = await invoke<string[]>("list_file_extensions");
    return paths.find((p) => exts.some((e) => p.toLowerCase().endsWith(`.${e}`))) ?? null;
  },
  readListFile: (path: string) => invoke<ImportedList>("read_list_file", { path }),
  exportList: (ids: number[], ef2: boolean, cookies: boolean) => invoke<string | null>("export_list", { ids, ef2, cookies }),
  clipboardLinks: () => invoke<Extracted>("clipboard_links"),
  clipboardRead: () => invoke<string | null>("clipboard_read"),
  clipboardWrite: (text: string) => invoke<void>("clipboard_write", { text }),
  grabLinks: (input: string, options?: GrabOptions | null) =>
    invoke<GrabResult>("grab_links", { input, options: options ?? null }),
  checkGrabLinks: (urls: string[]) => invoke<GrabCheck[]>("check_grab_links", { urls }),
  grabAddPackages: (packages: GrabPackageSubmit[], start: boolean, queue: number | null) =>
    invoke<GrabAddSummary>("grab_add_packages", { packages, start, queue }),
  panel: () => invoke<PanelSnapshot>("panel_snapshot"),
  panelHide: () => invoke<void>("panel_hide"),
  panelOpenMain: () => invoke<void>("panel_open_main"),
  panelOpenFile: (id: number) => invoke<void>("panel_open_file", { id }),
  panelReveal: (id: number) => invoke<void>("panel_reveal", { id }),
  onPanelShown: (cb: () => void): Promise<UnlistenFn> => listen("akis://panel-shown", () => cb()),
  /** macOS menü çubuğundan gelen eylem (P12, `menu.rs`). */
  onMenu: (cb: (action: MenuAction) => void): Promise<UnlistenFn> => listen<MenuAction>("akis://menu", (m) => cb(m.payload)),
  onEvent: (cb: (e: EngineEvent) => void): Promise<UnlistenFn> => listen<EngineEvent>("akis://event", (m) => cb(m.payload)),
};
