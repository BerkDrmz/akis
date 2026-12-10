import { useEffect, useId, useState } from "react";
import { RotateCcw, Volume2 } from "lucide-react";
import { Button } from "@/components/ui/button";
import { engine, type CueSetting, type SoundCue, type Sounds } from "@/lib/engine";
import { t } from "@/lib/i18n";
import { cn } from "@/lib/utils";

const CUES: { key: SoundCue; label: string }[] = [
  { key: "done", label: t("İndirme tamamlandı", "Download finished") },
  { key: "failed", label: t("İndirme başarısız", "Download failed") },
  { key: "queue_started", label: t("Kuyruk başladı", "Queue started") },
  { key: "queue_stopped", label: t("Kuyruk durdu / bitti", "Queue stopped / finished") },
];

function fileLabel(path: string | null): string {
  if (!path) return t("Sistem sesi", "System sound");
  const parts = path.split(/[\\/]/);
  return parts[parts.length - 1] || path;
}

/** Ses ayarları (O07): Genel → Bildirimler altında. */
export function SoundsSection() {
  const [sounds, setSounds] = useState<Sounds | null>(null);
  const [error, setError] = useState<string | null>(null);
  const masterId = useId();
  const baseId = useId();

  useEffect(() => {
    engine.sounds().then(setSounds).catch(() => {});
  }, []);

  if (!sounds) return null;

  const save = async (next: Sounds) => {
    const prev = sounds;
    setError(null);
    setSounds(next);
    try {
      const saved = await engine.setSounds(next);
      setSounds(saved);
    } catch (e) {
      setSounds(prev);
      setError(String(e));
    }
  };

  const updateCue = (key: SoundCue, patch: Partial<CueSetting>) =>
    save({ ...sounds, [key]: { ...sounds[key], ...patch } });

  const pick = async (key: SoundCue) => {
    setError(null);
    try {
      const chosen = await engine.pickSound();
      if (chosen) await updateCue(key, { file: chosen, on: true });
    } catch (e) {
      setError(String(e));
    }
  };

  const preview = async (key: SoundCue) => {
    setError(null);
    try {
      await engine.previewSound(key, sounds[key].file);
    } catch (e) {
      setError(String(e));
    }
  };

  return (
    <div className="grid gap-2 pt-1">
      <label htmlFor={masterId} className="flex items-start gap-2 text-sm">
        <input
          id={masterId}
          type="checkbox"
          className="mt-1"
          checked={sounds.enabled}
          onChange={(e) => save({ ...sounds, enabled: e.target.checked })}
        />
        <span>
          {t("Sesler", "Play sounds")}
          <span className="block text-xs text-muted-foreground">
            {t(
              "Olaylar için sistem sesi ya da seçtiğiniz bir ses dosyası çalar. Aynı olay art arda gelirse tek kez çalar.",
              "Plays a system sound or a sound file you choose. Repeated events play once.",
            )}
          </span>
        </span>
      </label>

      {sounds.enabled && (
        <div className="grid gap-1.5 rounded-lg border border-border bg-muted/20 p-2.5">
          {CUES.map((c) => {
            const cur = sounds[c.key];
            const id = `${baseId}-${c.key}`;
            return (
              <div key={c.key} className="flex items-center gap-2 py-0.5">
                <label htmlFor={id} className="flex min-w-0 flex-1 items-center gap-2 text-xs">
                  <input
                    id={id}
                    type="checkbox"
                    checked={cur.on}
                    onChange={(e) => updateCue(c.key, { on: e.target.checked })}
                  />
                  <span className={cn("min-w-0 flex-1 truncate", !cur.on && "text-muted-foreground")}>
                    <span className="block truncate text-foreground">{c.label}</span>
                    <span className="block truncate text-11 text-muted-foreground" title={cur.file ?? undefined}>
                      {fileLabel(cur.file)}
                    </span>
                  </span>
                </label>
                <div className="flex shrink-0 items-center gap-1">
                  <Button
                    type="button"
                    size="sm"
                    variant="ghost"
                    className="h-7 w-7 p-0"
                    title={t("Dinle", "Preview")}
                    aria-label={t(`${c.label} sesini dinle`, `Preview ${c.label.toLowerCase()} sound`)}
                    onClick={() => preview(c.key)}
                  >
                    <Volume2 className="size-3.5" aria-hidden />
                  </Button>
                  <Button
                    type="button"
                    size="sm"
                    variant="secondary"
                    className="h-7 px-2 text-11"
                    onClick={() => pick(c.key)}
                  >
                    {t("Seç…", "Choose…")}
                  </Button>
                  {cur.file && (
                    <Button
                      type="button"
                      size="sm"
                      variant="ghost"
                      className="h-7 w-7 p-0 text-muted-foreground"
                      title={t("Sistem sesine dön", "Reset to system sound")}
                      aria-label={t(`${c.label} için sistem sesine dön`, `Reset ${c.label.toLowerCase()} to system sound`)}
                      onClick={() => updateCue(c.key, { file: null })}
                    >
                      <RotateCcw className="size-3.5" aria-hidden />
                    </Button>
                  )}
                </div>
              </div>
            );
          })}
        </div>
      )}

      {error && (
        <p role="alert" className="text-xs text-destructive">
          {error}
        </p>
      )}
    </div>
  );
}
