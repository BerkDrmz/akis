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
}

/** `akis_core::manager::Event` ile aynı biçim (+ kabuğun `resync` olayı). */
export type EngineEvent =
  | { kind: "updated"; record: Record }
  | { kind: "progress"; id: number; downloaded: number; total: number | null; bps: number; connections: number; name: string | null }
  | { kind: "removed"; id: number }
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
  dir?: string;
  connections?: number;
  sha256?: string;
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
  onEvent: (cb: (e: EngineEvent) => void): Promise<UnlistenFn> => listen<EngineEvent>("akis://event", (m) => cb(m.payload)),
};
