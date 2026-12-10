import { useEffect, useId, useState, type ReactNode } from "react";
import { Minus, Monitor, Moon, Plus, Sun } from "lucide-react";
import { TEXT_SIZES, ZOOM, fontStack, updateAppearance, useAppearance, zoomStep } from "@/lib/appearance";
import type { Appearance, ColorScheme, FontChoice } from "@/lib/engine";
import { cn } from "@/lib/utils";
import { t } from "@/lib/i18n";
import { ThemeSection } from "@/components/ThemeSection";

const mac = navigator.platform.includes("Mac");
const mod = mac ? "⌘" : "Ctrl+";

const SCHEMES: { id: ColorScheme; label: string; icon: typeof Sun }[] = [
  { id: "system", label: t("Sisteme uy", "Match system"), icon: Monitor },
  { id: "light", label: t("Açık", "Light"), icon: Sun },
  { id: "dark", label: t("Koyu", "Dark"), icon: Moon },
];
const FONTS: { id: FontChoice; label: string }[] = [
  { id: "system", label: t("Sistem yazı tipi", "System font") },
  { id: "rounded", label: t("Yuvarlak", "Rounded") },
  { id: "serif", label: t("Tırnaklı", "Serif") },
  { id: "mono", label: t("Eş aralıklı", "Monospaced") },
  { id: "custom", label: t("Başka…", "Other…") },
];

/** Tek seçimli düğme grubu (radyo düğmeleri gibi okunur). */
function Segmented<T extends string | number>({ label, value, options, onChange }: { label: string; value: T; options: { id: T; label: string; icon?: typeof Sun }[]; onChange: (v: T) => void }) {
  return (
    <div role="radiogroup" aria-label={label} className="inline-flex w-fit rounded-lg bg-muted p-0.5">
      {options.map((o) => {
        const on = o.id === value;
        return (
          <button
            key={String(o.id)}
            type="button"
            role="radio"
            aria-checked={on}
            onClick={() => onChange(o.id)}
            className={cn(
              "inline-flex items-center gap-1.5 rounded-md px-2.5 py-1 text-xs font-medium outline-none transition-colors focus-visible:ring-2 focus-visible:ring-ring",
              on ? "bg-background text-foreground shadow-sm" : "text-muted-foreground hover:text-foreground",
            )}
          >
            {o.icon && <o.icon className="size-3.5" aria-hidden />}
            {o.label}
          </button>
        );
      })}
    </div>
  );
}

function Row({ label, htmlFor, children, hint }: { label: string; htmlFor?: string; children: ReactNode; hint?: ReactNode }) {
  return (
    <div className="grid gap-1.5">
      {htmlFor ? (
        <label htmlFor={htmlFor} className="text-sm">
          {label}
        </label>
      ) : (
        <span className="text-sm">{label}</span>
      )}
      {children}
      {hint && <span className="text-xs text-muted-foreground">{hint}</span>}
    </div>
  );
}

/** Görünüm ayarları (O01): Genel penceresinin ilk bölümü. */
export function AppearanceSection() {
  const a = useAppearance();
  const ids = { font: useId(), name: useId(), smooth: useId(), motion: useId() };
  const [error, setError] = useState<string | null>(null);
  const [name, setName] = useState(a.font_name);
  // "Başka…" seçildi ama ad henüz yazılmadı.
  const [picking, setPicking] = useState(a.font === "custom");
  useEffect(() => setName(a.font_name), [a.font_name]);
  useEffect(() => setPicking((p) => p || a.font === "custom"), [a.font]);
  const set = (patch: Partial<Appearance>) => {
    setError(null);
    updateAppearance(patch).catch((e) => setError(String(e)));
  };
  const stepBtn = "inline-flex size-7 items-center justify-center rounded-md text-muted-foreground outline-none hover:bg-background hover:text-foreground focus-visible:ring-2 focus-visible:ring-ring disabled:opacity-40 disabled:hover:bg-transparent";

  return (
    <section className="grid gap-3" aria-labelledby={ids.font + "-h"}>
      <h3 id={ids.font + "-h"} className="text-xs font-semibold tracking-wide text-muted-foreground uppercase">
        {t("Görünüm", "Appearance")}
      </h3>
      <Row label={t("Renk kipi", "Color mode")}>
        <Segmented label={t("Renk kipi", "Color mode")} value={a.scheme} options={SCHEMES} onChange={(scheme) => set({ scheme })} />
      </Row>
      <ThemeSection />
      <Row label={t("Arayüz boyutu", "Interface size")} hint={t(`${mod}+ büyütür, ${mod}− küçültür, ${mod}0 gerçek boyuta döner.`, `${mod}+ zooms in, ${mod}− zooms out, ${mod}0 returns to actual size.`)}>
        <div className="inline-flex w-fit items-center gap-0.5 rounded-lg bg-muted p-0.5" role="group" aria-label={t("Arayüz boyutu", "Interface size")}>
          <button type="button" className={stepBtn} aria-label={t("Küçült", "Zoom out")} disabled={a.zoom <= ZOOM.min} onClick={() => zoomStep(-1)}>
            <Minus className="size-3.5" />
          </button>
          <output aria-live="polite" className="min-w-12 text-center text-xs font-medium tabular-nums">
            {t(`%${a.zoom}`, `${a.zoom}%`)}
          </output>
          <button type="button" className={stepBtn} aria-label={t("Büyüt", "Zoom in")} disabled={a.zoom >= ZOOM.max} onClick={() => zoomStep(1)}>
            <Plus className="size-3.5" />
          </button>
          {a.zoom !== 100 && (
            <button type="button" className="ml-1 rounded-md px-2 py-1 text-xs text-muted-foreground outline-none hover:bg-background hover:text-foreground focus-visible:ring-2 focus-visible:ring-ring" onClick={() => zoomStep(0)}>
              {t("Gerçek boyut", "Actual size")}
            </button>
          )}
        </div>
      </Row>
      <Row label={t("Yazı tipi", "Font")} htmlFor={ids.font}>
        <div className="flex flex-wrap items-center gap-2">
          <select
            id={ids.font}
            className="h-8 rounded-md border border-border bg-transparent px-2 text-xs outline-none focus-visible:ring-2 focus-visible:ring-ring"
            value={picking ? "custom" : a.font}
            onChange={(e) => {
              const font = e.target.value as FontChoice;
              if (font === "custom") {
                // Ad yazılınca geçerli olur.
                setPicking(true);
                if (name.trim()) set({ font, font_name: name });
                setTimeout(() => document.getElementById(ids.name)?.focus(), 0);
              } else {
                setPicking(false);
                set({ font });
              }
            }}
          >
            {FONTS.map((f) => (
              <option key={f.id} value={f.id} style={{ fontFamily: f.id === "custom" ? undefined : fontStack({ font: f.id, font_name: "" }) }}>
                {f.label}
              </option>
            ))}
          </select>
          {picking && (
          <input
            id={ids.name}
            aria-label={t("Yazı tipinin adı", "Font name")}
            placeholder={t("Yüklü bir yazı tipinin adı, örneğin Inter", "Name of an installed font, for example Inter")}
            value={name}
            onChange={(e) => setName(e.target.value)}
            onBlur={() => {
              if (name.trim()) {
                if (a.font !== "custom" || name.trim() !== a.font_name) set({ font: "custom", font_name: name });
              } else if (a.font === "custom") set({ font: "system", font_name: "" });
            }}
            onKeyDown={(e) => e.key === "Enter" && (e.currentTarget as HTMLInputElement).blur()}
            className="h-8 min-w-0 flex-1 rounded-md border border-border bg-transparent px-2 text-xs outline-none focus-visible:ring-2 focus-visible:ring-ring"
          />
          )}
        </div>
      </Row>
      <Row label={t("Yazı boyutu", "Text size")}>
        <Segmented label={t("Yazı boyutu", "Text size")} value={a.text} options={TEXT_SIZES.map((s) => ({ id: s.value as number, label: s.label }))} onChange={(text) => set({ text })} />
      </Row>
      {mac && (
        <label htmlFor={ids.smooth} className="flex items-start gap-2 text-sm">
          <input id={ids.smooth} type="checkbox" className="mt-1" checked={a.system_smoothing} onChange={(e) => set({ system_smoothing: e.target.checked })} />
          <span>
            {t("Sistemin kenar yumuşatması", "System font smoothing")}
            <span className="block text-xs text-muted-foreground">{t("Kapalıyken yazılar ince, gri tonlu yumuşatılır. Açıkken macOS'un kendi yumuşatması kullanılır; yazılar biraz daha kalın görünür.", "When off, text is smoothed thin and in grayscale. When on, macOS's own smoothing is used and text looks slightly bolder.")}</span>
          </span>
        </label>
      )}
      <label htmlFor={ids.motion} className="flex items-start gap-2 text-sm">
        <input id={ids.motion} type="checkbox" className="mt-1" checked={a.reduce_motion} onChange={(e) => set({ reduce_motion: e.target.checked })} />
        <span>
          {t("Hareketi azalt", "Reduce motion")}
          <span className="block text-xs text-muted-foreground">{t("Pencere ve menü geçişleri canlandırılmaz. Kapalıyken sistemin hareket ayarına uyulur.", "Window and menu transitions are not animated. When off, the system motion setting is followed.")}</span>
        </span>
      </label>
      {error && (
        <p role="alert" className="text-xs text-destructive">
          {error}
        </p>
      )}
    </section>
  );
}
