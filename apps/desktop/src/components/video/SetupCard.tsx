import { useState } from "react";
import { AnimatePresence, motion } from "motion/react";
import { Check, Download, Loader2, TriangleAlert } from "lucide-react";
import { Button } from "@/components/ui/button";
import { engine, errorText, type ToolInstall, type ToolKind, type ToolStatus } from "@/lib/engine";
import { t } from "@/lib/i18n";
import { cn } from "@/lib/utils";
import { toolName } from "@/lib/video";
import { percent } from "./useInstalls";

type Need = { kind: ToolKind; size: number; tr: string; en: string };
export type SetupFor = "video" | "gallery";

/** Gereken araçlar; `size` yaklaşık indirme boyutudur (MB). */
const NEEDED: { [k in SetupFor]: Need[] } = {
  video: [
    { kind: "yt_dlp", size: 45, tr: "Videoyu siteden alır", en: "Fetches the video from the site" },
    { kind: "ffmpeg", size: 29, tr: "Görüntüyle sesi birleştirir", en: "Joins picture and sound" },
    { kind: "ffprobe", size: 29, tr: "Dosyayı denetler, kapak ekler", en: "Checks the file, adds cover art" },
    { kind: "js_runtime", size: 45, tr: "YouTube için gerekli", en: "Required for YouTube" },
  ],
  gallery: [{ kind: "gallery_dl", size: 23, tr: "Sitedeki resimleri bulur", en: "Finds the images on the site" }],
};

export const missingTools = (tools: ToolStatus[], what: SetupFor) => NEEDED[what].filter((n) => tools.some((x) => x.kind === n.kind && !x.path));

type Step = "wait" | "run" | "ok" | "fail";

/** Eksik araçları tek düğmeyle sırayla kurar; hepsi resmî kaynaktan, SHA-256 denetimiyle. */
export function SetupCard({ what, tools, installs, onDone }: { what: SetupFor; tools: ToolStatus[]; installs: ToolInstall[]; onDone: () => void }) {
  // Kurulum sürerken liste kaymasın: adımlar başta sabitlenir.
  const [plan] = useState(() => missingTools(tools, what));
  const [steps, setSteps] = useState<{ [k in ToolKind]?: Step }>({});
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const status = (k: ToolKind) => tools.find((x) => x.kind === k);
  const auto = plan.filter((n) => status(n.kind)?.updatable);
  const manual = plan.filter((n) => !status(n.kind)?.updatable && status(n.kind)?.hint);
  // Kurulum başka sekmeden ya da pencere kapanmadan önce başlamış olabilir.
  const working = busy || auto.some((n) => installs.some((x) => x.kind === n.kind));
  const total = auto.reduce((n, x) => n + x.size, 0);

  async function install() {
    setBusy(true);
    setError(null);
    let failed = false;
    for (const n of auto) {
      if (steps[n.kind] === "ok") continue;
      setSteps((s) => ({ ...s, [n.kind]: "run" }));
      try {
        await engine.toolsUpdate(n.kind);
        setSteps((s) => ({ ...s, [n.kind]: "ok" }));
      } catch (e) {
        failed = true;
        setSteps((s) => ({ ...s, [n.kind]: "fail" }));
        setError(errorText(e));
        break;
      }
    }
    setBusy(false);
    if (!failed) onDone();
  }

  return (
    <section aria-label={t("Kurulum", "Setup")} className="grid gap-3 rounded-xl bg-muted/50 p-4 ring-1 ring-border ring-inset">
      <div>
        <h3 className="text-sm font-semibold">{what === "video" ? t("Video indirmek için bir kerelik kurulum", "One-time setup for video downloads") : t("Galeri indirmek için bir kerelik kurulum", "One-time setup for gallery downloads")}</h3>
        <p className="mt-0.5 text-xs leading-relaxed text-muted-foreground">
          {t(
            `Akış ${NEEDED[what].length > 1 ? "aşağıdaki ücretsiz araçları resmî kaynaklarından" : "aşağıdaki ücretsiz aracı resmî kaynağından"} indirip denetler${total ? ` (yaklaşık ${total} MB)` : ""}. Yalnızca Akış'ın kendi klasörüne kurulur.`,
            NEEDED[what].length > 1
              ? `Akış downloads these free tools from their official sources and verifies them${total ? ` (about ${total} MB)` : ""}. They are installed only in Akış's own folder.`
              : `Akış downloads this free tool from its official source and verifies it${total ? ` (about ${total} MB)` : ""}. It is installed only in Akış's own folder.`,
          )}
        </p>
      </div>
      <ul className="grid gap-1.5">
        {plan.map((n) => {
          const live = installs.find((x) => x.kind === n.kind);
          const s: Step = live ? "run" : status(n.kind)?.path ? "ok" : (steps[n.kind] ?? "wait");
          const pct = percent(live);
          return (
            <li key={n.kind} className="flex items-center gap-2.5 text-xs">
              <span
                className={cn(
                  "grid size-5 shrink-0 place-items-center rounded-full",
                  s === "ok" ? "bg-success/15 text-success" : s === "fail" ? "bg-destructive/12 text-destructive" : "bg-background text-muted-foreground ring-1 ring-border ring-inset",
                )}
                aria-hidden
              >
                {s === "ok" ? <Check className="size-3" /> : s === "fail" ? <TriangleAlert className="size-3" /> : s === "run" ? <Loader2 className="size-3 animate-spin" /> : null}
              </span>
              <span className="font-medium">{toolName(status(n.kind))}</span>
              <span className="text-muted-foreground">{t(n.tr, n.en)}</span>
              <span className="ml-auto text-muted-foreground tabular-nums">
                {s === "run" ? (pct === null ? t("Kuruluyor…", "Installing…") : t(`İniyor %${pct}`, `Downloading ${pct}%`)) : s === "ok" ? t("Kuruldu", "Installed") : s === "fail" ? t("Kurulamadı", "Failed") : null}
              </span>
            </li>
          );
        })}
      </ul>
      {manual.map((n) => (
        <p key={n.kind} className="text-xs text-muted-foreground">
          {toolName(status(n.kind))}: <code className="font-mono select-text">{status(n.kind)?.hint}</code>
        </p>
      ))}
      <AnimatePresence>
        {error && (
          <motion.p role="alert" initial={{ opacity: 0 }} animate={{ opacity: 1 }} exit={{ opacity: 0 }} className="text-xs text-destructive">
            {error}
          </motion.p>
        )}
      </AnimatePresence>
      {auto.length > 0 && (
        <Button className="justify-self-start" disabled={working} onClick={() => void install()}>
          {working ? <Loader2 className="animate-spin" aria-hidden /> : <Download aria-hidden />}
          {working ? t("Kuruluyor…", "Installing…") : error ? t("Yeniden dene", "Try again") : t("Kur", "Install")}
        </Button>
      )}
    </section>
  );
}
