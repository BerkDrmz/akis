import { useEffect, useState } from "react";
import { Eye, EyeOff, FolderSearch, Plus, Trash2 } from "lucide-react";
import { Button } from "@/components/ui/button";
import { field } from "@/components/ui/dialog";
import { engine, errorText, type ArchiveSettings, type ExtractTarget } from "@/lib/engine";
import { t } from "@/lib/i18n";
import { cn } from "@/lib/utils";

/** Genel → Arşivler bölümü (G10): otomatik çıkarma, 4 GB testi, hedef kipi, 7-Zip, parola listesi. */
export function ArchiveSection() {
  const [cfg, setCfg] = useState<ArchiveSettings | null>(null);
  const [detected7z, setDetected7z] = useState<string | null>(null);
  const [newPw, setNewPw] = useState("");
  const [showPws, setShowPws] = useState(false);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    engine.archiveSettings().then(setCfg, () => {});
    engine.detect7Zip().then(setDetected7z, () => {});
  }, []);

  const save = async (next: ArchiveSettings) => {
    setError(null);
    setCfg(next);
    try {
      const saved = await engine.setArchiveSettings(next);
      setCfg(saved);
      setDetected7z(await engine.detect7Zip());
    } catch (e) {
      setError(errorText(e));
    }
  };

  if (!cfg) return null;

  const addPassword = () => {
    const pw = newPw.trim();
    if (!pw) return;
    if (cfg.passwords.includes(pw)) {
      setNewPw("");
      return;
    }
    setNewPw("");
    void save({ ...cfg, passwords: [...cfg.passwords, pw] });
  };

  const removePassword = (pw: string) => {
    void save({ ...cfg, passwords: cfg.passwords.filter((p) => p !== pw) });
  };

  const pick7z = async () => {
    const picked = await engine.pick7Zip();
    if (picked) {
      await save({ ...cfg, seven_zip_path: picked });
    }
  };

  return (
    <div className="grid gap-2.5 border-t border-border pt-3">
      <h3 className="text-xs font-semibold tracking-wide text-muted-foreground uppercase">
        {t("Arşivler", "Archives")}
      </h3>

      {error && <p className="text-xs text-destructive">{error}</p>}

      <label className="flex items-start gap-2 text-sm">
        <input
          type="checkbox"
          className="mt-1"
          checked={cfg.auto_extract}
          onChange={(e) => void save({ ...cfg, auto_extract: e.target.checked })}
        />
        <span>
          {t("İndirme bitince arşivleri otomatik aç", "Automatically extract archives when finished")}
          <span className="block text-xs text-muted-foreground">
            {t(
              "ZIP, TAR, tar.gz, gz yerleşik; tar.xz, 7z ve RAR kurulu 7-Zip ile. Bölünmüş arşivler son parçadan sonra açılır.",
              "Built-in for ZIP, TAR, tar.gz, gz; uses installed 7-Zip for tar.xz, 7z and RAR. Split archives extract after the final part.",
            )}
          </span>
        </span>
      </label>

      <label className="flex items-start gap-2 text-sm">
        <input
          type="checkbox"
          className="mt-1"
          checked={cfg.trash_after_extract}
          onChange={(e) => void save({ ...cfg, trash_after_extract: e.target.checked })}
        />
        <span>{t("Başarılı çıkarmadan sonra arşiv dosyalarını çöpe at", "Move archive files to Trash after successful extraction")}</span>
      </label>

      <label className="flex items-start gap-2 text-sm">
        <input
          type="checkbox"
          className="mt-1"
          checked={cfg.auto_test}
          onChange={(e) => void save({ ...cfg, auto_test: e.target.checked })}
        />
        <span>
          {t("İndirme bitince bütünlük testi yap (en fazla 4 GB)", "Test archive integrity when finished (up to 4 GB)")}
        </span>
      </label>

      <label className="flex items-start gap-2 text-sm">
        <input
          type="checkbox"
          className="mt-1"
          checked={cfg.in_place}
          onChange={(e) => void save({ ...cfg, in_place: e.target.checked })}
        />
        <span>
          {t("Yerinde açma (arşivi çöpe atıp içeriği aynı yere çıkar)", "In-place extraction (trash archive and unpack in place)")}
        </span>
      </label>

      <div className="flex items-center justify-between gap-3 text-sm">
        <span>{t("Çıkarma hedefi", "Extraction target")}</span>
        <select
          value={cfg.target}
          onChange={(e) => void save({ ...cfg, target: e.target.value as ExtractTarget })}
          className={cn(field, "h-8 px-2 text-xs")}
        >
          <option value="subfolder_if_multiple">{t("Gerekirse klasör aç", "Subfolder if multiple items")}</option>
          <option value="always_subfolder">{t("Her zaman klasör aç", "Always create subfolder")}</option>
          <option value="direct">{t("Doğrudan indirilen klasöre", "Directly into download folder")}</option>
        </select>
      </div>

      {/* 7-Zip yolu */}
      <div className="grid gap-1 text-xs">
        <div className="flex items-center justify-between">
          <span className="text-muted-foreground">{t("7-Zip uygulaması (7z / RAR / şifreli arşivler)", "7-Zip binary (7z / RAR / encrypted archives)")}</span>
          {cfg.seven_zip_path && (
            <button
              type="button"
              onClick={() => void save({ ...cfg, seven_zip_path: null })}
              className="text-muted-foreground hover:text-foreground hover:underline"
            >
              {t("Otomatiğe dön", "Auto-detect")}
            </button>
          )}
        </div>
        <div className="flex items-center gap-1.5">
          <input
            type="text"
            readOnly
            value={cfg.seven_zip_path ?? detected7z ?? t("Bulunamadı (isteğe bağlı)", "Not detected (optional)")}
            className={cn(field, "h-8 flex-1 px-2 font-mono text-[11px] text-muted-foreground")}
          />
          <Button size="sm" variant="secondary" onClick={() => void pick7z()}>
            <FolderSearch className="h-3.5 w-3.5" />
            {t("Seç…", "Browse…")}
          </Button>
        </div>
      </div>

      {/* Parola listesi (tutan parola başa geçer) */}
      <div className="grid gap-1.5 text-xs">
        <div className="flex items-center justify-between">
          <span className="text-muted-foreground">
            {t("Arşiv parola listesi (tutan parola başa geçer)", "Archive password list (matching password moves to top)")}
          </span>
          {cfg.passwords.length > 0 && (
            <button
              type="button"
              onClick={() => setShowPws((v) => !v)}
              className="inline-flex items-center gap-1 text-muted-foreground hover:text-foreground"
            >
              {showPws ? <EyeOff className="h-3 w-3" /> : <Eye className="h-3 w-3" />}
              {showPws ? t("Gizle", "Hide") : t("Göster", "Show")}
            </button>
          )}
        </div>
        <div className="flex items-center gap-1.5">
          <input
            type="password"
            value={newPw}
            onChange={(e) => setNewPw(e.target.value)}
            onKeyDown={(e) => e.key === "Enter" && (e.preventDefault(), addPassword())}
            placeholder={t("Yeni parola ekle…", "Add password…")}
            className={cn(field, "h-8 flex-1 px-2 text-xs")}
            autoComplete="off"
          />
          <Button size="sm" variant="secondary" onClick={addPassword} disabled={!newPw.trim()}>
            <Plus className="h-3.5 w-3.5" />
            {t("Ekle", "Add")}
          </Button>
        </div>
        {cfg.passwords.length > 0 && (
          <ul className="divide-y divide-border/50 rounded-md border border-border/70 bg-muted/20">
            {cfg.passwords.map((pw, idx) => (
              <li key={pw} className="flex items-center justify-between gap-2 px-2.5 py-1">
                <span className="font-mono text-[11px]">
                  <span className="mr-1.5 text-muted-foreground">{idx + 1}.</span>
                  {showPws ? pw : "••••••••"}
                </span>
                <button
                  type="button"
                  onClick={() => removePassword(pw)}
                  aria-label={t("Parolayı sil", "Delete password")}
                  className="text-muted-foreground hover:text-destructive"
                >
                  <Trash2 className="h-3 w-3" />
                </button>
              </li>
            ))}
          </ul>
        )}
      </div>
    </div>
  );
}
