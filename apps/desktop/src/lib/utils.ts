import { clsx, type ClassValue } from "clsx";
import { extendTailwindMerge } from "tailwind-merge";
import { locale, t } from "@/lib/i18n";

/**
 * `index.css`teki ara yazı boyutları. Tanıtılmazsa birleştirici `text-13`ü renk sanır ve
 * `text-primary` ile yan yana gelince siler.
 */
const twMerge = extendTailwindMerge({
  extend: { classGroups: { "font-size": [{ text: ["10h", "11", "11h", "12", "12h", "13", "15", "17", "22", "26"] }] } },
});

export function cn(...inputs: ClassValue[]) {
  return twMerge(clsx(inputs));
}

const UNITS = ["B", "KB", "MB", "GB", "TB"];

/** Ondalık (1000 tabanlı) boyut, arayüz dilinin ondalık ayırıcısıyla. */
export function formatBytes(n: number): string {
  let v = n;
  let i = 0;
  while (v >= 1000 && i < UNITS.length - 1) {
    v /= 1000;
    i++;
  }
  return `${v.toLocaleString(locale(), { maximumFractionDigits: i === 0 ? 0 : 1 })} ${UNITS[i]}`;
}

/** Hız her yerde MB/sn ("2,4 MB/sn" / "2.4 MB/s"); 1'in altında iki, 100'ün üstünde hiç basamak. */
export function formatSpeed(bps: number): string {
  const unit = t("MB/sn", "MB/s");
  const v = Math.max(0, bps) / 1e6;
  const fmt = (n: number, d: number) => n.toLocaleString(locale(), { minimumFractionDigits: d, maximumFractionDigits: d });
  if (v === 0) return `0 ${unit}`;
  if (v < 0.01) return `< ${fmt(0.01, 2)} ${unit}`;
  return `${fmt(v, v >= 100 ? 0 : v >= 1 ? 1 : 2)} ${unit}`;
}

/** Sınır kutusundaki MB/sn değeri (bayt/sn'den); 0 ya da yoksa boş. */
export function mbpsInput(bps: number): string {
  if (!(bps > 0)) return "";
  return String(Math.round((bps / 1e6) * 100) / 100).replace(".", locale().startsWith("tr") ? "," : ".");
}

/** Kullanıcının yazdığı MB/sn'yi ("1,5" ya da "1.5") bayt/sn'ye çevirir; geçersizse null, boşsa 0. */
export function parseMbps(s: string): number | null {
  const x = s.trim().replace(",", ".");
  if (x === "") return 0;
  const n = Number(x);
  return Number.isFinite(n) && n >= 0 ? Math.round(n * 1e6) : null;
}

export function formatEta(seconds: number): string {
  if (!Number.isFinite(seconds) || seconds <= 0) return "—";
  const s = Math.round(seconds);
  const h = Math.floor(s / 3600);
  const m = Math.floor((s % 3600) / 60);
  const r = s % 60;
  if (h > 0) return t(`${h} sa ${m} dk`, `${h} h ${m} min`);
  if (m > 0) return t(`${m} dk ${r} sn`, `${m} min ${r} s`);
  return t(`${r} sn`, `${r} s`);
}
