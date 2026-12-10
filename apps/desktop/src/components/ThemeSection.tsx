import { useCallback, useEffect, useState } from "react";
import { Check, ClipboardPaste, Copy, Download, Trash2, Upload } from "lucide-react";
import { updateAppearance, useAppearance, useIsDark } from "@/lib/appearance";
import { engine, type ThemeSummary } from "@/lib/engine";
import { isEn, t } from "@/lib/i18n";
import { cn } from "@/lib/utils";

/** Tema seçici ve paylaşma araçları (O02): hazır temalar, kullanıcı temaları, Base16 ve pywal. */
export function ThemeSection() {
  const a = useAppearance();
  const dark = useIsDark();
  const [themes, setThemes] = useState<ThemeSummary[]>([]);
  const [busy, setBusy] = useState(false);
  const [notice, setNotice] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);

  const reload = useCallback(() => {
    engine.themesList().then(setThemes).catch((e) => setError(String(e)));
  }, []);

  useEffect(reload, [reload]);

  const select = async (id: string) => {
    setError(null);
    setNotice(null);
    try {
      await updateAppearance({ theme: id });
    } catch (e) {
      setError(String(e));
    }
  };

  const titleOf = (th: ThemeSummary) => (isEn() ? th.name_en : th.name);

  const importFile = async () => {
    setBusy(true);
    setError(null);
    setNotice(null);
    try {
      const added = await engine.themeImportFile();
      if (added) {
        reload();
        await updateAppearance({ theme: added.id });
        setNotice(t(`“${titleOf(added)}” içe aktarıldı ve uygulandı.`, `Imported and applied “${titleOf(added)}”.`));
      }
    } catch (e) {
      setError(String(e));
    } finally {
      setBusy(false);
    }
  };

  const importClipboard = async () => {
    setBusy(true);
    setError(null);
    setNotice(null);
    try {
      const added = await engine.themeImportClipboard();
      reload();
      await updateAppearance({ theme: added.id });
      setNotice(t(`“${titleOf(added)}” panodan içe aktarıldı.`, `Imported “${titleOf(added)}” from clipboard.`));
    } catch (e) {
      setError(String(e));
    } finally {
      setBusy(false);
    }
  };

  const copyActive = async () => {
    setError(null);
    setNotice(null);
    try {
      await engine.themeCopy(a.theme);
      setNotice(t("Etkin tema JSON olarak panoya kopyalandı.", "Active theme copied to clipboard as JSON."));
    } catch (e) {
      setError(String(e));
    }
  };

  const exportActive = async () => {
    setBusy(true);
    setError(null);
    setNotice(null);
    try {
      const saved = await engine.themeExportFile(a.theme);
      if (saved) {
        setNotice(t("Tema dosyaya kaydedildi.", "Theme saved to file."));
      }
    } catch (e) {
      setError(String(e));
    } finally {
      setBusy(false);
    }
  };

  const remove = async (th: ThemeSummary) => {
    setError(null);
    setNotice(null);
    try {
      await engine.themeDelete(th.id);
      reload();
      setNotice(t(`“${titleOf(th)}” silindi.`, `Deleted “${titleOf(th)}”.`));
    } catch (e) {
      setError(String(e));
    }
  };

  const actionBtn =
    "inline-flex items-center gap-1.5 rounded-md border border-border px-2 py-1 text-xs text-foreground outline-none transition-colors hover:bg-muted focus-visible:ring-2 focus-visible:ring-ring disabled:opacity-40";

  return (
    <div className="grid gap-2">
      <span className="text-sm">{t("Tema", "Theme")}</span>
      <div role="radiogroup" aria-label={t("Tema", "Theme")} className="grid grid-cols-2 gap-2 sm:grid-cols-3">
        {themes.map((th) => {
          const on = th.id === a.theme;
          const bg = dark ? th.dark_bg : th.light_bg;
          const primary = dark ? th.dark_primary : th.light_primary;
          const border = dark ? th.dark_border : th.light_border;
          const label = titleOf(th);
          return (
            <div key={th.id} className="relative">
              <button
                type="button"
                role="radio"
                aria-checked={on}
                onClick={() => void select(th.id)}
                className={cn(
                  "flex w-full flex-col gap-1.5 rounded-lg border p-2 text-left outline-none transition-colors focus-visible:ring-2 focus-visible:ring-ring",
                  on ? "border-primary bg-secondary/50" : "border-border hover:bg-muted/60",
                )}
              >
                <div
                  aria-hidden
                  className="flex h-7 w-full items-center justify-between rounded-md border px-2"
                  style={{ backgroundColor: bg, borderColor: border }}
                >
                  <span className="h-2 w-8 rounded-full opacity-75" style={{ backgroundColor: border }} />
                  <span className="size-3.5 rounded-full" style={{ backgroundColor: primary }} />
                </div>
                <div className="flex items-center justify-between gap-1 pr-4">
                  <span className="truncate text-xs font-medium">{label}</span>
                  {on && <Check className="size-3.5 shrink-0 text-primary" aria-hidden />}
                </div>
                {(th.high_contrast || !th.builtin) && (
                  <span className="text-10h text-muted-foreground">
                    {th.high_contrast ? t("Yüksek kontrast", "High contrast") : t("Özel", "Custom")}
                  </span>
                )}
              </button>
              {!th.builtin && (
                <button
                  type="button"
                  aria-label={t(`${label} temasını sil`, `Delete ${label} theme`)}
                  title={t("Sil", "Delete")}
                  onClick={() => void remove(th)}
                  className="absolute right-1.5 bottom-1.5 inline-flex size-6 items-center justify-center rounded-md text-muted-foreground outline-none hover:bg-muted hover:text-destructive focus-visible:ring-2 focus-visible:ring-ring"
                >
                  <Trash2 className="size-3" />
                </button>
              )}
            </div>
          );
        })}
      </div>
      <div className="flex flex-wrap items-center gap-1.5 pt-0.5">
        <button type="button" disabled={busy} className={actionBtn} onClick={() => void importFile()}>
          <Upload className="size-3.5" aria-hidden />
          {t("Dosyadan içe aktar…", "Import file…")}
        </button>
        <button type="button" disabled={busy} className={actionBtn} onClick={() => void importClipboard()}>
          <ClipboardPaste className="size-3.5" aria-hidden />
          {t("Panodan yapıştır", "Paste theme")}
        </button>
        <button type="button" disabled={busy} className={actionBtn} onClick={() => void copyActive()}>
          <Copy className="size-3.5" aria-hidden />
          {t("Paylaş (kopyala)", "Share (copy)")}
        </button>
        <button type="button" disabled={busy} className={actionBtn} onClick={() => void exportActive()}>
          <Download className="size-3.5" aria-hidden />
          {t("Dışa aktar…", "Export…")}
        </button>
      </div>
      <span className="text-xs text-muted-foreground">
        {t(
          "Akış tema dosyası (.json), Base16 (YAML/JSON) ve pywal colors.json desteklenir.",
          "Supports Akış theme files (.json), Base16 (YAML/JSON), and pywal colors.json.",
        )}
      </span>
      {notice && (
        <p role="status" className="text-xs text-muted-foreground">
          {notice}
        </p>
      )}
      {error && (
        <p role="alert" className="text-xs text-destructive">
          {error}
        </p>
      )}
    </div>
  );
}
