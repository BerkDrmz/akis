import { useEffect, useState } from "react";
import { Check, Copy, FolderOpen } from "lucide-react";
import { Button } from "@/components/ui/button";
import { Dialog, area } from "@/components/ui/dialog";
import { engine } from "@/lib/engine";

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

  const text = () => `${what.trim() ? `Ne oldu:\n${what.trim()}\n\n` : ""}${info ?? ""}`;
  const copy = () =>
    navigator.clipboard.writeText(text()).then(
      () => (setCopied(true), setTimeout(() => setCopied(false), 2000)),
      () => setError("Pano kullanılamıyor."),
    );

  return (
    <Dialog title="Sorun bildir" onClose={onClose} className="max-w-xl">
      <div className="grid gap-3 text-sm">
        <p className="text-muted-foreground">
          Ne yaptığınızı ve ne beklediğinizi yazın. Akış sürümü, işletim sistemi ve son günlük satırları eklenir; günlükte adreslerin yalnızca sunucu adı durur. Metin hiçbir yere gönderilmez: kopyalayıp sorunu bildirdiğiniz yere yapıştırın.
        </p>
        <label className="grid gap-1">
          <span className="text-xs font-medium">Ne oldu?</span>
          <textarea className={area + " min-h-20 font-sans text-sm"} value={what} onChange={(e) => setWhat(e.target.value)} placeholder="Örnek: Kuyruk saatinde başlamadı; Akış açıktı." autoFocus />
        </label>
        <details className="group rounded-md border border-border">
          <summary className="cursor-pointer px-3 py-2 text-xs text-muted-foreground select-none">Eklenecek bilgiler</summary>
          <pre className="max-h-48 overflow-auto border-t border-border px-3 py-2 font-mono text-[11px] leading-relaxed whitespace-pre-wrap text-muted-foreground">{info ?? "Hazırlanıyor…"}</pre>
        </details>
        <p className="text-xs text-muted-foreground">
          Akış çöktüyse ya da donduysa raporu daha ayrıntılıdır:{" "}
          <button type="button" className="font-medium text-primary hover:underline" onClick={onCrashReports}>Çökme ve donma raporları</button>
        </p>
        {error && <p role="alert" className="text-xs text-destructive">{error}</p>}
        <div className="flex flex-wrap justify-end gap-2">
          <Button variant="ghost" onClick={() => engine.revealLogs().catch((e) => setError(String(e)))}><FolderOpen /> Günlüğü göster</Button>
          <Button onClick={copy} disabled={!info}>{copied ? <Check /> : <Copy />} {copied ? "Kopyalandı" : "Kopyala"}</Button>
        </div>
      </div>
    </Dialog>
  );
}
