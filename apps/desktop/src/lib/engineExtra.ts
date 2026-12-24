import { invoke } from "@tauri-apps/api/core";
import type { SettingsSummary } from "@/lib/engine";

/** §13 #32: Şifreli eşitleme durumu ve raporu. */
export type SyncStatus = {
  device_id: string;
  last_path: string | null;
  last_exported_at: number;
  last_applied_at: number;
  last_remote_device_id: string | null;
};

export type SyncReport = {
  version: number;
  device_id: string;
  updated_at: number;
  bytes: number;
  summary: SettingsSummary;
  pipeline_rules: number;
  priority_profiles: number;
  notes: string[];
};

export const syncApi = {
  status: () => invoke<SyncStatus>("sync_status"),
  exportEncrypted: (passphrase: string) => invoke<SyncReport | null>("sync_export_encrypted", { passphrase }),
  importEncrypted: (passphrase: string, force: boolean) =>
    invoke<SyncReport | null>("sync_import_encrypted", { passphrase, force }),
};

/** C04 / C11 / C12: Hız sınırlayıcı ve veri kotası köprüsü. */
export type ThrottleWindow = {
  name: string;
  start_hour: number;
  end_hour: number;
  limit_bps: number;
};

export type QuotaConfig = {
  enabled: boolean;
  window_hours: number;
  max_bytes: number;
};

export type ThrottleConfig = {
  enabled: boolean;
  global_bps: number;
  per_download_bps: Record<string, number>;
  per_queue_bps: Record<string, number>;
  only_this_download: number | null;
  windows: ThrottleWindow[];
  quota: QuotaConfig | null;
};

export type QuotaStatus = {
  enabled: boolean;
  window_hours: number;
  max_bytes: number;
  used_bytes: number;
  remaining_bytes: number;
  exceeded: boolean;
};

export const throttleApi = {
  get: () => invoke<ThrottleConfig>("throttle_config_get"),
  set: (config: ThrottleConfig) => invoke<ThrottleConfig>("throttle_config_set", { config }),
  setDownloadLimit: (id: number, bps: number) => invoke<ThrottleConfig>("throttle_set_download_limit", { id, bps }),
  quota: () => invoke<QuotaStatus>("quota_status"),
};

/** D01 / C03: Sistem proxy algılama ve PAC dosya yükleme köprüsü. */
export type SystemProxyInfo = {
  http_proxy: string | null;
  https_proxy: string | null;
  socks_proxy: string | null;
  pac_url: string | null;
  no_proxy: string;
};

export const networkExtraApi = {
  detectSystemProxy: () => invoke<SystemProxyInfo>("network_detect_system_proxy"),
  pickPacFile: () => invoke<string | null>("network_pick_pac_file"),
  loadPac: (url: string) => invoke<number>("network_load_pac", { url }),
};

/** §13 #14: DRR öncelik sınıfları ve §13 #31: yerel HTTP Range torrent akışı. */
export type PriorityClass = "high" | "normal" | "background";

export const priorityApi = {
  getAll: () => invoke<Record<string, PriorityClass>>("priority_get_all"),
  set: (id: number, cls: PriorityClass) => invoke<PriorityClass>("priority_set", { id, class: cls }),
};

export const torrentExtraApi = {
  streamUrl: (torrentId: number, fileIndex: number) =>
    invoke<string>("torrent_stream_url", { torrentId, fileIndex }),
  /** İnmişse dosyayı, iniyorsa akışı oynatıcıda açar. */
  watch: (torrentId: number, fileIndex: number) => invoke<void>("torrent_watch", { torrentId, fileIndex }),
};

/** "İzle" gösterilen dosyalar. */
export const isPlayable = (name: string) => /\.(mp4|m4v|mov|mkv|webm|avi|ts|m2ts|wmv|flv|mpg|mpeg|mp3|m4a|m4b|aac|flac|ogg|opus|wav)$/i.test(name);

/** §13 #27: OpenAPI 3.1.0 & kapsamlı API jetonları (read/write/admin). */
export type TokenScope = "read" | "write" | "admin";

export type ScopedTokenRecord = {
  id: string;
  name: string;
  scope: TokenScope;
  token_sha256: string;
  created_at: number;
};

export type IssuedScopedToken = {
  record: ScopedTokenRecord;
  raw_token: string;
};

export const scopedApi = {
  openApiJson: () => invoke<string>("automation_openapi_json"),
  listTokens: () => invoke<ScopedTokenRecord[]>("automation_list_scoped_tokens"),
  issueToken: (name: string, scope: TokenScope) =>
    invoke<IssuedScopedToken>("automation_issue_scoped_token", { name, scope }),
  revokeToken: (id: string) => invoke<boolean>("automation_revoke_scoped_token", { id }),
};

/** §13 #29: WASM eklenti kataloğu ve geri alma köprüsü. */
export type PluginManifest = {
  id: string;
  name: string;
  version: string;
  kind: "site_resolver" | "pipeline_step" | "notify_channel" | "importer";
  capabilities: ({ cap: "http_fetch"; hosts: string[] } | { cap: "fs_none" | "fs_read_output" | "notify" | "read_metadata" })[];
  wasm_sha256: string;
  entry_export: string;
  description: string;
};

export type InstalledPlugin = {
  manifest: PluginManifest;
  enabled: boolean;
  pinned_version: string | null;
  previous_manifest: PluginManifest | null;
  signer_public_key_hex: string;
  installed_at: number;
};

export type TrustedPluginKey = { public_key_hex: string; label: string; added_at: number };

export type PluginsSnapshot = {
  installed: InstalledPlugin[];
  trusted_keys: TrustedPluginKey[];
};

export type PluginBundleInfo = {
  manifest: PluginManifest;
  signer_public_key_hex: string;
  signer_trusted: boolean;
  signer_label: string | null;
  wasm_size: number;
  installed_version: string | null;
};

export type PickedPlugin = { path: string; info: PluginBundleInfo };

export const pluginsApi = {
  snapshot: () => invoke<PluginsSnapshot>("plugins_snapshot"),
  rollback: (id: string) => invoke<InstalledPlugin>("plugins_rollback", { id }),
  pickBundle: () => invoke<PickedPlugin | null>("plugins_pick_bundle"),
  install: (path: string, trustSigner: boolean) => invoke<InstalledPlugin>("plugins_install", { path, trustSigner }),
  setEnabled: (id: string, enabled: boolean) => invoke<InstalledPlugin>("plugins_set_enabled", { id, enabled }),
  remove: (id: string) => invoke<void>("plugins_remove", { id }),
  untrust: (key: string) => invoke<void>("plugins_untrust", { key }),
};

/** §13 #1: Öğrenilen sunucu HTTP/2 & Alt-Svc (HTTP/3) protokol önbelleği. */
export type HostProtocolProfile = {
  host: string;
  negotiated: "http1" | "http2" | "http3";
  preferred: "http1" | "http2" | "http3";
  alt_svc: { alpn: string; host: string | null; port: number; max_age_secs: number }[];
  h3_failures: number;
  updated_at: number;
  /** Son HTTP/3 hatasının zamanı (ms); son 24 saatte hata varsa HTTP/3 denenmez, TCP kullanılır. */
  h3_failed_at?: number | null;
};

export const protocolCacheApi = {
  list: () => invoke<HostProtocolProfile[]>("network_host_protocols"),
  probe: (url: string) => invoke<HostProtocolProfile>("network_probe_protocol", { url }),
};

/** E04: Sistem uykudan uyandırma zamanlayıcısı planlama ve sorgulama. */
export type WakeSchedulePlan = {
  at_unix_secs: number;
  platform: string;
  command: string;
  args: string[];
  requires_elevation: boolean;
  summary: string;
};

export const powerApi = {
  planWake: (unixSecs: number) => invoke<WakeSchedulePlan>("power_plan_wake", { unixSecs }),
  listWakes: () => invoke<string[]>("power_list_wakes"),
  /** Akış'ın kurduğu uyandırmalar. */
  ownWakes: () => invoke<string[]>("power_own_wakes"),
  /** Kuyruk başlangıcından (ms) 1 dk önce uyandırma; sistem yönetici onayı ister. */
  scheduleWake: (startMs: number) => invoke<string[]>("power_schedule_wake", { startMs }),
  cancelWakes: () => invoke<string[]>("power_cancel_wakes"),
};
