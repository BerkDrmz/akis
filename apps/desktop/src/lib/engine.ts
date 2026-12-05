import { invoke } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";

/** Rust tarafındaki `akis_desktop::Event` ile aynı biçim. */
export type EngineEvent =
  | { kind: "progress"; id: number; downloaded: number; total: number | null; bps: number; connections: number; name: string | null }
  | { kind: "done"; id: number; path: string; size: number; sha256: string }
  | { kind: "failed"; id: number; message: string; paused: boolean };

export interface StartRequest {
  url: string;
  dir?: string;
  connections?: number;
  sha256?: string;
}

export const engine = {
  start: (req: StartRequest) => invoke<number>("start_download", { req }),
  cancel: (id: number) => invoke<void>("cancel_download", { id }),
  reveal: (path: string) => invoke<void>("reveal_in_folder", { path }),
  defaultDir: () => invoke<string>("default_download_dir"),
  onEvent: (cb: (e: EngineEvent) => void): Promise<UnlistenFn> => listen<EngineEvent>("akis://event", (m) => cb(m.payload)),
};
