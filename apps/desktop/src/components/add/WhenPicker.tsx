import { useId } from "react";
import { t } from "@/lib/i18n";
import { cn } from "@/lib/utils";
import { dayTime, defaultTime, longWhen, whenDate, type When } from "@/lib/when";
import { Segmented } from "./parts";

/**
 * "Ne zaman: Şimdi / Bu gece / Saat seç…" (Sadeleştirme Aşama 3). Saat seçilince yanında saat kutusu
 * çıkar; altında ne zaman başlayacağı yazar. Seçimi uygulamak çağıranın işi (`scheduledQueue`).
 */
export function WhenPicker({ value, onChange, className }: { value: When; onChange: (w: When) => void; className?: string }) {
  const timeId = useId();
  const at = whenDate(value);
  return (
    <div className={cn("grid gap-1.5", className)}>
      <div className="flex flex-wrap items-center gap-2">
        <Segmented
          label={t("Ne zaman", "When")}
          value={value.kind}
          onChange={(k) => onChange(k === "at" ? { kind: "at", time: value.kind === "at" ? value.time : defaultTime() } : { kind: k })}
          options={[
            { value: "now", label: t("Şimdi", "Now") },
            { value: "tonight", label: t("Bu gece", "Tonight") },
            { value: "at", label: t("Saat seç…", "Pick a time…") },
          ]}
        />
        {value.kind === "at" && (
          <>
            <label htmlFor={timeId} className="sr-only">{t("Başlama saati", "Start time")}</label>
            <input
              id={timeId}
              type="time"
              required
              value={value.time}
              onChange={(e) => onChange({ kind: "at", time: e.target.value })}
              className="h-8 rounded-lg border border-border bg-background px-2 text-sm tabular-nums outline-none focus-visible:ring-2 focus-visible:ring-ring"
            />
          </>
        )}
      </div>
      {value.kind !== "now" && (
        <p className="text-xs text-muted-foreground" aria-live="polite">
          {at ? (
            <>
              <span className="font-medium text-foreground" title={longWhen(at)}>{t(`Başlama: ${dayTime(at)}.`, `Starts ${dayTime(at)}.`)}</span>{" "}
              {t("Mac o saatte açık ve uyanık olmalı; Akış açık kalmalı.", "Your Mac must be on and awake then, with Akış open.")}
            </>
          ) : (
            t("Saati 21:30 gibi yazın.", "Enter a time like 21:30.")
          )}
        </p>
      )}
    </div>
  );
}
