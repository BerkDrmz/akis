import { useEffect, useId, useLayoutEffect, useRef, useState, type ReactNode } from "react";
import { AnimatePresence, motion } from "motion/react";
import { Check, ChevronRight, type LucideIcon } from "lucide-react";
import { cn } from "@/lib/utils";

export type MenuEntry =
  | "sep"
  | {
      label: string;
      icon?: LucideIcon;
      /** Sağda soluk kısayol: "↵", "⌥↵" … */
      hint?: string;
      danger?: boolean;
      disabled?: boolean;
      checked?: boolean;
      /** Aç/kapa öğesi (radyo değil): seçiliyse onay işareti. */
      toggle?: boolean;
      onSelect?: () => void;
      submenu?: MenuEntry[];
    };

type Item = Exclude<MenuEntry, "sep">;

const PAD = 8;

/** İmlecin yanında açılan menü: ok tuşları, Enter, Escape, sağ okla alt menü. Pencereden taşmaz. */
export function ContextMenu({ x, y, entries, onClose, label }: { x: number; y: number; entries: MenuEntry[]; onClose: () => void; label: string }) {
  return <Panel x={x} y={y} entries={entries} onClose={onClose} label={label} root />;
}

function Panel({ x, y, alt, entries, onClose, label, root, onBack }: { x: number; y: number; /** Sağa sığmazsa sağ kenarın gideceği yer (alt menü için üst menünün solu). */ alt?: number; entries: MenuEntry[]; onClose: () => void; label: string; root?: boolean; onBack?: () => void }) {
  const menuId = useId();
  const box = useRef<HTMLDivElement>(null);
  const [pos, setPos] = useState({ left: x, top: y, origin: "top left" });
  const [active, setActive] = useState(-1);
  const [sub, setSub] = useState<{ index: number; x: number; y: number; alt: number } | null>(null);
  const items = entries.map((e, i) => ({ e, i })).filter((v): v is { e: Item; i: number } => v.e !== "sep");

  // Pencereye sığdır: sağa sığmazsa sola, alta sığmazsa yukarı açılır.
  useLayoutEffect(() => {
    const el = box.current;
    if (!el) return;
    const r = el.getBoundingClientRect();
    const vw = window.innerWidth;
    const vh = window.innerHeight;
    const flipX = x + r.width + PAD > vw;
    const flipY = y + r.height + PAD > vh;
    setPos({
      left: Math.max(PAD, flipX ? (alt ?? x) - r.width : x),
      top: Math.max(PAD, flipY ? Math.min(y, vh - r.height - PAD) : y),
      origin: `${flipY ? "bottom" : "top"} ${flipX ? "right" : "left"}`,
    });
    el.focus();
  }, [x, y, alt]);

  // Uzun menü kaydırılır; klavyeyle seçilen satır görünür kalsın.
  useEffect(() => {
    if (active >= 0) box.current?.querySelector<HTMLElement>(`[data-index="${active}"]`)?.scrollIntoView({ block: "nearest" });
  }, [active]);

  useEffect(() => {
    if (!root) return;
    const off = (e: MouseEvent) => {
      if (!(e.target as HTMLElement).closest("[data-akis-menu]")) onClose();
    };
    const blur = () => onClose();
    window.addEventListener("mousedown", off, true);
    window.addEventListener("blur", blur);
    window.addEventListener("resize", blur);
    return () => {
      window.removeEventListener("mousedown", off, true);
      window.removeEventListener("blur", blur);
      window.removeEventListener("resize", blur);
    };
  }, [root, onClose]);

  function openSub(index: number) {
    const el = box.current?.querySelector<HTMLElement>(`[data-index="${index}"]`);
    if (!el) return;
    const r = el.getBoundingClientRect();
    setSub({ index, x: r.right + 2, y: r.top - 5, alt: (box.current?.getBoundingClientRect().left ?? r.left) - 2 });
  }

  function choose(it: Item, index: number) {
    if (it.disabled) return;
    if (it.submenu) return openSub(index);
    onClose();
    it.onSelect?.();
  }

  function key(e: React.KeyboardEvent) {
    const enabled = items.filter((v) => !v.e.disabled);
    const at = enabled.findIndex((v) => v.i === active);
    const go = (k: number) => {
      if (!enabled.length) return;
      setActive(enabled[(k + enabled.length) % enabled.length].i);
      setSub(null);
    };
    switch (e.key) {
      case "ArrowDown":
        go(at + 1);
        break;
      case "ArrowUp":
        go(at < 0 ? -1 : at - 1);
        break;
      case "Home":
        go(0);
        break;
      case "End":
        go(-1);
        break;
      case "ArrowRight": {
        const v = items.find((v) => v.i === active);
        if (v?.e.submenu) openSub(v.i);
        break;
      }
      case "ArrowLeft":
        if (onBack) onBack();
        break;
      case "Enter":
      case " ": {
        const v = items.find((v) => v.i === active);
        if (v) choose(v.e, v.i);
        break;
      }
      case "Escape":
        if (onBack) onBack();
        else onClose();
        break;
      case "Tab":
        onClose();
        break;
      default:
        return;
    }
    e.preventDefault();
    e.stopPropagation();
  }

  const subEntry = sub ? entries[sub.index] : null;

  return (
    <>
      <motion.div
        ref={box}
        data-akis-menu
        role="menu"
        aria-label={label}
        aria-activedescendant={active >= 0 ? `${menuId}-i-${active}` : undefined}
        tabIndex={-1}
        onKeyDown={key}
        onContextMenu={(e) => e.preventDefault()}
        initial={{ opacity: 0, scale: 0.96 }}
        animate={{ opacity: 1, scale: 1 }}
        exit={{ opacity: 0, scale: 0.98 }}
        transition={{ duration: 0.12, ease: [0.2, 0.9, 0.3, 1] }}
        style={{ left: pos.left, top: pos.top, transformOrigin: pos.origin, maxHeight: `calc(100vh - ${PAD * 2}px)` }}
        className="fixed z-[60] min-w-56 overflow-y-auto overscroll-contain rounded-xl border border-border/80 bg-background/85 p-1 text-13 shadow-[0_16px_48px_-12px_rgb(0_0_0/0.35),0_0_0_0.5px_rgb(0_0_0/0.04)] outline-none backdrop-blur-xl backdrop-saturate-150"
      >
        {entries.map((e, i) =>
          e === "sep" ? (
            <div key={i} role="separator" className="mx-2 my-1 h-px bg-border/80" />
          ) : (
            <Row
              key={i}
              id={`${menuId}-i-${i}`}
              index={i}
              item={e}
              active={active === i}
              open={sub?.index === i}
              onHover={() => {
                setActive(i);
                if (e.submenu && !e.disabled) openSub(i);
                else setSub(null);
              }}
              onChoose={() => choose(e, i)}
            />
          ),
        )}
      </motion.div>
      <AnimatePresence>
        {sub && subEntry && subEntry !== "sep" && subEntry.submenu && (
          <Panel
            key={sub.index}
            x={sub.x}
            y={sub.y}
            alt={sub.alt}
            entries={subEntry.submenu}
            label={subEntry.label}
            onClose={onClose}
            onBack={() => {
              setSub(null);
              box.current?.focus();
            }}
          />
        )}
      </AnimatePresence>
    </>
  );
}

function Row({ id, index, item, active, open, onHover, onChoose }: { id: string; index: number; item: Item; active: boolean; open: boolean; onHover: () => void; onChoose: () => void }) {
  const Icon = item.icon;
  let trail: ReactNode = null;
  if (item.submenu) trail = <ChevronRight className="size-3.5 text-muted-foreground" aria-hidden />;
  else if (item.hint) trail = <kbd className="font-sans text-11 tracking-wide text-muted-foreground">{item.hint}</kbd>;
  return (
    <div
      id={id}
      role={item.toggle ? "menuitemcheckbox" : item.checked !== undefined ? "menuitemradio" : "menuitem"}
      aria-checked={item.checked}
      aria-disabled={item.disabled || undefined}
      aria-haspopup={item.submenu ? "menu" : undefined}
      aria-expanded={item.submenu ? open : undefined}
      data-index={index}
      onMouseEnter={onHover}
      onMouseDown={(e) => e.preventDefault()}
      onClick={onChoose}
      className={cn(
        "flex h-7 cursor-default items-center gap-2.5 rounded-lg px-2.5 select-none",
        item.disabled && "opacity-40",
        !item.disabled && (active || open) && (item.danger ? "bg-destructive/12 text-destructive" : "bg-primary text-primary-foreground [&_kbd]:text-primary-foreground/75 [&_svg]:text-primary-foreground"),
        !item.disabled && !(active || open) && item.danger && "text-destructive",
      )}
    >
      <span className="grid size-4 shrink-0 place-items-center">
        {item.toggle && item.checked ? <Check className="size-[15px]" strokeWidth={2.2} aria-hidden /> : item.checked && !item.toggle ? <span className="size-1.5 rounded-full bg-current" aria-hidden /> : Icon ? <Icon className={cn("size-[15px]", !item.danger && "text-muted-foreground")} strokeWidth={1.8} aria-hidden /> : null}
      </span>
      <span className="flex-1 truncate">{item.label}</span>
      {trail}
    </div>
  );
}
