import { useEffect, useState } from "react";
import { Check, Copy, FolderOpen } from "lucide-react";
import { Button } from "@/components/ui/button";
import { Dialog, area } from "@/components/ui/dialog";
import { engine } from "@/lib/engine";
import { t } from "@/lib/i18n";

/**
 * Sorun bildir (P12): ne olduğunu yazın; sistem bilgisi ve son günlük satırları eklenir.
 * Hiçbir yere gönderilmez; kullanıcı metni kopyalayıp iletir.
 */
export function ReportDialog({ onClose, onCrashReports }: { onClose: () => void; onCrashReports: () => void }) {
  const [info, setInfo] = useState<string | null>(null);
  const [what, setWhat] = useState("");
  const [copied, setCopied] = useState(false);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    engine.problemReport().then(setInfo, (e) => setError(String(e)));
  }, []);

  const text = () => `${what.trim() ? `${t("Ne oldu:", "What happened:")}\n${what.trim()}\n\n` : ""}${info ?? ""}`;
  const copy = () =>
    navigator.clipboard.writeText(text()).then(
      () => (setCopied(true), setTimeout(() => setCopied(false), 2000)),
      () => setError(t("Pano kullanılamıyor.", "Clipboard unavailable.")),
    );

  return (
    <Dialog title={t("Sorun bildir", "Report a problem")} onClose={onClose} className="max-w-xl">
      <div className="grid gap-3 text-sm">
        <p className="text-muted-foreground">
          {t("Ne yaptığınızı ve ne beklediğinizi yazın. Akış sürümü, işletim sistemi ve son günlük satırları eklenir; günlükte adreslerin yalnızca sunucu adı durur. Metin hiçbir yere gönderilmez: kopyalayıp sorunu bildirdiğiniz yere yapıştırın.", "Describe what you did and what you expected. The Akış version, operating system and the latest log lines are added; in the log, addresses keep only the host name. Nothing is sent anywhere: copy the text and paste it where you report the problem.")}
        </p>
        <label className="grid gap-1">
          <span className="text-xs font-medium">{t("Ne oldu?", "What happened?")}</span>
          <textarea className={area + " min-h-20 font-sans text-sm"} value={what} onChange={(e) => setWhat(e.target.value)} placeholder={t("Örnek: Kuyruk saatinde başlamadı; Akış açıktı.", "Example: The queue did not start at its scheduled time; Akış was open.")} autoFocus />
        </label>
        <details className="group rounded-md border border-border">
          <summary className="cursor-pointer px-3 py-2 text-xs text-muted-foreground select-none">{t("Eklenecek bilgiler", "Information to be included")}</summary>
          <pre className="max-h-48 overflow-auto border-t border-border px-3 py-2 font-mono text-11 leading-relaxed whitespace-pre-wrap text-muted-foreground">{info ?? t("Hazırlanıyor…", "Preparing…")}</pre>
        </details>
        <p className="text-xs text-muted-foreground">
          {t("Akış çöktüyse ya da donduysa raporu daha ayrıntılıdır:", "If Akış crashed or froze, its report is more detailed:")}{" "}
          <button type="button" className="font-medium text-primary hover:underline" onClick={onCrashReports}>{t("Çökme ve donma raporları", "Crash and hang reports")}</button>
        </p>
        {error && <p role="alert" className="text-xs text-destructive">{error}</p>}
        <div className="flex flex-wrap justify-end gap-2">
          <Button variant="ghost" onClick={() => engine.revealLogs().catch((e) => setError(String(e)))}><FolderOpen /> {t("Günlüğü göster", "Show log")}</Button>
          <Button onClick={copy} disabled={!info}>{copied ? <Check /> : <Copy />} {copied ? t("Kopyalandı", "Copied") : t("Kopyala", "Copy")}</Button>
        </div>
      </div>
    </Dialog>
  );
}
