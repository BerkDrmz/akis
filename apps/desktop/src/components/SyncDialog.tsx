import { useEffect, useState } from "react";
import { Download, KeyRound, ShieldCheck, Upload } from "lucide-react";
import { Dialog } from "@/components/ui/dialog";
import { Button } from "@/components/ui/button";
import { errorText } from "@/lib/engine";
import { syncApi, type SyncReport, type SyncStatus } from "@/lib/engineExtra";
import { t } from "@/lib/i18n";
import { formatBytes } from "@/lib/utils";

/**
 * Cihazlar arası uçtan uca şifreli ayar eşitlemesi (§13 #32).
 * Parolalar, proxy kimlik bilgileri ve onaylı sertifikalar dosyaya yazılmaz;
 * taşınabilir `.akis-sync` dosyası PBKDF2-HMAC-SHA256 + AES-256-GCM ile şifrelenir.
 */
export function SyncDialog({ onClose, onImported }: { onClose: () => void; onImported: () => void }) {
  const [status, setStatus] = useState<SyncStatus | null>(null);
  const [passphrase, setPassphrase] = useState("");
  const [force, setForce] = useState(false);
  const [busy, setBusy] = useState(false);
  const [report, setReport] = useState<SyncReport | null>(null);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    void syncApi.status().then(setStatus).catch(() => {});
  }, []);

  async function runExport() {
    setError(null);
    setReport(null);
    setBusy(true);
    try {
      const r = await syncApi.exportEncrypted(passphrase);
      if (r) {
        setReport(r);
        setStatus(await syncApi.status());
      }
    } catch (e) {
      setError(errorText(e));
    } finally {
      setBusy(false);
    }
  }

  async function runImport() {
    setError(null);
    setReport(null);
    setBusy(true);
    try {
      const r = await syncApi.importEncrypted(passphrase, force);
      if (r) {
        setReport(r);
        setStatus(await syncApi.status());
        onImported();
      }
    } catch (e) {
      setError(errorText(e));
    } finally {
      setBusy(false);
    }
  }

  return (
    <Dialog title={t("Şifreli ayar eşitlemesi", "Encrypted settings sync")} onClose={onClose} className="max-w-lg">
      <div className="grid gap-3 text-xs">
        <p className="text-muted-foreground">
          {t(
            "Ayarlar, site kuralları, kategoriler, kural motoru ve ölçülü ağ profilleri PBKDF2-HMAC-SHA256 + AES-256-GCM ile şifrelenerek iCloud Drive, Syncthing veya Nextcloud klasörünüzde güvenle eşitlenir. Parolalar ve sertifikalar asla dışa aktarılmaz.",
            "Preferences, site rules, categories, pipeline rules and metered profiles are encrypted with PBKDF2-HMAC-SHA256 + AES-256-GCM so you can sync via iCloud Drive, Syncthing or Nextcloud. Passwords and certificates are never exported.",
          )}
        </p>

        {status && (
          <div className="rounded-md border border-border bg-muted/40 px-3 py-2 text-[11px] text-muted-foreground">
            <div>
              {t("Cihaz kimliği:", "Device ID:")} <code className="font-mono text-foreground">{status.device_id}</code>
            </div>
            {status.last_path && (
              <div className="truncate">
                {t("Son dosya:", "Last file:")} <span className="text-foreground">{status.last_path}</span>
              </div>
            )}
          </div>
        )}

        <label className="grid gap-1">
          <span className="flex items-center gap-1.5 font-medium">
            <KeyRound className="size-3.5 text-muted-foreground" aria-hidden />
            {t("Eşitleme parolası (en az 6 karakter)", "Sync passphrase (at least 6 characters)")}
          </span>
          <input
            type="password"
            value={passphrase}
            onChange={(e) => setPassphrase(e.target.value)}
            placeholder={t("Uçtan uca şifreleme parolası…", "End-to-end encryption passphrase…")}
            className="h-9 rounded-md border border-border bg-transparent px-3 text-sm outline-none focus-visible:ring-2 focus-visible:ring-ring"
          />
        </label>

        <label className="flex items-center gap-2 text-muted-foreground">
          <input type="checkbox" checked={force} onChange={(e) => setForce(e.target.checked)} />
          {t("Daha eski zaman damgalı dosyayı zorla uygula", "Force apply even if timestamp is older or equal")}
        </label>

        <div className="flex flex-wrap gap-2">
          <Button type="button" disabled={busy || passphrase.length < 6} onClick={() => void runExport()}>
            <Upload className="size-3.5" aria-hidden />
            {t("Şifreli dışa aktar…", "Export encrypted…")}
          </Button>
          <Button type="button" variant="secondary" disabled={busy || passphrase.length < 6} onClick={() => void runImport()}>
            <Download className="size-3.5" aria-hidden />
            {t("Şifreli içe aktar…", "Import encrypted…")}
          </Button>
        </div>

        {error && <p className="rounded-md border border-destructive/40 bg-destructive/10 px-3 py-2 text-destructive">{error}</p>}

        {report && (
          <div className="grid gap-1.5 rounded-md border border-emerald-500/40 bg-emerald-500/10 p-3">
            <div className="flex items-center gap-1.5 font-medium text-emerald-700 dark:text-emerald-300">
              <ShieldCheck className="size-4" aria-hidden />
              {t("Eşitleme tamamlandı", "Sync completed")} ({formatBytes(report.bytes)})
            </div>
            <div className="text-muted-foreground">
              {t(
                `Kurallar: ${report.summary.site_rules ?? 0} · Kategoriler: ${report.summary.categories ?? 0} · İşlem hattı: ${report.pipeline_rules} · Öncelik profilleri: ${report.priority_profiles}`,
                `Site rules: ${report.summary.site_rules ?? 0} · Categories: ${report.summary.categories ?? 0} · Pipeline rules: ${report.pipeline_rules} · Priority profiles: ${report.priority_profiles}`,
              )}
            </div>
            {report.notes.length > 0 && (
              <ul className="list-disc pl-4 text-[11px] text-muted-foreground">
                {report.notes.map((n, i) => (
                  <li key={i}>{n}</li>
                ))}
              </ul>
            )}
          </div>
        )}
      </div>
    </Dialog>
  );
}
