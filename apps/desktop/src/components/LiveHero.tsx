import { useEffect, useRef, useState } from "react";
import { AnimatePresence, motion } from "motion/react";
import { glowOf } from "@/components/add/parts";
import { t } from "@/lib/i18n";
import { formatEta, formatSpeed } from "@/lib/utils";
import type { Item } from "@/lib/view";

/** Grafikte tutulan örnek sayısı (en çok saniyede bir). */
const SAMPLES = 60;
/** Son indirme bitince üst alan bu kadar daha durur; küçük dosyalarda açılıp kapanmasın. */
const LINGER = 1200;

/** Süren indirme varsa `true`; bitince `LINGER` kadar daha. */
export function useLive(active: number): boolean {
  const [live, setLive] = useState(active > 0);
  useEffect(() => {
    if (active > 0) return setLive(true);
    const id = setTimeout(() => setLive(false), LINGER);
    return () => clearTimeout(id);
  }, [active]);
  return live;
}

/**
 * Pencerenin üstündeki ışık: renkleri inen dosyaların türünden gelir, indirme bitince söner.
 * Yalnızca süstür; anlam taşımaz. Sabit bir renk geçişidir (bulanıklaştırma ve süren animasyon
 * yok): bir kez çizilir, sonra ekran kartına iş çıkarmaz (docs/PERF.md).
 */
export function Glow({ items, live }: { items: Item[]; live: boolean }) {
  const seen = [...new Set(items.filter((x) => x.status === "running").map((x) => glowOf(x.category)))];
  // Sönerken son renkler kalır.
  const last = useRef(["#0a7aff", "#6f5cff", "#35c3f0"]);
  if (seen.length) last.current = [seen[0], seen[1] ?? "#6f5cff", seen[2] ?? "#0a7aff"];
  const [a, b, c] = last.current;
  return <div aria-hidden className="isik" data-canli={live || undefined} style={{ "--isik-a": a, "--isik-b": b, "--isik-c": c } as React.CSSProperties} />;
}

/** Hız eğrisi: noktaların ortasından geçen yumuşak yol. */
function curve(v: number[], w: number, h: number): string {
  const max = Math.max(...v, 1) * 1.12;
  const p = v.map((y, i) => [(i / (v.length - 1)) * w, h - (y / max) * h] as const);
  let d = `M${p[0][0].toFixed(1)} ${p[0][1].toFixed(1)}`;
  for (let i = 1; i < p.length; i++) {
    const mx = (p[i - 1][0] + p[i][0]) / 2;
    d += ` C${mx.toFixed(1)} ${p[i - 1][1].toFixed(1)} ${mx.toFixed(1)} ${p[i][1].toFixed(1)} ${p[i][0].toFixed(1)} ${p[i][1].toFixed(1)}`;
  }
  return d;
}

/** Sade görünümün üst alanı: toplam hız, kalan süre ve son bir dakikanın grafiği. */
export function LiveHero({ items, live, bps }: { items: Item[]; live: boolean; bps: number }) {
  // Ayrı zamanlayıcı yok: örnek, liste zaten çizilirken alınır (App ilerlemeyi saniyede bir işler).
  const samples = useRef<{ at: number; v: number[] }>({ at: 0, v: [] });
  const s = samples.current;
  if (!live) samples.current = { at: 0, v: [] };
  else if (performance.now() - s.at > 900) samples.current = { at: performance.now(), v: [...s.v, bps].slice(-SAMPLES) };
  const history = samples.current.v;

  const running = items.filter((x) => x.status === "running");
  // Boyutu bilinmeyen indirme varsa toplam kalan süre söylenemez.
  const left = running.every((x) => x.size) ? running.reduce((n, x) => n + Math.max(0, x.size! - x.downloaded), 0) : null;
  const eta = left && bps > 0 ? formatEta(left / bps) : null;
  const [value, unit] = split(formatSpeed(bps));
  const line = history.length > 2 ? curve(history, 300, 56) : null;

  return (
    <AnimatePresence initial={false}>
      {live && (
        <motion.section
          key="canli"
          aria-label={t("Şu an inenler", "Downloading now")}
          initial={{ height: 0, opacity: 0 }}
          animate={{ height: "auto", opacity: 1 }}
          exit={{ height: 0, opacity: 0 }}
          transition={{ duration: 0.32, ease: [0.2, 0.9, 0.3, 1] }}
          className="shrink-0 overflow-hidden"
          data-tauri-drag-region
        >
          <div className="pointer-events-none flex items-end gap-6 px-6 pt-2 pb-3">
            <div className="shrink-0">
              <p className="text-13 font-medium text-foreground/75">
                {running.length > 0 ? t(`${running.length} dosya iniyor`, `Downloading ${running.length} ${running.length === 1 ? "file" : "files"}`) : t("Bitti", "Done")}
                {eta && t(` · ${eta} kaldı`, ` · ${eta} left`)}
              </p>
              <p className="flex items-baseline gap-1.5 leading-none">
                <span className="text-[calc(50px*var(--yazi,1))] font-bold tracking-[-0.045em] tabular-nums">{value}</span>
                <span className="text-lg font-semibold text-foreground/70">{unit}</span>
              </p>
            </div>
            <svg viewBox="0 0 300 58" preserveAspectRatio="none" className="h-14 min-w-0 flex-1 overflow-visible" aria-hidden>
              {line && (
                <>
                  <defs>
                    <linearGradient id="akis-hiz" x1="0" y1="0" x2="0" y2="1">
                      <stop offset="0" stopColor="var(--color-primary)" stopOpacity="0.28" />
                      <stop offset="1" stopColor="var(--color-primary)" stopOpacity="0" />
                    </linearGradient>
                  </defs>
                  <path d={`${line} V58 H0 Z`} fill="url(#akis-hiz)" />
                  <path d={line} fill="none" className="stroke-primary" strokeWidth={2.5} strokeLinecap="round" vectorEffect="non-scaling-stroke" />
                </>
              )}
            </svg>
          </div>
        </motion.section>
      )}
    </AnimatePresence>
  );
}

/** "84,2 MB/sn" → ["84,2", "MB/sn"]. */
function split(s: string): [string, string] {
  const i = s.lastIndexOf(" ");
  return i < 0 ? [s, ""] : [s.slice(0, i), s.slice(i + 1)];
}
