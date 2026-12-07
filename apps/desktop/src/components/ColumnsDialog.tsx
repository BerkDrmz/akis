import { useRef } from "react";
import { motion } from "motion/react";
import { ArrowDown, ArrowUp, Check, Lock } from "lucide-react";
import { Button } from "@/components/ui/button";
import { Dialog } from "@/components/ui/dialog";
import { DEF, DEFAULT_LAYOUT, resolveLayout, type Col } from "@/lib/columns";
import { cn } from "@/lib/utils";

/**
 * "Sütunlar" penceresi (B02): görünürlük, sıra ve genişlik klavyeyle. Değişiklik hemen uygulanır.
 * Satırda ⌥↑ / ⌥↓ (Windows'ta Alt) sütunu taşır.
 */
export function ColumnsDialog({ columns, onChange, onFitAll, onClose }: { columns: Col[]; onChange: (cols: Col[]) => void; onFitAll: () => void; onClose: () => void }) {
  const list = useRef<HTMLUListElement>(null);

  function move(i: number, d: -1 | 1) {
    const j = i + d;
    if (j < 0 || j >= columns.length) return;
    const next = [...columns];
    [next[i], next[j]] = [next[j], next[i]];
    onChange(next);
    // Odak taşınan satırla gitsin.
    requestAnimationFrame(() => list.current?.querySelector<HTMLElement>(`[data-row="${next[j].id}"] [data-focus]`)?.focus());
  }

  const set = (id: string, patch: Partial<Col>) => onChange(columns.map((c) => (c.id === id ? { ...c, ...patch } : c)));

  return (
    <Dialog title="Sütunlar" onClose={onClose} className="max-w-md">
      <p className="-mt-2 mb-3 text-xs text-muted-foreground">Gösterilecek sütunları seçin, sıralarını ve genişliklerini değiştirin. Başlıkları sürükleyerek de taşıyabilir, kenarlarından boyutlandırabilirsiniz.</p>
      <ul ref={list} className="grid max-h-[55vh] gap-0.5 overflow-y-auto rounded-xl bg-muted/40 p-1 ring-1 ring-border ring-inset" aria-label="Sütunlar">
        {columns.map((c, i) => (
          <motion.li
            layout
            transition={{ type: "spring", stiffness: 520, damping: 40 }}
            key={c.id}
            data-row={c.id}
            className="flex items-center gap-2 rounded-lg px-2 py-1 hover:bg-background/70"
            onKeyDown={(e) => {
              if (e.key !== "ArrowUp" && e.key !== "ArrowDown") return;
              const step = e.key === "ArrowUp" ? -1 : 1;
              if (e.altKey) {
                e.preventDefault();
                move(i, step);
              } else if ((e.target as HTMLElement).hasAttribute("data-focus")) {
                // Düz ok tuşları satırlar arasında gezer.
                e.preventDefault();
                const to = columns[i + step];
                if (to) list.current?.querySelector<HTMLElement>(`[data-row="${to.id}"] [data-focus]`)?.focus();
              }
            }}
          >
            <button
              type="button"
              role="checkbox"
              data-focus
              aria-checked={c.visible}
              aria-disabled={c.fixed || undefined}
              onClick={(e) => {
                // WebKit tıklanan düğmeye odak vermez; ⌥↑/↓ hemen çalışsın diye elle odakla.
                e.currentTarget.focus();
                if (!c.fixed) set(c.id, { visible: !c.visible });
              }}
              className="flex min-w-0 flex-1 items-center gap-2.5 rounded-md py-1 text-left text-sm outline-none focus-visible:ring-2 focus-visible:ring-ring"
              title={c.fixed ? "Bu sütun hep görünür" : undefined}
            >
              <span className={cn("grid size-4 shrink-0 place-items-center rounded-[5px] border transition-colors", c.visible ? "border-primary bg-primary text-primary-foreground" : "border-border", c.fixed && "opacity-60")} aria-hidden>
                {c.fixed ? <Lock className="size-2.5" strokeWidth={3} /> : c.visible && <Check className="size-3" strokeWidth={3} />}
              </span>
              <span className={cn("truncate", !c.visible && "text-muted-foreground")}>{c.long ?? c.label}</span>
            </button>
            <label className="flex items-center gap-1 text-xs text-muted-foreground">
              <input
                type="number"
                min={c.min}
                max={1200}
                step={4}
                value={Math.round(c.w)}
                disabled={!c.visible}
                aria-label={`${c.long ?? c.label} genişliği (piksel)`}
                onChange={(e) => {
                  const n = Number(e.target.value);
                  if (Number.isFinite(n) && n > 0) set(c.id, { w: Math.max(c.min, Math.min(1200, n)) });
                }}
                className="h-7 w-16 rounded-md border border-border bg-background/60 px-1.5 text-right text-xs tabular-nums outline-none focus-visible:ring-2 focus-visible:ring-ring disabled:opacity-40"
              />
              px
            </label>
            <span className="flex">
              <Button variant="ghost" size="icon" className="size-7" disabled={i === 0} onClick={() => move(i, -1)} aria-label={`${DEF[c.id].label} sütununu yukarı taşı`} title="Yukarı (⌥↑)">
                <ArrowUp />
              </Button>
              <Button variant="ghost" size="icon" className="size-7" disabled={i === columns.length - 1} onClick={() => move(i, 1)} aria-label={`${DEF[c.id].label} sütununu aşağı taşı`} title="Aşağı (⌥↓)">
                <ArrowDown />
              </Button>
            </span>
          </motion.li>
        ))}
      </ul>
      <div className="mt-4 flex items-center gap-2">
        <Button variant="ghost" size="sm" onClick={() => onChange(resolveLayout(DEFAULT_LAYOUT))}>Varsayılana dön</Button>
        <Button variant="ghost" size="sm" onClick={onFitAll} title="Görünen satırlara göre">Tümünü sığdır</Button>
        <Button size="sm" className="ml-auto" onClick={onClose}>Bitti</Button>
      </div>
    </Dialog>
  );
}
