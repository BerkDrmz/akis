import { useState } from "react";
import { AnimatePresence, motion } from "motion/react";
import { ClipboardCopy, ClipboardPaste, FileDown, FileUp } from "lucide-react";
import { Button } from "@/components/ui/button";
import { engine, type IncomingSettings, type SettingsSummary } from "@/lib/engine";
import { plural, t } from "@/lib/i18n";

function parts(s: SettingsSummary): string[] {
  return [
    s.preferences && t("genel tercihler", "general preferences"),
    s.network && t("ağ ayarı", "network settings"),
    s.site_rules !== null && t(`${s.site_rules} site kuralı`, `${s.site_rules} site ${plural(s.site_rules, "", "rule", "rules")}`),
    s.categories !== null && t(`${s.categories} kategori`, `${s.categories} ${plural(s.categories, "", "category", "categories")}`),
    s.appearance && t("görünüm ayarları", "appearance settings"),
  ].filter((x): x is string => Boolean(x));
}

/** Genel penceresinde "Ayarları taşı" (P03): dosyaya / panoya, sırlar hariç. İçe aktarma önce özet gösterir. */
export function SettingsTransfer() {
  const [status, setStatus] = useState<{ text: string; notes: string[]; error?: boolean } | null>(null);
  const [incoming, setIncoming] = useState<IncomingSettings | null>(null);
  const [busy, setBusy] = useState(false);

  const run = async (f: () => Promise<void>) => {
    setBusy(true);
    setStatus(null);
    try {
      await f();
    } catch (e) {
      setStatus({ text: String(e), notes: [], error: true });
    } finally {
      setBusy(false);
    }
  };

  const apply = () =>
    run(async () => {
      if (!incoming) return;
      await engine.importSettings(incoming.text);
      // Liste, kategoriler ve tercihler baştan okunsun.
      window.location.reload();
    });

  return (
    <div className="grid gap-2">
      <h3 className="mt-2 text-xs font-semibold tracking-wide text-muted-foreground uppercase">{t("Ayarları taşı", "Transfer settings")}</h3>
      <p className="-mt-1 text-xs text-muted-foreground">
        {t("Tercihler, görünüm, ağ ayarı, site kuralları ve kategoriler. Parolalar, site girişleri, onaylı sertifikalar ve kısayol dışarıda kalır.", "Preferences, appearance, network settings, site rules and categories. Passwords, site logins, approved certificates and the shortcut are not included.")}
      </p>
      <div className="grid grid-cols-2 gap-2">
        <Button size="sm" variant="secondary" disabled={busy} onClick={() => run(async () => {
          const r = await engine.exportSettingsFile();
          if (r) setStatus({ text: t(`${r[0].split(/[\\/]/).pop()} kaydedildi.`, `${r[0].split(/[\\/]/).pop()} saved.`), notes: r[1].notes });
        })}>
          <FileDown aria-hidden />{t("Dosyaya aktar…", "Export to file…")}
        </Button>
        <Button size="sm" variant="secondary" disabled={busy} onClick={() => run(async () => setIncoming(await engine.pickSettingsFile()))}>
          <FileUp aria-hidden />{t("Dosyadan al…", "Import from file…")}
        </Button>
        <Button size="sm" variant="secondary" disabled={busy} onClick={() => run(async () => {
          const s = await engine.copySettings();
          setStatus({ text: t("Ayarlar panoya metin olarak kopyalandı.", "Settings copied to the clipboard as text."), notes: s.notes });
        })}>
          <ClipboardCopy aria-hidden />{t("Panoya kopyala", "Copy to clipboard")}
        </Button>
        <Button size="sm" variant="secondary" disabled={busy} onClick={() => run(async () => setIncoming(await engine.pasteSettings()))}>
          <ClipboardPaste aria-hidden />{t("Panodan yapıştır", "Paste from clipboard")}
        </Button>
      </div>
      {status && (
        <div role="status" className={status.error ? "text-xs text-destructive" : "text-xs text-muted-foreground"}>
          <p className={status.error ? undefined : "text-foreground"}>{status.text}</p>
          {status.notes.length > 0 && (
            <ul className="mt-1 list-disc pl-4">
              {status.notes.map((n) => <li key={n}>{n}</li>)}
            </ul>
          )}
        </div>
      )}
      <AnimatePresence>
        {incoming && (
          <motion.div
            role="alertdialog"
            aria-label={t("Ayarları içe aktar", "Import settings")}
            className="grid gap-2 rounded-lg border border-border bg-muted/40 p-3"
            initial={{ opacity: 0, y: -4 }}
            animate={{ opacity: 1, y: 0 }}
            exit={{ opacity: 0, y: -4 }}
            transition={{ duration: 0.15 }}
          >
            <p className="text-sm">
              {t("Şunların yerine geçecek:", "Will replace:")} <span className="font-medium">{parts(incoming.summary).join(", ")}</span>.
            </p>
            {incoming.summary.notes.length > 0 && (
              <ul className="list-disc pl-4 text-xs text-muted-foreground">
                {incoming.summary.notes.map((n) => <li key={n}>{n}</li>)}
              </ul>
            )}
            <div className="flex justify-end gap-2">
              <Button size="sm" variant="ghost" onClick={() => setIncoming(null)}>{t("Vazgeç", "Cancel")}</Button>
              <Button size="sm" autoFocus disabled={busy} onClick={apply}>{t("Uygula", "Apply")}</Button>
            </div>
          </motion.div>
        )}
      </AnimatePresence>
    </div>
  );
}
