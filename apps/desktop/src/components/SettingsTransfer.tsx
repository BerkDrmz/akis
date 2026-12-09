import { useState } from "react";
import { AnimatePresence, motion } from "motion/react";
import { ClipboardCopy, ClipboardPaste, FileDown, FileUp } from "lucide-react";
import { Button } from "@/components/ui/button";
import { engine, type IncomingSettings, type SettingsSummary } from "@/lib/engine";

function parts(s: SettingsSummary): string[] {
  return [
    s.preferences && "genel tercihler",
    s.network && "ağ ayarı",
    s.site_rules !== null && `${s.site_rules} site kuralı`,
    s.categories !== null && `${s.categories} kategori`,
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
      <h3 className="mt-2 text-xs font-semibold tracking-wide text-muted-foreground uppercase">Ayarları taşı</h3>
      <p className="-mt-1 text-xs text-muted-foreground">
        Tercihler, ağ ayarı, site kuralları ve kategoriler. Parolalar, site girişleri, onaylı sertifikalar ve kısayol dışarıda kalır.
      </p>
      <div className="grid grid-cols-2 gap-2">
        <Button size="sm" variant="secondary" disabled={busy} onClick={() => run(async () => {
          const r = await engine.exportSettingsFile();
          if (r) setStatus({ text: `${r[0].split(/[\\/]/).pop()} kaydedildi.`, notes: r[1].notes });
        })}>
          <FileDown aria-hidden />Dosyaya aktar…
        </Button>
        <Button size="sm" variant="secondary" disabled={busy} onClick={() => run(async () => setIncoming(await engine.pickSettingsFile()))}>
          <FileUp aria-hidden />Dosyadan al…
        </Button>
        <Button size="sm" variant="secondary" disabled={busy} onClick={() => run(async () => {
          const s = await engine.copySettings();
          setStatus({ text: "Ayarlar panoya metin olarak kopyalandı.", notes: s.notes });
        })}>
          <ClipboardCopy aria-hidden />Panoya kopyala
        </Button>
        <Button size="sm" variant="secondary" disabled={busy} onClick={() => run(async () => setIncoming(await engine.pasteSettings()))}>
          <ClipboardPaste aria-hidden />Panodan yapıştır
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
            aria-label="Ayarları içe aktar"
            className="grid gap-2 rounded-lg border border-border bg-muted/40 p-3"
            initial={{ opacity: 0, y: -4 }}
            animate={{ opacity: 1, y: 0 }}
            exit={{ opacity: 0, y: -4 }}
            transition={{ duration: 0.15 }}
          >
            <p className="text-sm">
              Şunların yerine geçecek: <span className="font-medium">{parts(incoming.summary).join(", ")}</span>.
            </p>
            {incoming.summary.notes.length > 0 && (
              <ul className="list-disc pl-4 text-xs text-muted-foreground">
                {incoming.summary.notes.map((n) => <li key={n}>{n}</li>)}
              </ul>
            )}
            <div className="flex justify-end gap-2">
              <Button size="sm" variant="ghost" onClick={() => setIncoming(null)}>Vazgeç</Button>
              <Button size="sm" autoFocus disabled={busy} onClick={apply}>Uygula</Button>
            </div>
          </motion.div>
        )}
      </AnimatePresence>
    </div>
  );
}
