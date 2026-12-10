import { useRef, useState } from "react";
import { AnimatePresence } from "motion/react";
import { ChevronDown, type LucideIcon } from "lucide-react";
import { ContextMenu, type MenuEntry } from "@/components/ContextMenu";
import { cn } from "@/lib/utils";

export interface IconOption {
  value: string;
  label: string;
  icon?: LucideIcon;
}

/**
 * İkonlu açılır liste (O06, O03): yerel <select>'in simge gösteremediği yerlerde
 * klavyeyle (F4 / Alt+↓ / ok tuşları / Esc) ve ekran okuyucuyla tam uyumlu menü açar.
 */
export function IconSelect({
  id,
  value,
  options,
  onChange,
  label,
  className,
}: {
  id?: string;
  value: string;
  options: IconOption[];
  onChange: (value: string) => void;
  label: string;
  className?: string;
}) {
  const btn = useRef<HTMLButtonElement>(null);
  const [pos, setPos] = useState<{ x: number; y: number } | null>(null);
  const selected = options.find((o) => o.value === value) ?? options[0];
  const SelectedIcon = selected?.icon;

  const open = () => {
    const r = btn.current?.getBoundingClientRect();
    if (!r) return;
    setPos((cur) => (cur ? null : { x: r.left, y: r.bottom + 4 }));
  };

  const entries: MenuEntry[] = options.map((o) => ({
    label: o.label,
    icon: o.icon,
    checked: o.value === value,
    onSelect: () => onChange(o.value),
  }));

  return (
    <>
      <button
        id={id}
        ref={btn}
        type="button"
        aria-label={label}
        aria-haspopup="menu"
        aria-expanded={!!pos}
        onClick={open}
        onKeyDown={(e) => {
          if (e.key === "F4" || (e.altKey && e.key === "ArrowDown") || e.key === "ArrowDown") {
            e.preventDefault();
            if (!pos) open();
          }
        }}
        className={cn(
          "inline-flex h-9 items-center gap-1.5 rounded-md border border-border bg-transparent px-2.5 text-sm text-foreground outline-none transition-colors hover:bg-muted/60 focus-visible:ring-2 focus-visible:ring-ring",
          className,
        )}
      >
        {SelectedIcon && <SelectedIcon className="size-3.5 shrink-0 text-muted-foreground" aria-hidden />}
        <span className="max-w-36 truncate">{selected?.label ?? ""}</span>
        <ChevronDown className="ml-0.5 size-3.5 shrink-0 text-muted-foreground" aria-hidden />
      </button>
      <AnimatePresence>
        {pos && (
          <ContextMenu
            key={`sel:${pos.x}:${pos.y}`}
            x={pos.x}
            y={pos.y}
            label={label}
            entries={entries}
            onClose={() => {
              setPos(null);
              requestAnimationFrame(() => btn.current?.focus());
            }}
          />
        )}
      </AnimatePresence>
    </>
  );
}
