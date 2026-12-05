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
}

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
  startQueue: () => invoke<number>("start_queue"),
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
