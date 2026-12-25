import { useSyncExternalStore } from "react";
import { engine, type Appearance, type ColorScheme, type FontChoice, type ResolvedTheme } from "@/lib/engine";
import { t } from "@/lib/i18n";

/**
 * Görünüm (O01) ve tema sistemi (O02). Renk kipi ve arayüz boyutu Rust'ta pencereye uygulanır;
 * burada yazı tipi, yazı boyutu, kenar yumuşatma, hareket ve tema belirteçleri CSS'e geçer
 * (`index.css`: `--color-*`, `--font-sans`, `--yazi`, `--theme-*`, `html[data-*]`).
 */

export const DEFAULT: Appearance = {
  scheme: "system",
  theme: "akis",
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
let currentTheme: ResolvedTheme | null = null;
let darkQuery: MediaQueryList | null = null;
let systemDark = typeof window !== "undefined" && typeof window.matchMedia === "function" ? window.matchMedia("(prefers-color-scheme: dark)").matches : false;
const subs = new Set<() => void>();

function notify() {
  subs.forEach((f) => f());
}

function resolveDark(scheme: ColorScheme): boolean {
  if (scheme === "dark") return true;
  if (scheme === "light") return false;
  return systemDark;
}

function applyThemeTokens(a: Appearance, theme: ResolvedTheme | null) {
  if (!theme) return;
  const root = document.documentElement;
  const dark = resolveDark(a.scheme);
  const pal = dark ? theme.dark : theme.light;
  root.toggleAttribute("data-karanlik", dark);
  root.style.setProperty("--color-background", pal.background);
  root.style.setProperty("--color-foreground", pal.foreground);
  root.style.setProperty("--color-muted", pal.muted);
  root.style.setProperty("--color-muted-foreground", pal.muted_foreground);
  root.style.setProperty("--color-border", pal.border);
  root.style.setProperty("--color-primary", pal.primary);
  root.style.setProperty("--color-primary-foreground", pal.primary_foreground);
  root.style.setProperty("--color-secondary", pal.secondary);
  root.style.setProperty("--color-secondary-foreground", pal.secondary_foreground);
  root.style.setProperty("--color-accent", pal.accent);
  root.style.setProperty("--color-accent-foreground", pal.accent_foreground);
  root.style.setProperty("--color-destructive", pal.destructive);
  root.style.setProperty("--color-success", pal.success);
  root.style.setProperty("--color-ring", pal.ring);
  root.style.setProperty("--theme-radius", `${theme.metrics.radius}px`);
  root.style.setProperty("--theme-border-w", `${theme.metrics.border_width}px`);
  root.style.setProperty("--theme-ring-w", `${theme.controls.focus_ring}px`);
  root.dataset.theme = theme.id;
  root.dataset.density = theme.metrics.density;
  root.dataset.controls = theme.controls.style;
  root.dataset.icons = theme.icons;
  root.toggleAttribute("data-high-contrast", theme.high_contrast);
}

function apply(a: Appearance) {
  current = a;
  const root = document.documentElement;
  root.style.setProperty("--font-sans", fontStack(a));
  root.style.setProperty("--yazi", String(a.text / 100));
  root.toggleAttribute("data-sistem-yumusatma", a.system_smoothing);
  root.toggleAttribute("data-az-hareket", a.reduce_motion);
  applyThemeTokens(a, currentTheme);
  notify();
}

function applyTheme(theme: ResolvedTheme) {
  currentTheme = theme;
  applyThemeTokens(current, theme);
  notify();
}

function subscribe(f: () => void) {
  subs.add(f);
  return () => void subs.delete(f);
}

export function useAppearance(): Appearance {
  return useSyncExternalStore(subscribe, () => current);
}

export function useResolvedTheme(): ResolvedTheme | null {
  return useSyncExternalStore(subscribe, () => currentTheme);
}

export function useIsDark(): boolean {
  return useSyncExternalStore(subscribe, () => resolveDark(current.scheme));
}

/** Kayıtlı görünümü ve temayı uygular, değişiklikleri izler. İlk yükleme beklenebilir (yanıp sönme olmasın). */
export async function startAppearance(): Promise<void> {
  if (!darkQuery && typeof window !== "undefined" && typeof window.matchMedia === "function") {
    darkQuery = window.matchMedia("(prefers-color-scheme: dark)");
    systemDark = darkQuery.matches;
    darkQuery.addEventListener("change", (e) => {
      systemDark = e.matches;
      applyThemeTokens(current, currentTheme);
      notify();
    });
  }
  void engine.onAppearance(apply);
  void engine.onTheme(applyTheme);
  try {
    const [a, th] = await Promise.race([
      Promise.all([engine.appearance(), engine.themeActive()]),
      new Promise<never>((_, no) => setTimeout(() => no(new Error("zaman aşımı")), 800)),
    ]);
    currentTheme = th;
    apply(a);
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
