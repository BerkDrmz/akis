import { useEffect, useId, useLayoutEffect, useMemo, useRef, useState, type ReactNode } from "react";
import { motion } from "motion/react";
import { ArrowDownToLine, Calendar, Check, CheckCircle2, Clock, FileQuestion, Folder, FolderOpen, Globe, ListOrdered, MinusCircle, Pause, RefreshCw, Search, TriangleAlert } from "lucide-react";
import { ICONS } from "@/components/add/parts";
import { DEF, type ColumnId, type Ctx } from "@/lib/columns";
import { DATE_CHOICES, setOptions, type Filter } from "@/lib/filters";
import type { Item } from "@/lib/view";
import { cn } from "@/lib/utils";
import { locale, t } from "@/lib/i18n";

const MB = 1_000_000;
const SIZE_PRESETS: { label: string; min: number | null; max: number | null }[] = [
  { label: "< 1 MB", min: null, max: MB },
  { label: "1–100 MB", min: MB, max: 100 * MB },
  { label: "100 MB–1 GB", min: 100 * MB, max: 1000 * MB },
  { label: "> 1 GB", min: 1000 * MB, max: null },
];

const inputCls = "h-8 w-full rounded-lg border border-border bg-background/60 px-2.5 text-13 outline-none placeholder:text-muted-foreground/70 focus-visible:ring-2 focus-visible:ring-ring";

/**
 * Sütun süzgeci (B03): başlığın altında açılır, değişiklik hemen uygulanır. Escape ya da
 * dışarı tıklama kapatır; "Temizle" bu sütunun süzgecini kaldırır.
 */
export function FilterPopover({ id, x, y, value, items, ctx, onChange, onClose }: { id: ColumnId; x: number; y: number; value: Filter | undefined; items: Item[]; ctx: Ctx; onChange: (f: Filter | undefined) => void; onClose: () => void }) {
  const def = DEF[id];
  const box = useRef<HTMLDivElement>(null);
  const [pos, setPos] = useState({ left: x, top: y });
  const titleId = useId();

  useLayoutEffect(() => {
    const el = box.current;
    if (!el) return;
    const r = el.getBoundingClientRect();
    setPos({ left: Math.max(8, Math.min(x, window.innerWidth - r.width - 8)), top: Math.max(8, Math.min(y, window.innerHeight - r.height - 8)) });
    (el.querySelector<HTMLElement>("input, button[role=checkbox], button[role=radio]") ?? el).focus();
  }, [x, y]);

  useEffect(() => {
    const off = (e: MouseEvent) => !(e.target as HTMLElement).closest("[data-akis-filter]") && onClose();
    const key = (e: KeyboardEvent) => {
      if (e.key === "Escape") {
        e.stopPropagation();
        onClose();
      }
    };
    window.addEventListener("mousedown", off, true);
    window.addEventListener("keydown", key, true);
    window.addEventListener("resize", onClose);
    return () => {
      window.removeEventListener("mousedown", off, true);
      window.removeEventListener("keydown", key, true);
      window.removeEventListener("resize", onClose);
    };
  }, [onClose]);

  return (
    <motion.div
      ref={box}
      data-akis-filter
      role="dialog"
      aria-labelledby={titleId}
      tabIndex={-1}
      initial={{ opacity: 0, y: -4, scale: 0.98 }}
      animate={{ opacity: 1, y: 0, scale: 1 }}
      exit={{ opacity: 0, y: -2, scale: 0.99 }}
      transition={{ duration: 0.14, ease: [0.2, 0.9, 0.3, 1] }}
      style={{ left: pos.left, top: pos.top }}
      className="fixed z-[60] w-64 rounded-xl border border-border/80 bg-background/90 p-2.5 text-13 shadow-[0_16px_48px_-12px_rgb(0_0_0/0.35),0_0_0_0.5px_rgb(0_0_0/0.04)] outline-none backdrop-blur-xl backdrop-saturate-150"
    >
      <div className="mb-2 flex items-center justify-between px-0.5">
        <h3 id={titleId} className="text-xs font-semibold">{t(`${def.long ?? def.label} süzgeci`, `${def.long ?? def.label} filter`)}</h3>
        <button type="button" disabled={!value} onClick={() => onChange(undefined)} className="rounded-md px-1.5 py-0.5 text-xs text-primary hover:bg-primary/10 disabled:text-muted-foreground disabled:opacity-50">
          {t("Temizle", "Clear")}
        </button>
      </div>
      {def.filter === "text" && <TextFilter value={value?.kind === "text" ? value.value : ""} label={def.label} onChange={(v) => onChange(v ? { kind: "text", value: v } : undefined)} />}
      {def.filter === "set" && <SetFilter id={id} value={value?.kind === "set" ? value.values : null} items={items} ctx={ctx} onChange={(v) => onChange(v === null ? undefined : { kind: "set", values: v })} />}
      {def.filter === "range" && <RangeFilter value={value?.kind === "range" ? value : null} onChange={(min, max) => onChange(min === null && max === null ? undefined : { kind: "range", min, max })} />}
      {def.filter === "date" && <DateFilter allowNever={id !== "added"} value={value?.kind === "date" ? value.within : null} onChange={(w) => onChange(w ? { kind: "date", within: w } : undefined)} />}
    </motion.div>
  );
}

function TextFilter({ value, label, onChange }: { value: string; label: string; onChange: (v: string) => void }) {
  return (
    <div className="relative">
      <Search className="pointer-events-none absolute top-1/2 left-2.5 size-3.5 -translate-y-1/2 text-muted-foreground" aria-hidden />
      <input className={cn(inputCls, "pl-8")} value={value} placeholder={t("İçinde geçen…", "Contains…")} aria-label={t(`${label} içinde ara`, `Search in ${label}`)} spellCheck={false} onChange={(e) => onChange(e.target.value)} />
    </div>
  );
}

function optionIcon(id: ColumnId, value: string, ctx: Ctx): ReactNode {
  const cls = "size-3.5 shrink-0";
  if (id === "status") {
    switch (value) {
      case "running":
        return <ArrowDownToLine className={cn(cls, "text-primary")} aria-hidden />;
      case "queued":
        return <Clock className={cn(cls, "text-muted-foreground")} aria-hidden />;
      case "paused":
        return <Pause className={cn(cls, "text-muted-foreground")} aria-hidden />;
      case "failed":
        return <TriangleAlert className={cn(cls, "text-destructive")} aria-hidden />;
      case "done":
        return <CheckCircle2 className={cn(cls, "text-success")} aria-hidden />;
      case "missing":
        return <FileQuestion className={cn(cls, "text-muted-foreground")} aria-hidden />;
      default:
        return null;
    }
  }
  if (id === "category") {
    const Icon = ICONS[value] ?? Folder;
    return <Icon className={cn(cls, "text-muted-foreground")} aria-hidden />;
  }
  if (id === "queue") {
    if (value === "none") return <MinusCircle className={cn(cls, "text-muted-foreground")} aria-hidden />;
    const q = ctx.queues.find((x) => String(x.id) === value);
    return q?.kind === "sync" ? <RefreshCw className={cn(cls, "text-muted-foreground")} aria-hidden /> : <ListOrdered className={cn(cls, "text-muted-foreground")} aria-hidden />;
  }
  if (id === "site") return <Globe className={cn(cls, "text-muted-foreground")} aria-hidden />;
  if (id === "folder") return <FolderOpen className={cn(cls, "text-muted-foreground")} aria-hidden />;
  return null;
}

function CheckRow({ on, label, icon, count, onToggle, role = "checkbox" }: { on: boolean; label: string; icon?: ReactNode; count?: number; onToggle: () => void; role?: "checkbox" | "radio" }) {
  return (
    <button
      type="button"
      role={role}
      aria-checked={on}
      onClick={onToggle}
      className="flex h-7 w-full items-center gap-2 rounded-lg px-2 text-left outline-none hover:bg-accent focus-visible:bg-accent"
    >
      <span className={cn("grid size-4 shrink-0 place-items-center border transition-colors", role === "radio" ? "rounded-full" : "rounded-[5px]", on ? "border-primary bg-primary text-primary-foreground" : "border-border")} aria-hidden>
        {on && (role === "radio" ? <span className="size-1.5 rounded-full bg-current" /> : <Check className="size-3" strokeWidth={3} />)}
      </span>
      {icon}
      <span className="min-w-0 flex-1 truncate">{label}</span>
      {count !== undefined && <span className="text-xs tabular-nums text-muted-foreground">{count}</span>}
    </button>
  );
}

/** Seçili değerler; `null` süzgeç yok (hepsi). */
function SetFilter({ id, value, items, ctx, onChange }: { id: ColumnId; value: string[] | null; items: Item[]; ctx: Ctx; onChange: (v: string[] | null) => void }) {
  const options = useMemo(() => setOptions(id, items, ctx), [id, items, ctx]);
  const [q, setQ] = useState("");
  const shown = q ? options.filter((o) => o.label.toLocaleLowerCase(locale()).includes(q.toLocaleLowerCase(locale()))) : options;
  const all = options.map((o) => o.value);
  const on = (v: string) => value === null || value.includes(v);
  function toggle(v: string) {
    const cur = value ?? all;
    const next = cur.includes(v) ? cur.filter((x) => x !== v) : [...cur, v];
    onChange(next.length === all.length && all.every((x) => next.includes(x)) ? null : next);
  }
  return (
    <div className="grid gap-1.5">
      {options.length > 8 && (
        <div className="relative">
          <Search className="pointer-events-none absolute top-1/2 left-2.5 size-3.5 -translate-y-1/2 text-muted-foreground" aria-hidden />
          <input className={cn(inputCls, "pl-8")} value={q} placeholder={t("Seçeneklerde ara…", "Search options…")} aria-label={t("Seçeneklerde ara", "Search options")} onChange={(e) => setQ(e.target.value)} />
        </div>
      )}
      <div className="max-h-64 overflow-y-auto" role="group" aria-label={t("Seçenekler", "Options")}>
        <CheckRow on={value === null} label={t("Tümü", "All")} onToggle={() => onChange(value === null ? [] : null)} />
        <div className="mx-2 my-1 h-px bg-border/80" />
        {shown.map((o) => (
          <CheckRow key={o.value} on={on(o.value)} label={o.label} icon={optionIcon(id, o.value, ctx)} count={o.count} onToggle={() => toggle(o.value)} />
        ))}
        {shown.length === 0 && <p className="px-2 py-1.5 text-xs text-muted-foreground">{t("Uyan seçenek yok.", "No matching options.")}</p>}
      </div>
    </div>
  );
}

function RangeFilter({ value, onChange }: { value: { min: number | null; max: number | null } | null; onChange: (min: number | null, max: number | null) => void }) {
  const toMb = (n: number | null) => (n === null ? "" : String(+(n / MB).toFixed(2)));
  const [min, setMin] = useState(toMb(value?.min ?? null));
  const [max, setMax] = useState(toMb(value?.max ?? null));
  const parse = (s: string) => {
    const n = Number(s.replace(",", "."));
    return s.trim() && Number.isFinite(n) && n >= 0 ? Math.round(n * MB) : null;
  };
  const apply = (a: string, b: string) => onChange(parse(a), parse(b));
  return (
    <div className="grid gap-2">
      <div className="flex flex-wrap gap-1">
        {SIZE_PRESETS.map((p) => {
          const active = value?.min === p.min && value?.max === p.max;
          return (
            <button
              key={p.label}
              type="button"
              aria-pressed={active}
              onClick={() => {
                setMin(toMb(p.min));
                setMax(toMb(p.max));
                onChange(p.min, p.max);
              }}
              className={cn("rounded-full border px-2.5 py-1 text-xs outline-none focus-visible:ring-2 focus-visible:ring-ring", active ? "border-primary bg-primary/12 text-primary" : "border-border hover:bg-accent")}
            >
              {p.label}
            </button>
          );
        })}
      </div>
      <div className="grid grid-cols-[1fr_auto_1fr_auto] items-center gap-1.5 text-xs text-muted-foreground">
        <input className={inputCls} inputMode="decimal" value={min} placeholder={t("en az", "min")} aria-label={t("En az (MB)", "Minimum (MB)")} onChange={(e) => (setMin(e.target.value), apply(e.target.value, max))} />
        <span>–</span>
        <input className={inputCls} inputMode="decimal" value={max} placeholder={t("en çok", "max")} aria-label={t("En çok (MB)", "Maximum (MB)")} onChange={(e) => (setMax(e.target.value), apply(min, e.target.value))} />
        <span>MB</span>
      </div>
    </div>
  );
}

function DateFilter({ value, allowNever, onChange }: { value: string | null; allowNever: boolean; onChange: (v: (typeof DATE_CHOICES)[number]["value"] | null) => void }) {
  return (
    <div role="radiogroup" aria-label={t("Zaman", "Time")}>
      <CheckRow role="radio" on={value === null} label={t("Tümü", "All")} onToggle={() => onChange(null)} />
      {DATE_CHOICES.filter((c) => allowNever || c.value !== "never").map((c) => (
        <CheckRow key={c.value} role="radio" on={value === c.value} label={c.label} icon={<Calendar className="size-3.5 shrink-0 text-muted-foreground" aria-hidden />} onToggle={() => onChange(c.value)} />
      ))}
    </div>
  );
}
