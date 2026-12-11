import { emit, listen } from "@tauri-apps/api/event";
import type { Language } from "@/lib/engine";

/**
 * Arayüz dili: yalnızca Türkçe ve İngilizce. Her metin yerinde çift yazılır: `t("Ekle", "Add")`.
 *
 * Dil modüller yüklenirken bilinmeli (bazı sabitler o anda kurulur); bu yüzden son seçim
 * `localStorage`'da tutulur ve tercih (`Preferences.language`) açılışta onunla karşılaştırılır.
 * Farklıysa ya da dil değişince tüm pencereler yeniden yüklenir.
 */

export type Lang = "tr" | "en";

const RTL_PREFIXES = ["ar", "fa", "he", "ur", "yi", "ps", "sd"];

export function isRtlLocale(tag?: string): boolean {
  const t0 = (tag ?? document.documentElement.lang ?? navigator.language ?? "").toLowerCase();
  return RTL_PREFIXES.some((p) => t0 === p || t0.startsWith(`${p}-`));
}

const KEY = "akis-dil";
const EVENT = "akis://language";

/** Sistem dili Türkçeyse Türkçe, değilse İngilizce. */
export function systemLang(): Lang {
  return (navigator.language || "").toLowerCase().startsWith("tr") ? "tr" : "en";
}

export function resolve(pref: Language | undefined | null): Lang {
  return pref === "tr" || pref === "en" ? pref : systemLang();
}

function cached(): Lang {
  try {
    const v = localStorage.getItem(KEY);
    if (v === "tr" || v === "en") return v;
  } catch {
    // localStorage yoksa sistem dili.
  }
  return systemLang();
}

let current: Lang = cached();
document.documentElement.lang = current;
document.documentElement.dir = isRtlLocale(current) ? "rtl" : "ltr";

export const lang = (): Lang => current;
export const isEn = () => current === "en";
export const isRtl = () => document.documentElement.dir === "rtl";
/** `Intl` / `toLocale…` için bölge. */
export const locale = () => (current === "en" ? "en-US" : "tr-TR");
/** Bölgesel sayı biçimlendirme (`10.200` / `10,200`). */
export const formatNumber = (n: number, maxFractionDigits = 2) =>
  new Intl.NumberFormat(locale(), { maximumFractionDigits: maxFractionDigits }).format(n);

/** Şu anki dildeki metin. Türkçe her zaman önce yazılır. */
export function t(tr: string, en: string): string {
  return current === "en" ? en : tr;
}

/** Sayıya göre İngilizce tekil / çoğul; Türkçede tek biçim. `n` metne yazılmaz. */
export function plural(n: number, tr: string, one: string, other: string): string {
  return current === "en" ? (n === 1 ? one : other) : tr;
}

function remember(l: Lang) {
  try {
    localStorage.setItem(KEY, l);
  } catch {
    // Yazılamazsa her açılışta tercihten okunur.
  }
}

/**
 * Kayıtlı tercihi okur; önbellekteki dil tutmuyorsa sayfayı yeniden yükler. Dil değişince
 * gelen olayı dinler (tüm pencereler). Açılışta, ilk çizimden önce çağrılır.
 */
export async function startLanguage(read: () => Promise<{ language?: Language }>): Promise<void> {
  void listen<Lang>(EVENT, (e) => {
    if (e.payload !== current) {
      remember(e.payload);
      location.reload();
    }
  });
  try {
    const want = resolve((await read()).language);
    if (want !== current) {
      remember(want);
      location.reload();
      // Yeniden yüklenirken eski dille çizilmesin.
      await new Promise(() => {});
    }
  } catch {
    // Tercih okunamazsa önbellekteki dil.
  }
}

/** Tercih kaydedildikten sonra: dil değiştiyse tüm pencereler yeni dille yeniden yüklenir. */
export function applyLanguage(pref: Language) {
  const want = resolve(pref);
  if (want === current) return;
  remember(want);
  void emit(EVENT, want);
}
