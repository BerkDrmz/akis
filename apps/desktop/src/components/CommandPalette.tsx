import { useEffect, useMemo, useRef, useState } from "react";
import { Command, Search } from "lucide-react";
import { Dialog } from "@/components/ui/dialog";
import { t } from "@/lib/i18n";
import { cn } from "@/lib/utils";

export interface PaletteCommand {
  id: string;
  label: string;
  group: string;
  hint?: string;
  keywords?: string;
  run: () => void;
}

/**
 * Küresel Komut Paleti (`⌘K` / `Ctrl+K`, §13 #22):
 * Tüm pencereler, ayarlar, kuyruklar ve indirme eylemleri klavyeden anında aranır.
 */
export function CommandPalette({
  commands,
  onClose,
}: {
  commands: PaletteCommand[];
  onClose: () => void;
}) {
  const [query, setQuery] = useState("");
  const [activeIdx, setActiveIdx] = useState(0);
  const inputRef = useRef<HTMLInputElement>(null);

  useEffect(() => {
    inputRef.current?.focus();
  }, []);

  const filtered = useMemo(() => {
    const q = query.trim().toLocaleLowerCase();
    if (!q) return commands.slice(0, 24);
    const terms = q.split(/\s+/);
    return commands
      .filter((c) => {
        const hay = `${c.label} ${c.group} ${c.keywords ?? ""}`.toLocaleLowerCase();
        return terms.every((term) => hay.includes(term));
      })
      .slice(0, 24);
  }, [commands, query]);

  useEffect(() => {
    setActiveIdx(0);
  }, [query]);

  const execute = (cmd: PaletteCommand | undefined) => {
    if (!cmd) return;
    onClose();
    cmd.run();
  };

  return (
    <Dialog title={t("Komut Paleti", "Command Palette")} onClose={onClose} className="max-w-xl">
      <div className="grid gap-2 text-xs">
        <div className="flex items-center gap-2 rounded-md border border-border px-2.5 py-2">
          <Search className="h-4 w-4 text-muted-foreground" />
          <input
            ref={inputRef}
            value={query}
            onChange={(e) => setQuery(e.target.value)}
            onKeyDown={(e) => {
              if (e.key === "ArrowDown") {
                e.preventDefault();
                setActiveIdx((i) => (filtered.length ? (i + 1) % filtered.length : 0));
              } else if (e.key === "ArrowUp") {
                e.preventDefault();
                setActiveIdx((i) => (filtered.length ? (i - 1 + filtered.length) % filtered.length : 0));
              } else if (e.key === "Enter") {
                e.preventDefault();
                execute(filtered[activeIdx]);
              }
            }}
            placeholder={t("Eylem, pencere, kuyruk veya indirme ara…", "Search actions, windows, queues, or downloads…")}
            className="min-w-0 flex-1 bg-transparent text-sm outline-none"
          />
          <kbd className="rounded bg-muted px-1.5 py-0.5 text-[10px] text-muted-foreground">Esc</kbd>
        </div>

        <div role="listbox" className="max-h-72 overflow-y-auto rounded-md border border-border">
          {filtered.length === 0 ? (
            <p className="p-4 text-center text-muted-foreground">
              {t("Eşleşen komut bulunamadı.", "No matching commands.")}
            </p>
          ) : (
            filtered.map((cmd, idx) => (
              <button
                key={cmd.id}
                type="button"
                role="option"
                aria-selected={idx === activeIdx}
                onMouseEnter={() => setActiveIdx(idx)}
                onClick={() => execute(cmd)}
                className={cn(
                  "flex w-full items-center justify-between gap-2 border-b border-border/40 px-3 py-2 text-left last:border-b-0",
                  idx === activeIdx ? "bg-primary/12 text-foreground" : "hover:bg-muted/50",
                )}
              >
                <span className="flex min-w-0 items-center gap-2">
                  <Command className="h-3.5 w-3.5 shrink-0 text-muted-foreground" />
                  <span className="truncate font-medium">{cmd.label}</span>
                  <span className="rounded bg-muted px-1.5 py-0.5 text-[10px] text-muted-foreground">{cmd.group}</span>
                </span>
                {cmd.hint && <kbd className="shrink-0 text-[10px] text-muted-foreground">{cmd.hint}</kbd>}
              </button>
            ))
          )}
        </div>
      </div>
    </Dialog>
  );
}
