import { useEffect, useMemo, useRef, useState } from "react";
import { motion } from "motion/react";
import { ChevronRight, Search } from "lucide-react";
import { Dialog } from "@/components/ui/dialog";
import { Button } from "@/components/ui/button";
import { parseGuide, searchTopics, type Block, type Guide, type Inline } from "@/lib/guide";
import { cn } from "@/lib/utils";
import sorun from "@/help/sorun-giderme.md?raw";
import kilavuz from "@/help/kilavuz.md?raw";
import sorunEn from "@/help/en/sorun-giderme.md?raw";
import kilavuzEn from "@/help/en/kilavuz.md?raw";
import type { HelpDoc } from "@/lib/help";
import { isEn, t } from "@/lib/i18n";

const SOURCES: Record<HelpDoc, string> = isEn() ? { sorun: sorunEn, kilavuz: kilavuzEn } : { sorun, kilavuz };
// Açılışı yavaşlatmasın: ilk açılışta ayrıştırılır.
const parsed: Partial<Record<HelpDoc, Guide>> = {};
const getGuide = (doc: HelpDoc) => (parsed[doc] ??= parseGuide(SOURCES[doc]));

/** Rehberdeki `akis:` eylemleri; `help-<konu>` sorun giderme rehberinin o konusunu açar. */
export type HelpAction = "diagnose" | "logs" | "connections" | "network" | "general" | "clock" | "add" | "categories" | "throttle" | "queue" | "tools" | `help-${string}`;

/** `onAction`: `akis:` eylemi ya da `#konu` (başında `#`). */
function Text({ inl, onAction }: { inl: Inline[]; onAction: (a: string) => void }) {
  return (
    <>
      {inl.map((i, k) =>
        i.t === "bold" ? (
          <strong key={k} className="font-semibold text-foreground">{i.v}</strong>
        ) : i.t === "code" ? (
          <code key={k} className="rounded bg-muted px-1 py-px font-mono text-[0.92em] text-foreground">{i.v}</code>
        ) : i.t === "action" || i.t === "topic" ? (
          <button
            key={k}
            type="button"
            className="font-medium text-primary underline-offset-2 outline-none hover:underline focus-visible:ring-2 focus-visible:ring-ring"
            onClick={() => onAction(i.t === "topic" ? `#${i.topic}` : i.action)}
          >
            {i.v}
          </button>
        ) : (
          <span key={k}>{i.v}</span>
        ),
      )}
    </>
  );
}

export function Blocks({ blocks, onAction }: { blocks: Block[]; onAction: (a: string) => void }) {
  return (
    <>
      {blocks.map((b, k) => {
        switch (b.t) {
          case "p":
            return <p key={k}><Text inl={b.inl} onAction={onAction} /></p>;
          case "h3":
            return <h4 key={k} data-heading={b.text} className="-mx-1.5 scroll-mt-4 rounded-md px-1.5 pt-1 text-13 font-semibold text-foreground transition-colors duration-700">{b.text}</h4>;
          case "ul":
          case "ol": {
            const L = b.t === "ul" ? "ul" : "ol";
            return (
              <L key={k} className={cn("grid gap-1.5 pl-5", b.t === "ul" ? "list-disc" : "list-decimal", "marker:text-muted-foreground/70")}>
                {b.items.map((it, j) => (
                  <li key={j} className="pl-0.5 whitespace-pre-line"><Text inl={it} onAction={onAction} /></li>
                ))}
              </L>
            );
          }
          case "actions":
            return (
              <div key={k} className="flex flex-wrap gap-1.5 pt-1">
                {b.items.map((a, j) => (
                  <Button key={a.action} size="sm" variant={j === 0 ? "default" : "secondary"} onClick={() => onAction(a.action)}>
                    {a.label}
                  </Button>
                ))}
              </div>
            );
        }
      })}
    </>
  );
}

/** Sorun giderme rehberi (P09) ve kullanım kılavuzu (P12): solda konular ve arama, sağda seçili konu. */
export function HelpDialog({ doc, topic, heading, onClose, onAction }: { doc: HelpDoc; topic: string | null; heading?: string; onClose: () => void; onAction: (a: HelpAction) => void }) {
  const guide = getGuide(doc);
  const [query, setQuery] = useState("");
  const [current, setCurrent] = useState(() => guide.topics.find((x) => x.id === topic)?.id ?? guide.topics[0].id);
  const article = useRef<HTMLDivElement>(null);
  const found = useMemo(() => searchTopics(guide.topics, query), [guide, query]);
  const shown = guide.topics.find((x) => x.id === current) ?? guide.topics[0];

  const select = (id: string) => {
    setCurrent(id);
    article.current?.scrollTo({ top: 0 });
  };
  const act = (a: string) => (a.startsWith("#") ? select(a.slice(1)) : onAction(a as HelpAction));

  // ⌘K'dan bir tarif seçildiyse o başlığa kay ve kısa süre vurgula.
  useEffect(() => {
    if (!heading) return;
    const el = [...(article.current?.querySelectorAll<HTMLElement>("[data-heading]") ?? [])].find((x) => x.dataset.heading === heading);
    if (!el) return;
    el.scrollIntoView({ block: "start" });
    el.classList.add("bg-amber-500/15");
    const id = window.setTimeout(() => el.classList.remove("bg-amber-500/15"), 1600);
    return () => window.clearTimeout(id);
  }, [heading]);

  return (
    <Dialog title={guide.title || t("Sorun giderme", "Troubleshooting")} onClose={onClose} className="max-w-3xl p-0" bare>
      <div className="grid h-[min(640px,calc(100vh-3rem))] grid-cols-[13.5rem_1fr] overflow-hidden rounded-2xl">
        <nav aria-label={t("Konular", "Topics")} className="flex min-h-0 flex-col gap-2 border-r border-border bg-muted/40 p-3">
          <h2 className="px-1.5 pt-1 text-sm font-semibold">{guide.title || t("Sorun giderme", "Troubleshooting")}</h2>
          <label className="relative block">
            <span className="sr-only">{t("Rehberde ara", "Search the guide")}</span>
            <Search className="pointer-events-none absolute top-1/2 left-2.5 size-3.5 -translate-y-1/2 text-muted-foreground" aria-hidden />
            <input
              type="search"
              value={query}
              onChange={(e) => setQuery(e.target.value)}
              onKeyDown={(e) => e.key === "Enter" && found[0] && select(found[0].id)}
              placeholder={t("Ara", "Search")}
              className="h-8 w-full rounded-md border border-border bg-background pr-2 pl-8 text-13 outline-none focus-visible:ring-2 focus-visible:ring-ring"
            />
          </label>
          <ul className="-mx-1 grid min-h-0 content-start gap-px overflow-y-auto px-1">
            {found.map((x) => (
              <li key={x.id}>
                <button
                  type="button"
                  aria-current={x.id === shown.id ? "page" : undefined}
                  onClick={() => select(x.id)}
                  className={cn(
                    "flex w-full items-center gap-1.5 rounded-md px-2 py-1.5 text-left text-13 leading-snug outline-none transition-colors focus-visible:ring-2 focus-visible:ring-ring",
                    x.id === shown.id
                      ? "bg-background font-medium text-foreground shadow-sm ring-1 ring-border"
                      : "text-muted-foreground hover:bg-accent/60 hover:text-foreground",
                  )}
                >
                  <span className="flex-1">{x.title}</span>
                  <ChevronRight className={cn("size-3 shrink-0", x.id === shown.id ? "opacity-60" : "opacity-0")} aria-hidden />
                </button>
              </li>
            ))}
            {found.length === 0 && <li className="px-2 py-1.5 text-xs text-muted-foreground">{t("Eşleşen konu yok.", "No matching topics.")}</li>}
          </ul>
        </nav>
        <div ref={article} className="min-h-0 overflow-y-auto">
          {/* Çıkış canlandırması beklenmez: pencere arkadayken kare durursa içerik takılmasın. */}
          <motion.article
            key={shown.id}
            initial={{ opacity: 0.4, y: 3 }}
            animate={{ opacity: 1, y: 0 }}
            transition={{ duration: 0.14 }}
            aria-labelledby={`yardim-${shown.id}`}
            className="grid gap-3 px-6 pt-5 pb-8 pr-12 text-13 leading-relaxed text-muted-foreground"
          >
            <h3 id={`yardim-${shown.id}`} className="text-lg font-semibold tracking-tight text-foreground">{shown.title}</h3>
            <Blocks blocks={shown.blocks} onAction={act} />
          </motion.article>
        </div>
      </div>
    </Dialog>
  );
}
