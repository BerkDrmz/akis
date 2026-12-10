import { useEffect, useState } from "react";
import { AnimatePresence, motion } from "motion/react";
import { ArrowUpCircle, X } from "lucide-react";
import { Button } from "@/components/ui/button";
import { engine, type UpdateStatus } from "@/lib/engine";
import { locale, t } from "@/lib/i18n";

/** Güncelleme durumunu izler (P06): ilk değer komuttan, sonrası olaylardan. */
export function useUpdateStatus(): UpdateStatus | null {
  const [status, setStatus] = useState<UpdateStatus | null>(null);
  useEffect(() => {
    let alive = true;
    engine.updateStatus().then((s) => alive && setStatus(s));
    const off = engine.onEvent((e) => e.kind === "update" && setStatus(e.status));
    return () => {
      alive = false;
      off.then((f) => f());
    };
  }, []);
  return status;
}

const mb = (n: number) => `${(n / 1048576).toFixed(1)} MB`;

function Progress({ done, total }: { done: number; total: number | null }) {
  const pct = total ? Math.min(100, (done / total) * 100) : null;
  return (
    <div className="grid gap-1">
      <div
        role="progressbar"
        aria-label={t("Güncelleme indiriliyor", "Downloading update")}
        aria-valuemin={0}
        aria-valuemax={100}
        aria-valuenow={pct === null ? undefined : Math.round(pct)}
        className="h-1 overflow-hidden rounded-full bg-muted"
      >
        <motion.div
          className="h-full rounded-full bg-primary"
          initial={false}
          animate={{ width: pct === null ? "30%" : `${pct}%` }}
          transition={{ type: "tween", duration: 0.2 }}
        />
      </div>
      <span className="text-xs text-muted-foreground tabular-nums">
        {mb(done)}
        {total ? ` / ${mb(total)}` : ""}
      </span>
    </div>
  );
}

function when(sec: number) {
  return new Date(sec * 1000).toLocaleString(locale(), { dateStyle: "short", timeStyle: "short" });
}

/** Genel penceresindeki "Güncellemeler" satırı: durum, denetle, güncelle. */
export function UpdateSection() {
  const status = useUpdateStatus();
  const [error, setError] = useState<string | null>(null);
  if (!status) return null;
  const busy = status.state === "checking" || status.state === "downloading" || status.state === "restarting";
  const check = () => (setError(null), engine.checkUpdate());
  const install = () => (setError(null), engine.installUpdate().catch((e) => setError(String(e))));

  let text: React.ReactNode;
  switch (status.state) {
    case "unavailable":
      text = status.reason;
      break;
    case "idle":
      text = t("Henüz denetlenmedi.", "Not checked yet.");
      break;
    case "checking":
      text = t("Denetleniyor…", "Checking…");
      break;
    case "current":
      text = t(`Akış güncel (${status.version}). Son denetim: ${when(status.checked_at)}.`, `Akış is up to date (${status.version}). Last checked: ${when(status.checked_at)}.`);
      break;
    case "available":
      text = (
        <>
          <span className="font-medium text-foreground">{t(`Akış ${status.version} hazır`, `Akış ${status.version} is ready`)}</span> {t(`(şu an ${status.current}).`, `(currently ${status.current}).`)}
          {status.install.mode === "manual" && <span className="mt-1 block">{status.install.reason}</span>}
        </>
      );
      break;
    case "downloading":
      text = t(`Akış ${status.version} indiriliyor; imzası doğrulanınca kurulacak.`, `Downloading Akış ${status.version}; it will be installed once its signature is verified.`);
      break;
    case "restarting":
      text = t(`Akış ${status.version} kuruldu; yeniden başlatılıyor…`, `Akış ${status.version} installed; restarting…`);
      break;
    case "failed":
      text = status.message;
      break;
  }

  return (
    <div className="grid gap-2">
      <p role="status" className={`text-xs ${status.state === "failed" ? "text-destructive" : "text-muted-foreground"}`}>
        {text}
      </p>
      {status.state === "downloading" && <Progress done={status.done} total={status.total} />}
      {status.state === "available" && status.notes && (
        <div className="max-h-28 overflow-y-auto rounded-md border border-border px-3 py-2 text-xs whitespace-pre-line text-muted-foreground">
          {status.notes}
        </div>
      )}
      {error && error !== (status.state === "failed" ? status.message : null) && (
        <p role="alert" className="text-xs text-destructive">{error}</p>
      )}
      {status.state !== "unavailable" && (
        <div className="flex gap-2">
          {status.state === "available" && status.install.mode === "auto" && (
            <Button size="sm" disabled={busy} onClick={install}>{t("Şimdi güncelle", "Update now")}</Button>
          )}
          <Button size="sm" variant="secondary" disabled={busy} onClick={check}>
            {status.state === "checking" ? t("Denetleniyor…", "Checking…") : t("Şimdi denetle", "Check now")}
          </Button>
        </div>
      )}
    </div>
  );
}

/** Ana pencerede yeni sürüm bandı (kendiliğinden yapılan denetim bulursa). */
export function UpdateBanner() {
  const status = useUpdateStatus();
  const [hidden, setHidden] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);
  const version =
    status && (status.state === "available" || status.state === "downloading" || status.state === "restarting") ? status.version : null;
  const failed = status?.state === "failed" && error !== null;
  const show = (version !== null && hidden !== version) || (failed && hidden !== "failed");

  return (
    <AnimatePresence>
      {show && status && (
        <motion.div
          role="status"
          initial={{ opacity: 0, y: -6 }}
          animate={{ opacity: 1, y: 0 }}
          exit={{ opacity: 0, y: -6 }}
          className="mx-4 mt-2 grid gap-1.5 rounded-lg bg-primary/8 px-3 py-2 text-xs ring-1 ring-primary/15 ring-inset"
        >
          <div className="flex items-center gap-2">
            <ArrowUpCircle className="size-4 shrink-0 text-primary" aria-hidden />
            <span className="min-w-0 flex-1">
              {status.state === "available" && (
                <>
                  <span className="font-medium">Akış {status.version}</span> {t("hazır.", "is ready.")}
                  {status.install.mode === "manual" && <span className="text-muted-foreground"> {status.install.reason}</span>}
                </>
              )}
              {status.state === "downloading" && <>{t(`Akış ${status.version} indiriliyor…`, `Downloading Akış ${status.version}…`)}</>}
              {status.state === "restarting" && <>{t(`Akış ${status.version} kuruldu; yeniden başlatılıyor…`, `Akış ${status.version} installed; restarting…`)}</>}
              {status.state === "failed" && <span className="text-destructive">{status.message}</span>}
            </span>
            {status.state === "available" && status.install.mode === "auto" && (
              <Button size="sm" className="h-7" onClick={() => (setError(null), engine.installUpdate().catch((e) => setError(String(e))))}>
                {t("Şimdi güncelle", "Update now")}
              </Button>
            )}
            {status.state === "available" && (
              <Button size="sm" variant="ghost" className="h-7" onClick={() => setHidden(status.version)}>{t("Sonra", "Later")}</Button>
            )}
            {status.state === "failed" && (
              <button type="button" onClick={() => (setHidden("failed"), setError(null))} aria-label={t("Kapat", "Close")}>
                <X className="size-4" />
              </button>
            )}
          </div>
          {status.state === "downloading" && <Progress done={status.done} total={status.total} />}
        </motion.div>
      )}
    </AnimatePresence>
  );
}
