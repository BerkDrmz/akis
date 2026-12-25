import { useEffect, useId, useRef, useState, type ReactNode } from "react";
import { AnimatePresence, motion } from "motion/react";
import { AppWindow, BookOpen, Box, ChevronDown, Disc3, File, FileArchive, FileText, Film, Folder, FolderOpen, Image, Magnet, Music, Sparkles, type LucideIcon } from "lucide-react";
import { engine } from "@/lib/engine";
import { cn, formatBytes } from "@/lib/utils";
import { t } from "@/lib/i18n";

export const ICONS: Record<string, LucideIcon> = {
  compressed: FileArchive,
  documents: FileText,
  ebooks: BookOpen,
  music: Music,
  video: Film,
  images: Image,
  programs: AppWindow,
  "disk-images": Disc3,
  "ai-models": Sparkles,
  "cad-3d": Box,
  torrents: Magnet,
  general: Folder,
};

/** Türün rengi: simgenin geçişi (açık, koyu). Canlı ışık da bu renklerden gelir. */
const HUES: Record<string, [string, string]> = {
  video: ["#ff7a59", "#f0386b"],
  music: ["#ffb02e", "#ff7a00"],
  images: ["#4bd98f", "#12a06a"],
  compressed: ["#8d7bff", "#5b45e8"],
  programs: ["#35c3f0", "#0a7aff"],
  documents: ["#6ea8ff", "#2f6be6"],
  ebooks: ["#d9a066", "#a86428"],
  "disk-images": ["#8794ab", "#525f78"],
  "ai-models": ["#e07bff", "#9b3df0"],
  "cad-3d": ["#3fd6c6", "#0e938c"],
  torrents: ["#5ccf6b", "#22883d"],
  general: ["#98a2b3", "#667085"],
};
const huesOf = (category: string | null) => HUES[category ?? "general"] ?? HUES.general;
/** Işığın rengi; gri türlerde canlı bir mavi (gri ışık kirli görünür). */
export const glowOf = (category: string | null) => (["general", "disk-images"].includes(category ?? "general") ? "#6f8bff" : huesOf(category)[0]);

/** Kategoriye göre dosya simgesi; türün renginde kare. `failed`: hata rengi. */
export function FileGlyph({ category, className, failed }: { category: string | null; className?: string; failed?: boolean }) {
  const Icon = (category && ICONS[category]) || File;
  const [a, b] = huesOf(category);
  return (
    <span
      className={cn("grid size-12 shrink-0 place-items-center rounded-2xl text-white shadow-[inset_0_0.5px_0_rgb(255_255_255/0.45)]", failed && "bg-destructive/12 text-destructive shadow-none", className)}
      style={failed ? undefined : { background: `linear-gradient(150deg, ${a}, ${b})` }}
      aria-hidden
    >
      <Icon className="size-6" strokeWidth={1.6} />
    </span>
  );
}

/** Adresin son parçası (çözülmüş) ya da ana bilgisayar. */
export function nameFromUrl(u: string): { name: string; host: string } {
  try {
    const x = new URL(u);
    const last = x.pathname.split("/").filter(Boolean).pop();
    return { name: last ? decodeURIComponent(last) : x.host, host: x.host };
  } catch {
    return { name: u, host: "" };
  }
}

/** Kaydırılan seçim göstergeli bölümlü düğme. */
export function Segmented<T extends string>({ value, options, onChange, label, className }: { value: T; options: { value: T; label: ReactNode }[]; onChange: (v: T) => void; label: string; className?: string }) {
  const id = useId();
  return (
    <div
      role="radiogroup"
      aria-label={label}
      className={cn("inline-flex rounded-full bg-dolgu p-[3px]", className)}
      onKeyDown={(e) => {
        // Radyo grubu: ok tuşları seçimi değiştirir, odak seçilene geçer.
        const step = e.key === "ArrowRight" || e.key === "ArrowDown" ? 1 : e.key === "ArrowLeft" || e.key === "ArrowUp" ? -1 : 0;
        if (!step) return;
        e.preventDefault();
        const i = options.findIndex((o) => o.value === value);
        const next = options[(i + step + options.length) % options.length];
        onChange(next.value);
        const group = e.currentTarget;
        requestAnimationFrame(() => group.querySelector<HTMLElement>('[aria-checked="true"]')?.focus());
      }}
    >
      {options.map((o) => {
        const on = o.value === value;
        return (
          <button
            key={o.value}
            type="button"
            role="radio"
            aria-checked={on}
            tabIndex={on ? 0 : -1}
            onClick={() => onChange(o.value)}
            className={cn(
              "relative h-7 rounded-full px-3.5 text-13 font-medium transition-colors focus-visible:ring-2 focus-visible:ring-ring focus-visible:outline-none",
              on ? "text-foreground" : "text-muted-foreground hover:text-foreground",
            )}
          >
            {on && <motion.span layoutId={`seg-${id}`} className="absolute inset-0 rounded-full bg-secili shadow-[0_1px_3px_rgb(0_0_0/0.16),0_0_0_0.5px_rgb(0_0_0/0.05)]" transition={{ type: "spring", stiffness: 500, damping: 38 }} />}
            <span className="relative flex items-center gap-1.5 [&_svg]:size-3.5">{o.label}</span>
          </button>
        );
      })}
    </div>
  );
}

/** Uzun yolun başını kısaltır: "…/İndirilenler/Video". */
export function shortPath(p: string, keep = 2) {
  const home = p.replace(/^\/Users\/[^/]+/, "~");
  const parts = home.split(/[\\/]/).filter(Boolean);
  if (parts.length <= keep + 1) return home;
  return `…/${parts.slice(-keep).join("/")}`;
}

/** Klasör seçimi: yol hapı, son 20 klasör menüsü, sistem seçicisi. */
export function FolderField({ value, recent, onChange, id }: { value: string; recent: string[]; onChange: (dir: string) => void; id?: string }) {
  const [open, setOpen] = useState(false);
  const box = useRef<HTMLDivElement>(null);
  useEffect(() => {
    if (!open) return;
    const off = (e: MouseEvent) => !box.current?.contains(e.target as Node) && setOpen(false);
    const esc = (e: KeyboardEvent) => e.key === "Escape" && (e.stopPropagation(), setOpen(false));
    window.addEventListener("mousedown", off);
    window.addEventListener("keydown", esc, true);
    return () => {
      window.removeEventListener("mousedown", off);
      window.removeEventListener("keydown", esc, true);
    };
  }, [open]);
  const others = recent.filter((d) => d !== value);

  async function pick() {
    setOpen(false);
    const d = await engine.pickFolder(value || null);
    if (d) onChange(d);
  }

  return (
    <div ref={box} className="relative flex min-w-0 items-center gap-1">
      <button
        id={id}
        type="button"
        onClick={pick}
        title={value}
        className="flex h-9 min-w-0 flex-1 items-center gap-2 rounded-lg border border-border bg-background px-3 text-left text-sm transition-colors hover:bg-accent/60 focus-visible:ring-2 focus-visible:ring-ring focus-visible:outline-none"
      >
        <FolderOpen className="size-4 shrink-0 text-muted-foreground" aria-hidden />
        <span className="truncate">{shortPath(value, 3)}</span>
        <span className="ml-auto shrink-0 text-xs text-muted-foreground">{t("Değiştir", "Change")}</span>
      </button>
      {others.length > 0 && (
        <button
          type="button"
          aria-label={t("Son kullanılan klasörler", "Recent folders")}
          aria-expanded={open}
          onClick={() => setOpen((o) => !o)}
          className="grid h-9 w-8 shrink-0 place-items-center rounded-lg border border-border text-muted-foreground hover:bg-accent/60 focus-visible:ring-2 focus-visible:ring-ring focus-visible:outline-none"
        >
          <ChevronDown className="size-4" />
        </button>
      )}
      <AnimatePresence>
        {open && (
          <motion.ul
            role="menu"
            initial={{ opacity: 0, y: -4 }}
            animate={{ opacity: 1, y: 0 }}
            exit={{ opacity: 0, y: -4 }}
            transition={{ duration: 0.12 }}
            className="absolute top-10 right-0 left-0 z-20 max-h-64 overflow-y-auto rounded-xl border border-border bg-background p-1 shadow-xl"
          >
            <li className="px-2.5 pt-1.5 pb-1 text-11 font-medium tracking-wide text-muted-foreground uppercase">{t("Son klasörler", "Recent folders")}</li>
            {others.map((d) => (
              <li key={d} role="none">
                <button
                  type="button"
                  role="menuitem"
                  title={d}
                  onClick={() => (onChange(d), setOpen(false))}
                  className="flex w-full items-center gap-2 truncate rounded-lg px-2.5 py-1.5 text-left text-sm hover:bg-accent"
                >
                  <FolderOpen className="size-3.5 shrink-0 text-muted-foreground" aria-hidden />
                  <span className="truncate">{shortPath(d, 3)}</span>
                </button>
              </li>
            ))}
          </motion.ul>
        )}
      </AnimatePresence>
    </div>
  );
}

/** Boş alan çizgisi: gereken / boş. */
export function DiskMeter({ size, free, enough }: { size: number | null; free: number | null; enough: boolean }) {
  if (free === null) return null;
  const share = size ? Math.min(1, size / Math.max(free, 1)) : 0;
  return (
    <div className="grid gap-1.5">
      <div className="h-1 overflow-hidden rounded-full bg-muted" aria-hidden>
        <motion.div
          className={cn("h-full rounded-full", enough ? "bg-primary" : "bg-destructive")}
          initial={{ width: 0 }}
          animate={{ width: `${Math.max(size ? 2 : 0, share * 100)}%` }}
          transition={{ type: "spring", stiffness: 160, damping: 26 }}
        />
      </div>
      <p className={cn("text-xs tabular-nums", enough ? "text-muted-foreground" : "text-destructive")}>
        {size !== null ? t(`${formatBytes(size)} gerekli · `, `${formatBytes(size)} needed · `) : ""}
        {formatBytes(free)} {t("boş", "free")}{!enough && t(" — yer yetmiyor", " — not enough space")}
      </p>
    </div>
  );
}

/** Küçük durum hapı. */
export function Pill({ tone = "muted", children, title }: { tone?: "muted" | "good" | "warn"; children: ReactNode; title?: string }) {
  return (
    <span
      title={title}
      className={cn(
        "inline-flex h-5 items-center gap-1 rounded-full px-2 text-11 font-medium",
        tone === "good" && "bg-success/12 text-success",
        tone === "warn" && "bg-amber-500/12 text-amber-600 dark:text-amber-400",
        tone === "muted" && "bg-muted text-muted-foreground",
      )}
    >
      {tone !== "muted" && <span className={cn("size-1.5 rounded-full", tone === "good" ? "bg-success" : "bg-amber-500")} aria-hidden />}
      {children}
    </span>
  );
}

/** Satır içi uyarı. */
export function Note({ tone = "warn", children }: { tone?: "warn" | "error" | "info"; children: ReactNode }) {
  return (
    <p
      className={cn(
        "rounded-lg px-3 py-2 text-xs leading-relaxed",
        tone === "warn" && "bg-amber-500/10 text-amber-700 dark:text-amber-300",
        tone === "error" && "bg-destructive/10 text-destructive",
        tone === "info" && "bg-secondary text-secondary-foreground",
      )}
    >
      {children}
    </p>
  );
}

/** Etiket sütunlu form satırı. */
export function Row({ label, htmlFor, children }: { label: string; htmlFor?: string; children: ReactNode }) {
  return (
    <div className="grid grid-cols-[5.5rem_1fr] items-center gap-3">
      <label htmlFor={htmlFor} className="text-13 text-muted-foreground">{label}</label>
      <div className="min-w-0">{children}</div>
    </div>
  );
}

/** MIME türünün kısa adı: "application/pdf" → "PDF". */
export function typeLabel(contentType: string | null, name: string) {
  const ext = name.includes(".") ? name.split(".").pop()!.toUpperCase() : null;
  if (ext && ext.length <= 5) return ext;
  if (!contentType) return null;
  const sub = contentType.split(";")[0].split("/").pop() ?? "";
  return sub.replace(/^x-/, "").replace(/^vnd\./, "").toUpperCase().slice(0, 10) || null;
}
