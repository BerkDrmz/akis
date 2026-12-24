import { useState, type ReactNode } from "react";
import { AnimatePresence, motion } from "motion/react";
import { ChevronRight, FolderOpen, TriangleAlert } from "lucide-react";
import { Button } from "@/components/ui/button";
import { field } from "@/components/ui/dialog";
import { engine, errorText, type AudioOutputFormat, type VideoError, type VideoPreferences } from "@/lib/engine";
import { t } from "@/lib/i18n";
import { cn, formatBytes } from "@/lib/utils";
import type { Quality, QualityOption } from "@/lib/video";

export const small = cn(field, "h-8 text-xs");

export const audioFormats = (): { value: AudioOutputFormat; label: string }[] => [
  { value: "mp3_vbr", label: t("MP3 · en iyi kalite", "MP3 · best quality") },
  { value: "mp3_320", label: "MP3 · 320 kbps" },
  { value: "mp3_256", label: "MP3 · 256 kbps" },
  { value: "mp3_192", label: "MP3 · 192 kbps" },
  { value: "mp3_128", label: "MP3 · 128 kbps" },
  { value: "original", label: t("Özgün ses (dönüştürmeden)", "Original audio (no conversion)") },
  { value: "opus_copy", label: "Opus" },
  { value: "flac", label: t("FLAC (kayıpsız)", "FLAC (lossless)") },
];

export function formatDuration(secs: number | null | undefined): string {
  if (secs == null || !Number.isFinite(secs) || secs < 0) return "";
  const total = Math.floor(secs);
  const h = Math.floor(total / 3600);
  const m = Math.floor((total % 3600) / 60);
  const s = String(total % 60).padStart(2, "0");
  return h > 0 ? `${h}:${String(m).padStart(2, "0")}:${s}` : `${m}:${s}`;
}

/** "1:02:03", "2:15" ya da saniye. */
export function parseTime(raw: string): number | null {
  const s = raw.trim();
  if (!s) return null;
  const parts = s.split(":").map(Number);
  if (parts.length > 3 || parts.some((n) => !Number.isFinite(n) || n < 0)) return null;
  return parts.reduce((acc, n) => acc * 60 + n, 0);
}

const isVideoError = (e: unknown): e is VideoError => typeof e === "object" && e !== null && "title" in e && "why" in e;

export type Problem = { title: string; why: string; raw: string | null; code: string | null };
export const problemOf = (e: unknown): Problem =>
  isVideoError(e) ? { title: e.title, why: e.why, raw: e.raw, code: e.code } : { title: errorText(e), why: "", raw: null, code: null };

/** Hata: ne oldu, ne yapılmalı; ham metin istenirse. */
export function ProblemCard({ p, children }: { p: Problem; children?: ReactNode }) {
  const [open, setOpen] = useState(false);
  return (
    <div role="alert" className="grid gap-2 rounded-xl bg-destructive/6 p-3 ring-1 ring-destructive/15 ring-inset">
      <div className="flex items-start gap-2.5">
        <span className="grid size-7 shrink-0 place-items-center rounded-lg bg-destructive/12 text-destructive">
          <TriangleAlert className="size-3.5" aria-hidden />
        </span>
        <div className="min-w-0">
          <h3 className="text-13 leading-snug font-semibold">{p.title}</h3>
          {p.why && <p className="mt-0.5 text-xs leading-relaxed text-muted-foreground">{p.why}</p>}
        </div>
      </div>
      <div className="flex flex-wrap items-center gap-1.5">
        {children}
        {p.raw && (
          <button
            type="button"
            aria-expanded={open}
            onClick={() => setOpen((o) => !o)}
            className="ml-auto flex items-center gap-1 rounded text-11 text-muted-foreground outline-none hover:text-foreground focus-visible:ring-2 focus-visible:ring-ring"
          >
            <ChevronRight className={cn("size-3 transition-transform", open && "rotate-90")} aria-hidden /> {t("Ayrıntı", "Details")}
          </button>
        )}
      </div>
      {open && <p className="font-mono text-11 leading-relaxed break-words text-muted-foreground select-text">{p.raw}</p>}
    </div>
  );
}

/** Kalite düğmeleri; altlarında beklenen boyut. */
export function QualityPicker({ options, value, onChange, scale = 1 }: { options: QualityOption[]; value: Quality; onChange: (q: Quality) => void; /** Kesim seçiliyse boyut oranı. */ scale?: number }) {
  return (
    <div role="radiogroup" aria-label={t("Kalite", "Quality")} className="grid grid-cols-[repeat(auto-fill,minmax(7.25rem,1fr))] gap-2">
      {options.map((o, i) => {
        const on = o.id === value;
        return (
          <button
            key={o.id}
            type="button"
            role="radio"
            aria-checked={on}
            tabIndex={on ? 0 : -1}
            onClick={() => onChange(o.id)}
            onKeyDown={(e) => {
              const step = e.key === "ArrowRight" || e.key === "ArrowDown" ? 1 : e.key === "ArrowLeft" || e.key === "ArrowUp" ? -1 : 0;
              if (!step) return;
              e.preventDefault();
              const n = (i + step + options.length) % options.length;
              onChange(options[n].id);
              (e.currentTarget.parentElement?.children[n] as HTMLElement | undefined)?.focus();
            }}
            className={cn(
              "grid gap-0.5 rounded-lg px-3 py-2 text-left ring-1 transition-[background-color,box-shadow] outline-none ring-inset focus-visible:ring-2 focus-visible:ring-ring",
              on ? "bg-primary/10 ring-primary" : "ring-border hover:bg-accent",
            )}
          >
            <span className={cn("truncate text-13 font-medium", on && "text-primary")}>{o.label}</span>
            <span className="text-11 text-muted-foreground tabular-nums">{[o.note, o.size ? `~${formatBytes(o.size * scale)}` : o.note ? null : t("boyut bilinmiyor", "size unknown")].filter(Boolean).join(" · ")}</span>
          </button>
        );
      })}
    </div>
  );
}

/** Kaydedilecek klasör: yol yazısı ve "Değiştir". */
export function FolderRow({ dir, onDir }: { dir: string; onDir: (d: string) => void }) {
  return (
    <div className="flex items-center gap-2 text-xs">
      <FolderOpen className="size-4 shrink-0 text-muted-foreground" aria-hidden />
      <span className="shrink-0 text-muted-foreground">{t("Klasör", "Folder")}</span>
      <span className="min-w-0 flex-1 truncate" title={dir}>{dir}</span>
      <Button
        size="sm"
        variant="ghost"
        className="h-7"
        onClick={async () => {
          const picked = await engine.pickFolder(dir || null);
          if (picked) onDir(picked);
        }}
      >
        {t("Değiştir…", "Change…")}
      </Button>
    </div>
  );
}

/** Açılıp kapanan bölüm. */
export function Disclosure({ label, hint, children, open: initial = false }: { label: string; hint?: string; children: ReactNode; open?: boolean }) {
  const [open, setOpen] = useState(initial);
  return (
    <div className="border-t border-border pt-2">
      <button
        type="button"
        aria-expanded={open}
        onClick={() => setOpen((o) => !o)}
        className="flex w-full items-center gap-1.5 rounded-md py-1 text-left text-xs font-medium outline-none focus-visible:ring-2 focus-visible:ring-ring"
      >
        <ChevronRight className={cn("size-3.5 text-muted-foreground transition-transform", open && "rotate-90")} aria-hidden />
        {label}
        {hint && !open && <span className="truncate font-normal text-muted-foreground">{hint}</span>}
      </button>
      <AnimatePresence initial={false}>
        {open && (
          <motion.div initial={{ height: 0, opacity: 0 }} animate={{ height: "auto", opacity: 1 }} exit={{ height: 0, opacity: 0 }} transition={{ duration: 0.18, ease: [0.2, 0.9, 0.3, 1] }} className="overflow-hidden">
            <div className="grid gap-4 px-0.5 pt-2 pb-1">{children}</div>
          </motion.div>
        )}
      </AnimatePresence>
    </div>
  );
}

export function Check({ checked, onChange, disabled, children }: { checked: boolean; onChange: (v: boolean) => void; disabled?: boolean; children: ReactNode }) {
  return (
    <label className={cn("flex items-center gap-2 text-xs", disabled && "opacity-50")}>
      <input type="checkbox" className="accent-primary" checked={checked} disabled={disabled} onChange={(e) => onChange(e.target.checked)} />
      {children}
    </label>
  );
}

const COOKIE_BROWSERS: [string, string][] = [
  ["safari", "Safari"],
  ["chrome", "Chrome"],
  ["firefox", "Firefox"],
  ["edge", "Edge"],
  ["brave", "Brave"],
  ["opera", "Opera"],
  ["vivaldi", "Vivaldi"],
  ["chromium", "Chromium"],
];

/** Oturum isteyen video ve galeriler: girişin yapıldığı tarayıcı. Çerezler saklanmaz, yalnızca indirirken okunur. */
export function Cookies({ prefs, savePrefs }: { prefs: VideoPreferences; savePrefs: (p: Partial<VideoPreferences>) => void }) {
  const [profile, setProfile] = useState(prefs.cookie_profile ?? "");
  return (
    <div className="grid gap-1.5">
      <div className="grid grid-cols-2 gap-3">
        <label className="grid gap-1 text-xs">
          <span className="text-muted-foreground">{t("Oturum açık olan tarayıcı", "Browser where you're signed in")}</span>
          <select value={prefs.cookie_browser ?? ""} onChange={(e) => savePrefs({ cookie_browser: e.target.value || null })} className={small}>
            <option value="">{t("Kullanma", "Don't use")}</option>
            {COOKIE_BROWSERS.map(([id, name]) => (
              <option key={id} value={id}>{name}</option>
            ))}
          </select>
        </label>
        {prefs.cookie_browser && (
          <label className="grid gap-1 text-xs">
            <span className="text-muted-foreground">{t("Tarayıcı profili (isteğe bağlı)", "Browser profile (optional)")}</span>
            <input value={profile} onChange={(e) => setProfile(e.target.value)} onBlur={() => savePrefs({ cookie_profile: profile.trim() || null })} placeholder="Default" className={small} />
          </label>
        )}
      </div>
      <p className="text-11 text-muted-foreground">{t("Yalnızca giriş isteyen içerikler için. Çerezler indirme sırasında okunur, Akış'ta saklanmaz.", "Only for content that needs sign-in. Cookies are read while downloading and never stored in Akış.")}</p>
    </div>
  );
}
