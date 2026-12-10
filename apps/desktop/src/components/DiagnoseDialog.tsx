import { useEffect, useId, useRef, useState } from "react";
import { AnimatePresence, motion } from "motion/react";
import { CheckCircle2, Circle, Loader2, Stethoscope, TriangleAlert, XCircle } from "lucide-react";
import { Button } from "@/components/ui/button";
import { Dialog, field } from "@/components/ui/dialog";
import { engine, errorText, type DiagnoseStep, type FixKind, type StepState } from "@/lib/engine";
import { cn } from "@/lib/utils";
import { t } from "@/lib/i18n";

const ORDER: { id: DiagnoseStep["id"]; label: string }[] = [
  { id: "route", label: t("İnternet bağlantısı", "Internet connection") },
  { id: "proxy", label: t("Proxy", "Proxy") },
  { id: "dns", label: t("Ad çözümleme (DNS)", "Name resolution (DNS)") },
  { id: "connect", label: t("Sunucuya bağlantı", "Server connection") },
  { id: "tls", label: t("Güvenli bağlantı", "Secure connection") },
  { id: "inspect", label: t("HTTPS incelemesi", "HTTPS inspection") },
  { id: "clock", label: t("Saat", "Clock") },
  { id: "http", label: t("Sunucu yanıtı", "Server response") },
];

function StateIcon({ state }: { state: StepState | "pending" }) {
  const cls = "size-4";
  switch (state) {
    case "running":
      return <Loader2 className={cn(cls, "animate-spin text-primary")} aria-hidden />;
    case "ok":
      return <CheckCircle2 className={cn(cls, "text-success")} aria-hidden />;
    case "warn":
      return <TriangleAlert className={cn(cls, "text-amber-600 dark:text-amber-400")} aria-hidden />;
    case "fail":
      return <XCircle className={cn(cls, "text-destructive")} aria-hidden />;
    default:
      return <Circle className={cn(cls, "text-muted-foreground/40")} strokeDasharray="3 3" aria-hidden />;
  }
}

const SR: { [k in StepState | "pending"]: string } = { running: t("sınanıyor", "testing"), ok: t("sorunsuz", "no problem"), warn: t("dikkat", "warning"), fail: t("sorun", "problem"), skip: t("atlandı", "skipped"), pending: t("bekliyor", "waiting") };

/**
 * "Neden indiremiyorum?" (§13 madde 10): adresi indirmeyle aynı ayarlarla adım adım sınar.
 * Adımlar geldikçe çizilir; ilk takılan adım ve önerisi üstte özetlenir.
 */
export function DiagnoseDialog({ url: initial, onFix, onClose }: { url: string; onFix: (kind: FixKind) => void; onClose: () => void }) {
  const [url, setUrl] = useState(initial);
  const [steps, setSteps] = useState<Map<string, DiagnoseStep>>(new Map());
  const [phase, setPhase] = useState<"idle" | "running" | "done">("idle");
  const [error, setError] = useState<string | null>(null);
  const runId = useRef(0);
  const inputId = useId();

  async function run(target = url) {
    if (!target.trim()) return;
    const mine = ++runId.current;
    setSteps(new Map());
    setError(null);
    setPhase("running");
    try {
      await engine.diagnose(target.trim(), (s) => {
        if (runId.current !== mine) return;
        setSteps((m) => new Map(m).set(s.id, s));
      });
    } catch (e) {
      if (runId.current === mine) setError(errorText(e));
    }
    if (runId.current === mine) setPhase("done");
  }

  useEffect(() => {
    if (initial) run(initial);
    return () => {
      runId.current++;
    };
    // Yalnızca açılışta; sonraki denemeler düğmeyle.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  const list = [...steps.values()];
  const failed = list.find((s) => s.state === "fail");
  const warned = list.filter((s) => s.state === "warn");
  const verdict =
    phase !== "done"
      ? null
      : failed
        ? { tone: "fail" as const, title: t(`Takıldığı adım: ${failed.label}`, `Stuck at: ${failed.label}`), text: null, fix: failed.fix, step: failed.id }
        : warned.length
          ? { tone: "warn" as const, title: t(`Bağlantı çalışıyor; ${warned[0].label} adımına bakın`, `The connection works; check the step: ${warned[0].label}`), text: null, fix: warned[0].fix, step: warned[0].id }
          : { tone: "ok" as const, title: t("Bağlantıda sorun görünmüyor", "No problem found with the connection"), text: t("Ağ, DNS, sertifika ve sunucu yanıtı sorunsuz. İndirme yine olmuyorsa yeniden deneyin.", "Network, DNS, certificate and server response are fine. If the download still fails, try again."), fix: null, step: null };

  return (
    <Dialog title={t("Neden indiremiyorum?", "Why can't I download?")} onClose={onClose} className="max-w-xl">
      <form
        className="-mt-1 mb-4 flex gap-2"
        onSubmit={(e) => {
          e.preventDefault();
          run();
        }}
      >
        <label htmlFor={inputId} className="sr-only">{t("Sınanacak adres", "Address to test")}</label>
        <input id={inputId} className={cn(field, "font-mono text-xs")} value={url} spellCheck={false} placeholder="https://…" autoFocus={!initial} onChange={(e) => setUrl(e.target.value)} />
        <Button type="submit" disabled={!url.trim() || phase === "running"}>
          <Stethoscope aria-hidden /> {phase === "done" ? t("Yeniden sına", "Test again") : t("Sına", "Test")}
        </Button>
      </form>

      <AnimatePresence initial={false}>
        {verdict && (
          <motion.div
            initial={{ opacity: 0, height: 0 }}
            animate={{ opacity: 1, height: "auto" }}
            exit={{ opacity: 0, height: 0 }}
            className="overflow-hidden"
          >
            <div
              role="status"
              className={cn(
                "mb-4 grid gap-2 rounded-xl p-3 ring-1 ring-inset",
                verdict.tone === "fail" && "bg-destructive/6 ring-destructive/15",
                verdict.tone === "warn" && "bg-amber-500/8 ring-amber-500/20",
                verdict.tone === "ok" && "bg-success/8 ring-success/20",
              )}
            >
              <p className="text-13 font-semibold">{verdict.title}</p>
              {verdict.text && <p className="text-xs leading-relaxed text-muted-foreground">{verdict.text}</p>}
              {verdict.fix && (
                <div>
                  <Button size="sm" onClick={() => onFix(verdict.fix!.kind)}>{verdict.fix.label}</Button>
                </div>
              )}
            </div>
          </motion.div>
        )}
      </AnimatePresence>

      <ol className="relative grid" aria-label={t("Adımlar", "Steps")} aria-busy={phase === "running"}>
        {ORDER.map((o, i) => {
          const s = steps.get(o.id);
          const state: StepState | "pending" = s?.state ?? "pending";
          const last = i === ORDER.length - 1;
          return (
            <li key={o.id} className="relative grid grid-cols-[1.25rem_1fr] gap-x-3 pb-3 last:pb-0">
              {!last && <span className={cn("absolute top-6 bottom-0 left-[0.6rem] w-px", state === "pending" || state === "skip" ? "bg-border/60" : "bg-border")} aria-hidden />}
              <span className="relative grid h-5 place-items-center bg-background">
                <StateIcon state={state} />
              </span>
              <div className="min-w-0">
                <p className={cn("text-13 leading-5", state === "pending" || state === "skip" ? "text-muted-foreground" : "font-medium")}>
                  {o.label}
                  <span className="sr-only">: {SR[state]}</span>
                </p>
                <AnimatePresence initial={false}>
                  {s?.detail && (
                    <motion.p
                      initial={{ opacity: 0, y: -2 }}
                      animate={{ opacity: 1, y: 0 }}
                      className={cn("text-xs leading-relaxed break-words", s.state === "fail" ? "text-foreground" : "text-muted-foreground", "select-text")}
                    >
                      {s.detail}
                    </motion.p>
                  )}
                </AnimatePresence>
                {/* Özetteki adımın düğmesi özette; burada tekrar etme. */}
                {s?.fix && s.state !== "ok" && verdict?.step !== s.id && (
                  <Button size="sm" variant="secondary" className="mt-1.5" onClick={() => onFix(s.fix!.kind)}>
                    {s.fix.label}
                  </Button>
                )}
              </div>
            </li>
          );
        })}
      </ol>

      {error && <p role="alert" className="mt-3 text-xs text-destructive">{error}</p>}
      <p className="mt-4 border-t border-border pt-3 text-11 leading-relaxed text-muted-foreground">
        {t("İndirmeyle aynı ayarlarla (proxy, DNS, site kuralı) tek bir küçük istek gönderilir; dosyaya bir şey yazılmaz. Sistem DNS'i adı çözemezse engel mi diye ad Cloudflare'in şifreli DNS'ine de sorulur.", "A single small request is sent with the same settings as the download (proxy, DNS, site rule); nothing is written to a file. If the system DNS cannot resolve the name, the name is also looked up through Cloudflare's encrypted DNS to check whether it is being blocked.")}
      </p>
    </Dialog>
  );
}
