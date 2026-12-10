import { useSyncExternalStore } from "react";
import { engine, type Appearance, type FontChoice } from "@/lib/engine";
import { t } from "@/lib/i18n";

/**
 * Görünüm (O01). Renk kipi ve arayüz boyutu Rust'ta pencereye uygulanır; burada yazı tipi,
 * yazı boyutu, kenar yumuşatma ve hareket CSS'e geçer (`index.css`: `--font-sans`, `--yazi`,
 * `html[data-sistem-yumusatma]`, `html[data-az-hareket]`).
 */

export const DEFAULT: Appearance = {
  scheme: "system",
  zoom: 100,
  font: "system",
  font_name: "",
  text: 100,
  system_smoothing: false,
  reduce_motion: false,
};
export const ZOOM = { min: 100, max: 200, step: 10 } as const;
export const TEXT_SIZES = [
  { value: 85, label: t("Küçük", "Small") },
  { value: 100, label: t("Normal", "Normal") },
  { value: 115, label: t("Büyük", "Large") },
  { value: 130, label: t("Daha büyük", "Larger") },
] as const;

const SYSTEM = `-apple-system, BlinkMacSystemFont, "Segoe UI", system-ui, sans-serif`;
const STACKS: Record<Exclude<FontChoice, "custom">, string> = {
  system: SYSTEM,
  rounded: `ui-rounded, "SF Pro Rounded", "Nunito", "Varela Round", ${SYSTEM}`,
  serif: `ui-serif, "New York", Charter, Georgia, "Times New Roman", serif`,
  mono: `ui-monospace, "SF Mono", "Cascadia Mono", Menlo, Consolas, "DejaVu Sans Mono", monospace`,
};

export function fontStack(a: Pick<Appearance, "font" | "font_name">): string {
  // Ad Rust'ta süzüldü (tırnak, ters bölü, noktalı virgül yok); yine de tırnak içinde verilir.
  return a.font === "custom" && a.font_name ? `"${a.font_name.replace(/["\\]/g, "")}", ${SYSTEM}` : STACKS[a.font === "custom" ? "system" : a.font];
}

let current: Appearance = DEFAULT;
const subs = new Set<() => void>();

function apply(a: Appearance) {
  current = a;
  const root = document.documentElement;
  root.style.setProperty("--font-sans", fontStack(a));
  root.style.setProperty("--yazi", String(a.text / 100));
  root.toggleAttribute("data-sistem-yumusatma", a.system_smoothing);
  root.toggleAttribute("data-az-hareket", a.reduce_motion);
  subs.forEach((f) => f());
}

function subscribe(f: () => void) {
  subs.add(f);
  return () => void subs.delete(f);
}

export function useAppearance(): Appearance {
  return useSyncExternalStore(subscribe, () => current);
}

/** Kayıtlı görünümü uygular ve değişiklikleri izler. İlk yükleme beklenebilir (yanıp sönme olmasın). */
export async function startAppearance(): Promise<void> {
  void engine.onAppearance(apply);
  try {
    apply(await Promise.race([engine.appearance(), new Promise<Appearance>((_, no) => setTimeout(() => no(new Error("zaman aşımı")), 800))]));
  } catch {
    // Görünüm okunamazsa varsayılanla açılır.
  }
}

/** Değiştirir ve kaydeder; Rust düzeltilmiş değeri olayla geri yollar. */
export function updateAppearance(patch: Partial<Appearance>): Promise<Appearance> {
  const next = { ...current, ...patch };
  const before = current;
  apply(next);
  return engine.setAppearance(next).then(
    (a) => (apply(a), a),
    (e) => {
      apply(before);
      throw e;
    },
  );
}

/** ⌘+ / ⌘− / ⌘0 (Ctrl ile): bir adım büyüt, küçült ya da gerçek boyut. */
export function zoomStep(step: -1 | 0 | 1) {
  const zoom = step === 0 ? 100 : Math.min(ZOOM.max, Math.max(ZOOM.min, current.zoom + step * ZOOM.step));
  if (zoom !== current.zoom) void updateAppearance({ zoom }).catch(() => {});
}
