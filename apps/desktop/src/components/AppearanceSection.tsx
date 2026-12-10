import { useEffect, useId, useState, type ReactNode } from "react";
import { Minus, Monitor, Moon, Plus, Sun } from "lucide-react";
import { TEXT_SIZES, ZOOM, fontStack, updateAppearance, useAppearance, zoomStep } from "@/lib/appearance";
import type { Appearance, ColorScheme, FontChoice } from "@/lib/engine";
import { cn } from "@/lib/utils";

const mac = navigator.platform.includes("Mac");
const mod = mac ? "⌘" : "Ctrl+";

const SCHEMES: { id: ColorScheme; label: string; icon: typeof Sun }[] = [
  { id: "system", label: "Sisteme uy", icon: Monitor },
  { id: "light", label: "Açık", icon: Sun },
  { id: "dark", label: "Koyu", icon: Moon },
];
const FONTS: { id: FontChoice; label: string }[] = [
  { id: "system", label: "Sistem yazı tipi" },
  { id: "rounded", label: "Yuvarlak" },
  { id: "serif", label: "Tırnaklı" },
  { id: "mono", label: "Eş aralıklı" },
  { id: "custom", label: "Başka…" },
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
        Görünüm
      </h3>
      <Row label="Renk kipi">
        <Segmented label="Renk kipi" value={a.scheme} options={SCHEMES} onChange={(scheme) => set({ scheme })} />
      </Row>
      <Row label="Arayüz boyutu" hint={`${mod}+ büyütür, ${mod}− küçültür, ${mod}0 gerçek boyuta döner.`}>
        <div className="inline-flex w-fit items-center gap-0.5 rounded-lg bg-muted p-0.5" role="group" aria-label="Arayüz boyutu">
          <button type="button" className={stepBtn} aria-label="Küçült" disabled={a.zoom <= ZOOM.min} onClick={() => zoomStep(-1)}>
            <Minus className="size-3.5" />
          </button>
          <output aria-live="polite" className="min-w-12 text-center text-xs font-medium tabular-nums">
            %{a.zoom}
          </output>
          <button type="button" className={stepBtn} aria-label="Büyüt" disabled={a.zoom >= ZOOM.max} onClick={() => zoomStep(1)}>
            <Plus className="size-3.5" />
          </button>
          {a.zoom !== 100 && (
            <button type="button" className="ml-1 rounded-md px-2 py-1 text-xs text-muted-foreground outline-none hover:bg-background hover:text-foreground focus-visible:ring-2 focus-visible:ring-ring" onClick={() => zoomStep(0)}>
              Gerçek boyut
            </button>
          )}
        </div>
      </Row>
      <Row label="Yazı tipi" htmlFor={ids.font}>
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
            aria-label="Yazı tipinin adı"
            placeholder="Yüklü bir yazı tipinin adı, örneğin Inter"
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
      <Row label="Yazı boyutu">
        <Segmented label="Yazı boyutu" value={a.text} options={TEXT_SIZES.map((t) => ({ id: t.value as number, label: t.label }))} onChange={(text) => set({ text })} />
      </Row>
      {mac && (
        <label htmlFor={ids.smooth} className="flex items-start gap-2 text-sm">
          <input id={ids.smooth} type="checkbox" className="mt-1" checked={a.system_smoothing} onChange={(e) => set({ system_smoothing: e.target.checked })} />
          <span>
            Sistemin kenar yumuşatması
            <span className="block text-xs text-muted-foreground">Kapalıyken yazılar ince, gri tonlu yumuşatılır. Açıkken macOS'un kendi yumuşatması kullanılır; yazılar biraz daha kalın görünür.</span>
          </span>
        </label>
      )}
      <label htmlFor={ids.motion} className="flex items-start gap-2 text-sm">
        <input id={ids.motion} type="checkbox" className="mt-1" checked={a.reduce_motion} onChange={(e) => set({ reduce_motion: e.target.checked })} />
        <span>
          Hareketi azalt
          <span className="block text-xs text-muted-foreground">Pencere ve menü geçişleri canlandırılmaz. Kapalıyken sistemin hareket ayarına uyulur.</span>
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
