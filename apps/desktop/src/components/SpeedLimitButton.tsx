import { useCallback, useEffect, useId, useLayoutEffect, useRef, useState } from "react";
import { AnimatePresence, motion } from "motion/react";
import { Check, Gauge, SlidersHorizontal } from "lucide-react";
import { errorText } from "@/lib/engine";
import { throttleApi, type ThrottleConfig } from "@/lib/engineExtra";
import { t } from "@/lib/i18n";
import { cn, formatSpeed, mbpsInput, parseMbps } from "@/lib/utils";

const MB = 1_000_000;
const PRESETS = [1 * MB, 5 * MB];

type Choice = "none" | "custom" | number;

/** Tam MB/sn değerler kısa yazılır ("1 MB/sn", "1,0 MB/sn" değil); ötekiler formatSpeed ile. */
function limitText(bps: number): string {
  return bps % MB === 0 ? `${bps / MB} ${t("MB/sn", "MB/s")}` : formatSpeed(bps);
}

function choiceOf(c: ThrottleConfig): Choice {
  if (!c.enabled || c.global_bps <= 0) return "none";
  return PRESETS.includes(c.global_bps) ? c.global_bps : "custom";
}

/** Çekirdekteki `ThrottleWindow::matches_hour` ile aynı: başlangıç = bitiş bütün gün demek. */
function inWindow(h: number, start: number, end: number): boolean {
  const s = start % 24;
  const e = end % 24;
  if (s === e) return true;
  return s < e ? h >= s && h < e : h >= s || h < e;
}

/**
 * Şu an geçerli genel sınır: genel sınırla o saate denk gelen pencerelerin en sıkısı
 * (çekirdekteki `effective_limit_bps` gibi), yoksa "yalnızca bu indirme".
 */
function activeLimit(c: ThrottleConfig): { kind: "global" | "window" | "focus"; bps: number; name?: string } | null {
  if (!c.enabled) return null;
  const h = new Date().getHours();
  let best: { kind: "global" | "window"; bps: number; name?: string } | null = c.global_bps > 0 ? { kind: "global", bps: c.global_bps } : null;
  for (const w of c.windows) {
    if (w.limit_bps > 0 && inWindow(h, w.start_hour, w.end_hour) && (!best || w.limit_bps < best.bps)) best = { kind: "window", bps: w.limit_bps, name: w.name };
  }
  if (best) return best;
  if (c.only_this_download !== null) return { kind: "focus", bps: 0 };
  return null;
}

/**
 * Alt şeritteki hız düğmesi (Sadeleştirme Aşama 3): Sınırsız / 1 MB/sn / 5 MB/sn / Özel….
 * Genel sınırı değiştirir; saat pencereleri ve kota olduğu gibi kalır. Etkin bir sınır varsa
 * düğme renklenir. Ayrıntılar için hız sınırı penceresini açar.
 */
export function SpeedLimitButton({ refreshKey, onMore }: { refreshKey: unknown; onMore: () => void }) {
  const [cfg, setCfg] = useState<ThrottleConfig | null>(null);
  const [open, setOpen] = useState(false);
  const [custom, setCustom] = useState("");
  const [error, setError] = useState<string | null>(null);
  const btn = useRef<HTMLButtonElement>(null);
  const box = useRef<HTMLDivElement>(null);
  const [pos, setPos] = useState({ right: 8, bottom: 32 });
  const titleId = useId();
  const customId = useId();

  const load = useCallback(() => {
    throttleApi
      .get()
      .then((c) => {
        setCfg(c);
        setCustom(mbpsInput(c.enabled ? c.global_bps : 0));
      })
      .catch(() => {});
  }, []);

  // Hız sınırı penceresi kapanınca, menü açılınca ve pencere öne gelince yeniden okunur.
  useEffect(load, [load, refreshKey]);
  useEffect(() => {
    window.addEventListener("focus", load);
    return () => window.removeEventListener("focus", load);
  }, [load]);

  useLayoutEffect(() => {
    if (!open || !btn.current) return;
    const r = btn.current.getBoundingClientRect();
    setPos({ right: Math.max(8, window.innerWidth - r.right), bottom: Math.max(8, window.innerHeight - r.top + 6) });
    box.current?.querySelector<HTMLElement>("[aria-checked=true]")?.focus();
  }, [open]);

  useEffect(() => {
    if (!open) return;
    const off = (e: MouseEvent) => {
      const el = e.target as HTMLElement;
      if (!el.closest("[data-akis-speed]")) setOpen(false);
    };
    const key = (e: KeyboardEvent) => {
      if (e.key === "Escape") {
        e.stopPropagation();
        setOpen(false);
        btn.current?.focus();
      }
    };
    const close = () => setOpen(false);
    window.addEventListener("mousedown", off, true);
    window.addEventListener("keydown", key, true);
    window.addEventListener("resize", close);
    return () => {
      window.removeEventListener("mousedown", off, true);
      window.removeEventListener("keydown", key, true);
      window.removeEventListener("resize", close);
    };
  }, [open]);

  async function apply(bps: number) {
    if (!cfg) return;
    setError(null);
    try {
      // Sınırsız yalnızca genel sınırı kaldırır; saat pencereleri ve kota açık kalır.
      const next = bps > 0 ? { ...cfg, enabled: true, global_bps: bps } : { ...cfg, global_bps: 0 };
      const saved = await throttleApi.set(next);
      setCfg(saved);
      setCustom(mbpsInput(saved.enabled ? saved.global_bps : 0));
      setOpen(false);
    } catch (e) {
      setError(errorText(e));
    }
  }

  function applyCustom() {
    const bps = parseMbps(custom);
    if (bps === null) return setError(t("Geçerli bir sayı yazın, ör. 2,5", "Enter a valid number, e.g. 2.5"));
    apply(bps);
  }

  if (!cfg) return null;
  const limit = activeLimit(cfg);
  const choice = choiceOf(cfg);
  const label = !limit
    ? t("Sınırsız", "Unlimited")
    : limit.kind === "focus"
      ? t("Tek indirmeye öncelik", "One download first")
      : t(`En çok ${limitText(limit.bps)}`, `Up to ${limitText(limit.bps)}`);
  const title = !limit
    ? t("Hız sınırı yok. Sınır koymak için tıklayın.", "No speed limit. Click to set one.")
    : limit.kind === "window"
      ? t(`"${limit.name}" saat penceresinin sınırı şu an geçerli.`, `The "${limit.name}" time window limit applies now.`)
      : limit.kind === "focus"
        ? t("Seçili indirme dışındakiler yavaşlatıldı.", "Downloads other than the chosen one are slowed down.")
        : t("Genel hız sınırı açık.", "Global speed limit is on.");

  const option = (value: Choice, text: string, onPick: () => void) => (
    <button
      type="button"
      role="menuitemradio"
      aria-checked={choice === value}
      onClick={onPick}
      className="flex w-full items-center gap-2 rounded-md px-2 py-1.5 text-left hover:bg-muted focus-visible:bg-muted focus-visible:outline-none"
    >
      <Check className={cn("size-3.5 shrink-0 text-primary", choice !== value && "invisible")} aria-hidden />
      {text}
    </button>
  );

  return (
    <>
      <button
        ref={btn}
        type="button"
        data-akis-speed
        aria-haspopup="menu"
        aria-expanded={open}
        title={title}
        onClick={() => {
          if (!open) load();
          setError(null);
          setOpen(!open);
        }}
        className={cn(
          "inline-flex items-center gap-1 rounded-md px-1.5 py-0.5 transition-colors hover:bg-muted hover:text-foreground focus-visible:ring-2 focus-visible:ring-ring focus-visible:outline-none",
          limit && "bg-amber-500/12 text-amber-700 hover:bg-amber-500/20 dark:text-amber-300",
        )}
      >
        <Gauge className="size-3.5" aria-hidden />
        {label}
      </button>
      <AnimatePresence>
        {open && (
          <motion.div
            ref={box}
            data-akis-speed
            role="menu"
            aria-labelledby={titleId}
            initial={{ opacity: 0, y: 4, scale: 0.98 }}
            animate={{ opacity: 1, y: 0, scale: 1 }}
            exit={{ opacity: 0, y: 2, scale: 0.99 }}
            transition={{ duration: 0.14, ease: [0.2, 0.9, 0.3, 1] }}
            style={{ right: pos.right, bottom: pos.bottom }}
            className="fixed z-[60] w-60 rounded-xl border border-border/80 bg-background/90 p-1.5 text-13 text-foreground shadow-[0_16px_48px_-12px_rgb(0_0_0/0.35),0_0_0_0.5px_rgb(0_0_0/0.04)] backdrop-blur-xl backdrop-saturate-150"
          >
            <h3 id={titleId} className="px-2 pt-1 pb-1.5 text-xs font-semibold">{t("Genel hız sınırı", "Global speed limit")}</h3>
            {option("none", t("Sınırsız", "Unlimited"), () => apply(0))}
            {PRESETS.map((b) => option(b, limitText(b), () => apply(b)))}
            <form
              className="flex items-center gap-1.5 px-2 py-1.5"
              onSubmit={(e) => {
                e.preventDefault();
                applyCustom();
              }}
            >
              <Check className={cn("size-3.5 shrink-0 text-primary", choice !== "custom" && "invisible")} aria-hidden />
              <label htmlFor={customId} className="shrink-0">{t("Özel", "Custom")}</label>
              <input
                id={customId}
                type="text"
                inputMode="decimal"
                value={custom}
                placeholder={t("ör. 2,5", "e.g. 2.5")}
                onChange={(e) => setCustom(e.target.value)}
                className="h-7 min-w-0 flex-1 rounded-md border border-border bg-transparent px-2 tabular-nums outline-none focus-visible:ring-2 focus-visible:ring-ring"
              />
              <span className="shrink-0 text-xs text-muted-foreground">{t("MB/sn", "MB/s")}</span>
              <button type="submit" className="shrink-0 rounded-md px-1.5 py-0.5 text-xs font-medium text-primary hover:bg-primary/10">
                {t("Uygula", "Apply")}
              </button>
            </form>
            {limit?.kind === "window" && (
              <p className="px-2 pb-1 text-xs text-muted-foreground">
                {t(`Şu an "${limit.name}" saat penceresi ${limitText(limit.bps)} ile sınırlıyor.`, `The "${limit.name}" time window currently limits to ${limitText(limit.bps)}.`)}
              </p>
            )}
            {error && <p role="alert" className="px-2 pb-1 text-xs text-destructive">{error}</p>}
            <div className="my-1 h-px bg-border" />
            <button
              type="button"
              role="menuitem"
              onClick={() => {
                setOpen(false);
                onMore();
              }}
              className="flex w-full items-center gap-2 rounded-md px-2 py-1.5 text-left hover:bg-muted focus-visible:bg-muted focus-visible:outline-none"
            >
              <SlidersHorizontal className="size-3.5 shrink-0 text-muted-foreground" aria-hidden />
              {t("Saat pencereleri ve kota…", "Time windows and quota…")}
            </button>
          </motion.div>
        )}
      </AnimatePresence>
    </>
  );
}
