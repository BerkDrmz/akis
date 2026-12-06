import { invoke } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";

export type Status = "queued" | "running" | "paused" | "done" | "failed";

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
}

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

/** Kuyruk bitince geri sayımla bekleyen iş. */
export interface AfterPending {
  queue: string;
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
}

/** `akis_core::rules::SiteRule` ile aynı biçim. */
export interface SiteRule {
  site: string;
  user_agent: string | null;
  headers: [string, string][];
  connections: number | null;
  proxy: RuleProxy;
  trusted_certs: string[];
}

export interface Preferences {
  connections: number;
  allow_more_connections: boolean;
  ignore_mtime: boolean;
  duplicates: DuplicatePolicy;
  category_folders: boolean;
  close_to_tray: boolean;
  notify_done: boolean;
  notify_failed: boolean;
  notify_queue: boolean;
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
export type EngineEvent =
  | { kind: "updated"; record: Record }
  | { kind: "progress"; id: number; downloaded: number; total: number | null; bps: number; connections: number; name: string | null }
  | { kind: "removed"; id: number }
  | { kind: "queues"; queues: Queue[] }
  | { kind: "queuedone"; id: number; name: string; launched: number; when_done: AfterQueue }
  | { kind: "afterqueue"; pending: AfterPending | null }
  | { kind: "prefill"; request: Prefill }
  | { kind: "notice"; text: string }
  | { kind: "resync" };

export type DnsServer = { kind: "cloudflare" } | { kind: "google" } | { kind: "quad9" } | { kind: "custom"; ip: string; name: string; path?: string | null };

/** `akis_core::net::NetworkConfig` ile aynı biçim. */
export interface NetworkConfig {
  proxy: { mode: "none" } | { mode: "system" } | { mode: "manual"; url: string };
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

export const engine = {
  list: () => invoke<Record[]>("list_downloads"),
  add: (req: AddRequest) => invoke<Record>("add_download", { req }),
  pause: (id: number) => invoke<boolean>("pause_download", { id }),
  resume: (id: number) => invoke<Record>("resume_download", { id }),
  remove: (id: number, deletePartial: boolean) => invoke<void>("remove_download", { id, deletePartial }),
  reveal: (path: string) => invoke<void>("reveal_in_folder", { path }),
  defaultDir: () => invoke<string>("default_download_dir"),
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
  refreshLink: (id: number, url: string) => invoke<Record>("refresh_link", { id, url }),
  updateSettings: (id: number, settings: DownloadSettings) => invoke<Record>("update_download_settings", { id, settings }),
  getRules: () => invoke<SiteRule[]>("get_site_rules"),
  setRules: (rules: SiteRule[]) => invoke<void>("set_site_rules", { rules }),
  getPreferences: () => invoke<Preferences>("get_preferences"),
  setPreferences: (prefs: Preferences) => invoke<void>("set_preferences", { prefs }),
  hosts: () => invoke<HostProfile[]>("list_hosts"),
  forgetHost: (host: string) => invoke<boolean>("forget_host", { host }),
  checkCertificate: (url: string) => invoke<CertCheck>("check_certificate", { url }),
  trustCertificate: (host: string, sha256: string) => invoke<void>("trust_certificate", { host, sha256 }),
  takePending: () => invoke<Prefill | null>("take_pending"),
  onEvent: (cb: (e: EngineEvent) => void): Promise<UnlistenFn> => listen<EngineEvent>("akis://event", (m) => cb(m.payload)),
};
