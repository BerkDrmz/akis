import { useEffect, useMemo, useState } from "react";
import { getVersion } from "@tauri-apps/api/app";
import { ArrowDownToLine, Search } from "lucide-react";
import { Dialog } from "@/components/ui/dialog";
import { Blocks } from "@/components/HelpDialog";
import { UpdateSection } from "@/components/UpdateControls";
import { parseGuide } from "@/lib/guide";
import { cn } from "@/lib/utils";
import privacy from "@/help/gizlilik.md?raw";

export type AboutTab = "akis" | "gizlilik" | "lisanslar";
type Pkg = { n: string; v: string; l: string; k: "rust" | "npm" };

const TABS: { id: AboutTab; label: string }[] = [
  { id: "akis", label: "Akış" },
  { id: "gizlilik", label: "Gizlilik" },
  { id: "lisanslar", label: "Lisanslar" },
];

function platform() {
  const p = navigator.platform;
  return p.includes("Mac") ? "macOS" : p.includes("Win") ? "Windows" : "Linux";
}

function Privacy() {
  const g = useMemo(() => parseGuide(privacy), []);
  return (
    <div className="grid gap-3 text-13 leading-relaxed text-muted-foreground">
      <Blocks blocks={g.intro} onAction={() => {}} />
      {g.topics.map((t) => (
        <section key={t.id} className="grid gap-2">
          <h3 className="pt-1 text-sm font-semibold text-foreground">{t.title}</h3>
          <Blocks blocks={t.blocks} onAction={() => {}} />
        </section>
      ))}
    </div>
  );
}

function Licenses() {
  const [list, setList] = useState<Pkg[] | null>(null);
  const [q, setQ] = useState("");
  useEffect(() => {
    // Ayrı parça: Hakkında açılmadıkça yüklenmez.
    import("@/help/lisanslar.json").then((m) => setList(m.default as Pkg[]));
  }, []);
  const shown = useMemo(() => {
    const s = q.trim().toLocaleLowerCase("tr");
    return (list ?? []).filter((p) => !s || p.n.toLowerCase().includes(s) || p.l.toLowerCase().includes(s));
  }, [list, q]);
  return (
    <div className="grid min-h-0 gap-2">
      <p className="text-xs text-muted-foreground">
        Akış açık kaynak kitaplıklarla yapılır. {list ? `${list.length} paket` : "…"}; her birinin lisans metni kaynağında ve paket deposundadır.
      </p>
      <p className="text-xs text-muted-foreground">
        Sunucu konumu: IP Geolocation by DB-IP (db-ip.com), CC BY 4.0. Ülke tablosu programın içindedir; konum için dışarıya istek gönderilmez.
      </p>
      <label className="relative block">
        <span className="sr-only">Pakette ya da lisansta ara</span>
        <Search className="pointer-events-none absolute top-1/2 left-2.5 size-3.5 -translate-y-1/2 text-muted-foreground" aria-hidden />
        <input
          type="search"
          value={q}
          onChange={(e) => setQ(e.target.value)}
          placeholder="Paket ya da lisans"
          className="h-8 w-full rounded-md border border-border bg-transparent pr-2 pl-8 text-13 outline-none focus-visible:ring-2 focus-visible:ring-ring"
        />
      </label>
      <ul className="max-h-72 overflow-y-auto rounded-md border border-border text-xs" aria-label="Paketler">
        {shown.map((p) => (
          <li key={`${p.k}:${p.n}:${p.v}`} className="flex items-baseline gap-2 border-b border-border/60 px-3 py-1.5 last:border-0">
            <span className="min-w-0 truncate font-medium text-foreground">{p.n}</span>
            <span className="shrink-0 text-muted-foreground">{p.v}</span>
            <span className="ml-auto shrink-0 text-right text-muted-foreground">{p.l}</span>
          </li>
        ))}
        {list && shown.length === 0 && <li className="px-3 py-2 text-muted-foreground">Eşleşen paket yok.</li>}
      </ul>
    </div>
  );
}

/** Hakkında (P12): sürüm ve güncellemeler, gizlilik, üçüncü taraf lisansları. */
export function AboutDialog({ tab: initial = "akis", onClose }: { tab?: AboutTab; onClose: () => void }) {
  const [tab, setTab] = useState<AboutTab>(initial);
  const [version, setVersion] = useState<string | null>(null);
  useEffect(() => {
    getVersion().then(setVersion, () => {});
  }, []);

  return (
    <Dialog title="Akış Hakkında" onClose={onClose} className="max-w-lg p-0" bare>
      <header className="flex items-center gap-3 px-6 pt-6 pb-4">
        <span className="flex size-11 items-center justify-center rounded-xl bg-primary/10 text-primary" aria-hidden>
          <ArrowDownToLine className="size-6" />
        </span>
        <div>
          <p className="text-lg leading-tight font-semibold tracking-tight">Akış</p>
          <p className="text-xs text-muted-foreground">
            Sürüm {version ?? "…"} · {platform()}
          </p>
        </div>
      </header>
      <div role="tablist" aria-label="Hakkında" className="mx-6 inline-flex w-fit rounded-lg bg-muted p-0.5">
        {TABS.map((t) => (
          <button
            key={t.id}
            role="tab"
            type="button"
            aria-selected={tab === t.id}
            onClick={() => setTab(t.id)}
            className={cn(
              "rounded-md px-3 py-1 text-xs font-medium outline-none transition-colors focus-visible:ring-2 focus-visible:ring-ring",
              tab === t.id ? "bg-background text-foreground shadow-sm" : "text-muted-foreground hover:text-foreground",
            )}
          >
            {t.label}
          </button>
        ))}
      </div>
      <div role="tabpanel" className="max-h-[min(480px,calc(100vh-14rem))] overflow-y-auto px-6 pt-4 pb-6">
        {tab === "akis" && (
          <div className="grid gap-4 text-sm">
            <p className="text-muted-foreground">Hızlı, sade bir indirme yöneticisi. İndirmeler, kuyruklar ve zamanlayıcı bu bilgisayarda çalışır; hesap gerekmez.</p>
            <section className="grid gap-2">
              <h3 className="text-xs font-semibold tracking-wide text-muted-foreground uppercase">Güncellemeler</h3>
              <UpdateSection />
            </section>
          </div>
        )}
        {tab === "gizlilik" && <Privacy />}
        {tab === "lisanslar" && <Licenses />}
      </div>
    </Dialog>
  );
}
