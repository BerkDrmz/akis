import { useId } from "react";
import type { Language } from "@/lib/engine";
import { resolve, t, type Lang } from "@/lib/i18n";
import { cn } from "@/lib/utils";

/** Her dil kendi adıyla yazılır; okuyamadığı dile düşen kullanıcı da geri dönebilsin. */
const OPTIONS: { value: Lang; label: string }[] = [
  { value: "tr", label: "Türkçe" },
  { value: "en", label: "English" },
];

/** Arayüz dili: Türkçe / English. Seçilince tüm pencereler yeni dille yeniden yüklenir. */
export function LanguagePicker({ value, onChange }: { value: Language; onChange: (l: Lang) => void }) {
  const name = useId();
  const chosen = resolve(value);
  return (
    <div role="radiogroup" aria-label={t("Arayüz dili", "Interface language")} className="inline-flex w-fit rounded-lg bg-muted p-0.5">
      {OPTIONS.map((o) => (
        <label
          key={o.value}
          lang={o.value}
          className={cn(
            "cursor-pointer rounded-md px-3 py-1 text-13 transition-colors focus-within:ring-2 focus-within:ring-ring",
            chosen === o.value ? "bg-background font-medium text-foreground shadow-sm" : "text-muted-foreground hover:text-foreground",
          )}
        >
          <input type="radio" name={name} value={o.value} checked={chosen === o.value} onChange={() => onChange(o.value)} className="sr-only" />
          {o.label}
        </label>
      ))}
    </div>
  );
}
