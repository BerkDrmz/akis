import { useId } from "react";
import { area, field } from "@/components/ui/dialog";
import { cn } from "@/lib/utils";
import type { RuleProxy } from "@/lib/engine";

/** Site kuralı ve indirme ayarlarının ortak alanları: UA, başlıklar, bağlantı sayısı, proxy. */
export interface ConnectionDraft {
  userAgent: string;
  headers: string;
  connections: string;
  proxyMode: "inherit" | "direct" | "manual";
  proxyUrl: string;
}

export const draftProxy = (d: ConnectionDraft): RuleProxy =>
  d.proxyMode === "direct" ? { mode: "direct" } : d.proxyMode === "manual" ? { mode: "manual", url: d.proxyUrl.trim() } : null;

export function draftFrom(p: { user_agent: string | null; headers: [string, string][]; connections: number | null; proxy: RuleProxy }, headersToText: (h: [string, string][]) => string): ConnectionDraft {
  return {
    userAgent: p.user_agent ?? "",
    headers: headersToText(p.headers),
    connections: p.connections ? String(p.connections) : "",
    proxyMode: p.proxy === null ? "inherit" : p.proxy.mode,
    proxyUrl: p.proxy?.mode === "manual" ? p.proxy.url : "",
  };
}

export function ConnectionFields({ draft, onChange, inheritLabel }: { draft: ConnectionDraft; onChange: (d: ConnectionDraft) => void; inheritLabel: string }) {
  const id = useId();
  const set = (p: Partial<ConnectionDraft>) => onChange({ ...draft, ...p });
  const modes: { mode: ConnectionDraft["proxyMode"]; label: string }[] = [
    { mode: "inherit", label: inheritLabel },
    { mode: "direct", label: "Proxy'siz" },
    { mode: "manual", label: "Bu proxy" },
  ];
  return (
    <div className="grid gap-3">
      <div className="grid grid-cols-[1fr_7rem] gap-2">
        <div>
          <label htmlFor={`${id}-ua`} className="mb-1 block text-xs font-medium">User-Agent</label>
          <input id={`${id}-ua`} className={field} value={draft.userAgent} spellCheck={false} placeholder="Boş: her zamanki" onChange={(e) => set({ userAgent: e.target.value })} />
        </div>
        <div>
          <label htmlFor={`${id}-c`} className="mb-1 block text-xs font-medium">Bağlantı</label>
          <input id={`${id}-c`} className={field} inputMode="numeric" value={draft.connections} placeholder="Genel" onChange={(e) => set({ connections: e.target.value.replace(/\D/g, "") })} />
        </div>
      </div>
      <div>
        <label htmlFor={`${id}-h`} className="mb-1 block text-xs font-medium">İstek başlıkları <span className="font-normal text-muted-foreground">(satır başına `Ad: değer`)</span></label>
        <textarea id={`${id}-h`} className={area} value={draft.headers} spellCheck={false} placeholder="Accept-Language: tr" onChange={(e) => set({ headers: e.target.value })} />
      </div>
      <fieldset>
        <legend className="mb-1 text-xs font-medium">Proxy</legend>
        <div role="radiogroup" className="inline-flex rounded-md border border-border p-0.5">
          {modes.map((m) => (
            <button
              key={m.mode}
              type="button"
              role="radio"
              aria-checked={draft.proxyMode === m.mode}
              onClick={() => set({ proxyMode: m.mode })}
              className={cn("rounded px-3 py-1 text-xs transition-colors", draft.proxyMode === m.mode ? "bg-primary text-primary-foreground" : "hover:bg-accent")}
            >
              {m.label}
            </button>
          ))}
        </div>
        {draft.proxyMode === "manual" && (
          <input className={cn(field, "mt-2")} aria-label="Proxy adresi" value={draft.proxyUrl} spellCheck={false} placeholder="socks5h://127.0.0.1:1080 veya host:port" onChange={(e) => set({ proxyUrl: e.target.value })} />
        )}
      </fieldset>
    </div>
  );
}
