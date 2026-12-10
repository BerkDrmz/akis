import { useCallback, useEffect, useId, useState } from "react";
import { AnimatePresence, motion } from "motion/react";
import { Bug, ClipboardCopy, FolderOpen, Hourglass, Send, ShieldCheck, Trash2, Zap } from "lucide-react";
import { Button } from "@/components/ui/button";
import { Dialog } from "@/components/ui/dialog";
import { engine, type CrashReport, type CrashReports } from "@/lib/engine";
import { cn } from "@/lib/utils";
import { plural, t } from "@/lib/i18n";

const KIND: Record<CrashReport["kind"], { label: string; Icon: typeof Bug }> = {
  crash: { label: t("Çökme", "Crash"), Icon: Zap },
  panic: { label: t("Hata", "Error"), Icon: Bug },
  hang: { label: t("Donma", "Freeze"), Icon: Hourglass },
};

const kb = (n: number) => (n < 1048576 ? `${Math.ceil(n / 1024)} KB` : `${(n / 1048576).toFixed(1)} MB`);

function useReports() {
  const [data, setData] = useState<CrashReports | null>(null);
  const reload = useCallback(() => engine.crashReports().then(setData).catch(() => setData(null)), []);
  useEffect(() => {
    reload();
  }, [reload]);
  return [data, reload] as const;
}

/**
 * Bir raporun metni ve işlemleri. Gönderim yalnızca derlemede adres varsa ve kullanıcı basarsa;
 * bellek dökümü ayrıca işaretlenmedikçe eklenmez.
 */
function ReportView({ report, canSend, onDeleted }: { report: CrashReport; canSend: boolean; onDeleted: () => void }) {
  const [text, setText] = useState<string | null>(null);
  const [dump, setDump] = useState(false);
  const [busy, setBusy] = useState(false);
  const [note, setNote] = useState<{ text: string; error?: boolean } | null>(null);
  const dumpId = useId();

  useEffect(() => {
    setText(null);
    setNote(null);
    setDump(false);
    engine.crashReport(report.id).then(setText).catch((e) => setText(String(e)));
  }, [report.id]);

  const run = async (f: () => Promise<void>, ok: string) => {
    setBusy(true);
    setNote(null);
    try {
      await f();
      setNote({ text: ok });
    } catch (e) {
      setNote({ text: String(e), error: true });
    } finally {
      setBusy(false);
    }
  };

  const sent = text?.startsWith("Gönderildi:");
  return (
    <div className="grid gap-3">
      <pre
        tabIndex={0}
        aria-label={t("Rapor içeriği", "Report contents")}
        className="max-h-72 overflow-auto rounded-lg border border-border bg-muted/40 p-3 font-mono text-11 leading-relaxed whitespace-pre-wrap text-foreground/90 outline-none focus-visible:ring-2 focus-visible:ring-ring"
      >
        {text ?? "…"}
      </pre>
      {canSend && report.dump_bytes !== null && (
        <label htmlFor={dumpId} className="flex items-start gap-2 text-xs text-muted-foreground">
          <input id={dumpId} type="checkbox" className="mt-0.5" checked={dump} onChange={(e) => setDump(e.target.checked)} />
          <span>
            {t("Bellek dökümünü de ekle", "Also include the memory dump")} ({kb(report.dump_bytes)}). {t("Çökme anındaki bellekten parçalar, örneğin adresler içerebilir.", "It contains pieces of memory from the time of the crash, such as addresses.")}
          </span>
        </label>
      )}
      <div className="flex flex-wrap items-center gap-2">
        <Button size="sm" variant="ghost" className="text-destructive" disabled={busy} onClick={() => run(async () => {
          await engine.deleteCrashReport(report.id);
          onDeleted();
        }, t("Silindi.", "Deleted."))}>
          <Trash2 aria-hidden />{t("Sil", "Delete")}
        </Button>
        <span className="flex-1" />
        <Button size="sm" variant="secondary" disabled={busy} onClick={() => run(() => engine.revealCrashReport(report.id), "")}>
          <FolderOpen aria-hidden />{t("Klasörde göster", "Show in Finder")}
        </Button>
        <Button size="sm" variant="secondary" disabled={busy || !text} onClick={() => run(() => engine.copyCrashReport(report.id), t("Rapor panoya kopyalandı.", "Report copied to the clipboard."))}>
          <ClipboardCopy aria-hidden />{t("Kopyala", "Copy")}
        </Button>
        {canSend && (
          <Button size="sm" disabled={busy || !text} onClick={() => run(async () => {
            await engine.sendCrashReport(report.id, dump);
            setText(await engine.crashReport(report.id));
          }, t("Rapor gönderildi. Teşekkürler.", "Report sent. Thank you."))}>
            <Send aria-hidden />{sent ? t("Yeniden gönder", "Send again") : t("Gönder", "Send")}
          </Button>
        )}
      </div>
      {note?.text && (
        <p role="status" className={cn("text-xs", note.error ? "text-destructive" : "text-muted-foreground")}>{note.text}</p>
      )}
    </div>
  );
}

function ReportPicker({ reports, selected, onSelect }: { reports: CrashReport[]; selected: string | null; onSelect: (id: string) => void }) {
  return (
    <div role="listbox" aria-label={t("Raporlar", "Reports")} className="flex gap-1.5 overflow-x-auto pb-1">
      {reports.map((r) => {
        const { label, Icon } = KIND[r.kind];
        const on = r.id === selected;
        return (
          <button
            key={r.id}
            role="option"
            aria-selected={on}
            onClick={() => onSelect(r.id)}
            className={cn(
              "relative flex shrink-0 items-center gap-2 rounded-lg border px-2.5 py-1.5 text-left text-xs transition-colors outline-none focus-visible:ring-2 focus-visible:ring-ring",
              on ? "border-primary/50 bg-primary/10 text-foreground" : "border-border text-muted-foreground hover:bg-muted/60",
            )}
          >
            <Icon className="size-3.5" aria-hidden />
            <span className="grid leading-tight">
              <span className="font-medium text-foreground">{label}</span>
              <span className="tabular-nums">{r.time.slice(5, 16).replace("-", ".")}</span>
            </span>
            {r.new && <span className="absolute -top-1 -right-1 size-2 rounded-full bg-primary" aria-label={t("yeni", "new")} />}
          </button>
        );
      })}
    </div>
  );
}

const PRIVACY = t("Raporlar yalnızca bu bilgisayarda durur; siz göndermedikçe hiçbir yere gitmez.", "Reports stay on this computer only; they go nowhere unless you send them.");

/** Açılışta yeni rapor varsa gösterilir (P07). Kapanınca raporlar görülmüş sayılır. */
export function CrashReportsDialog({ onClose }: { onClose: () => void }) {
  const [data, reload] = useReports();
  const [selected, setSelected] = useState<string | null>(null);
  const reports = data?.reports ?? [];
  const current = reports.find((r) => r.id === selected) ?? reports[0];

  const close = useCallback(() => {
    engine.markCrashReportsSeen().finally(onClose);
  }, [onClose]);

  useEffect(() => {
    if (data && data.reports.length === 0) close();
  }, [data, close]);

  const fresh = reports.filter((r) => r.new).length;
  return (
    <Dialog title={t("Akış bir sorunla karşılaştı", "Akış ran into a problem")} onClose={close} className="max-w-2xl">
      <div className="grid gap-4">
        <p className="text-sm text-muted-foreground">
          {fresh > 1 ? t(`Son oturumlarda ${fresh} sorun kaydedildi.`, `${fresh} problems were recorded in recent sessions.`) : current?.kind === "hang" ? t("Akış bir süre yanıt vermedi.", "Akış stopped responding for a while.") : t("Akış geçen sefer beklenmedik biçimde kapandı.", "Akış quit unexpectedly last time.")}{" "}
          {t("Raporu inceleyip göndermek size kalmış.", "It is up to you to review the report and send it.")}
        </p>
        {reports.length > 1 && <ReportPicker reports={reports} selected={current?.id ?? null} onSelect={setSelected} />}
        {current && <ReportView key={current.id} report={current} canSend={!!data?.can_send} onDeleted={() => { setSelected(null); reload(); }} />}
        <p className="flex items-center gap-1.5 text-xs text-muted-foreground">
          <ShieldCheck className="size-3.5 shrink-0" aria-hidden />
          {PRIVACY}
          {data && !data.can_send && t(" Bu derlemede gönderim adresi yok; raporu kopyalayıp sorun bildirimine ekleyebilirsiniz.", " This build has no send address; you can copy the report and attach it to a bug report.")}
        </p>
        <div className="flex justify-end">
          <Button onClick={close}>{t("Tamam", "OK")}</Button>
        </div>
      </div>
    </Dialog>
  );
}

/** Genel penceresinde "Günlük ve sorun raporları" bölümü. */
export function CrashSection() {
  const [data, reload] = useReports();
  const [open, setOpen] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);
  const reports = data?.reports ?? [];
  const current = reports.find((r) => r.id === open);

  return (
    <div className="grid gap-2">
      <h3 className="mt-2 text-xs font-semibold tracking-wide text-muted-foreground uppercase">{t("Günlük ve sorun raporları", "Log and problem reports")}</h3>
      <p className="-mt-1 text-xs text-muted-foreground">
        {t("Günlükte adreslerin yalnızca sunucu adı, indirmelerin numarası yazılır; parola ve dosya adı yazılmaz.", "The log records only the server name of addresses and the number of downloads; passwords and file names are not recorded.")} {PRIVACY}
      </p>
      <div className="flex flex-wrap items-center gap-2">
        <Button size="sm" variant="secondary" disabled={!data?.logs} onClick={() => engine.revealLogs().catch((e) => setError(String(e)))}>
          <FolderOpen aria-hidden />{t("Günlüğü göster", "Show log")}
        </Button>
        <span className="text-xs text-muted-foreground">
          {reports.length === 0 ? t("Kayıtlı sorun raporu yok.", "No saved problem reports.") : t(`${reports.length} rapor`, `${reports.length} ${plural(reports.length, "", "report", "reports")}`)}
        </span>
      </div>
      {error && <p role="status" className="text-xs text-destructive">{error}</p>}
      {reports.length > 0 && <ReportPicker reports={reports} selected={open} onSelect={(id) => setOpen(open === id ? null : id)} />}
      <AnimatePresence initial={false}>
        {current && (
          <motion.div
            key={current.id}
            initial={{ height: 0, opacity: 0 }}
            animate={{ height: "auto", opacity: 1 }}
            exit={{ height: 0, opacity: 0 }}
            transition={{ type: "tween", duration: 0.18 }}
            className="overflow-hidden"
          >
            <ReportView report={current} canSend={!!data?.can_send} onDeleted={() => { setOpen(null); reload(); }} />
          </motion.div>
        )}
      </AnimatePresence>
    </div>
  );
}

/** Açılışta yeni rapor var mı? */
export function useNewCrashReports(): [boolean, () => void] {
  const [show, setShow] = useState(false);
  useEffect(() => {
    engine.crashReports().then((r) => setShow(r.reports.some((x) => x.new))).catch(() => {});
  }, []);
  return [show, () => setShow(false)];
}
