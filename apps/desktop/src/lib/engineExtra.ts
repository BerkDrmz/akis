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
