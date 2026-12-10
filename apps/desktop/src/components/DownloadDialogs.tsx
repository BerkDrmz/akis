import { useEffect, useId, useState } from "react";
import { Loader2, ShieldAlert } from "lucide-react";
import { ConnectionFields, draftFrom, draftProxy, type ConnectionDraft } from "@/components/ConnectionFields";
import { Button } from "@/components/ui/button";
import { area, Dialog } from "@/components/ui/dialog";
import { engine, headersFromText, isFtp, headersToText, type CertCheck, type Record } from "@/lib/engine";

/** Durmuş bir indirmenin kendi ayarları (C09): UA, başlıklar, proxy, bağlantı sayısı, aynalar. */
export function DownloadSettingsForm({ record, onSaved, onCancel }: { record: Record; onSaved: () => void; onCancel?: () => void }) {
  const [draft, setDraft] = useState<ConnectionDraft>(() => draftFrom(record.settings, headersToText));
  const [mirrors, setMirrors] = useState(record.settings.mirrors.join("\n"));
  const [ftpActive, setFtpActive] = useState(!!record.settings.ftp_active);
  const ftp = isFtp(record.url);
  const [error, setError] = useState<string | null>(null);
  const [saved, setSaved] = useState(false);
  const mirrorsId = useId();
  const activeId = useId();

  async function save() {
    setError(null);
    setSaved(false);
    try {
      await engine.updateSettings(record.id, {
        connections: draft.connections ? Number(draft.connections) : null,
        user_agent: draft.userAgent.trim() || null,
        headers: headersFromText(draft.headers),
        proxy: draftProxy(draft),
        mirrors: mirrors.split(/\s+/).map((m) => m.trim()).filter(Boolean),
        sequential: record.settings.sequential,
        ftp_active: ftp ? ftpActive : record.settings.ftp_active,
      });
      setSaved(true);
      onSaved();
    } catch (e) {
      setError(String(e));
    }
  }

  return (
    <div>
      <ConnectionFields draft={draft} inheritLabel="Kural / genel" onChange={setDraft} />
      {ftp && (
        <label htmlFor={activeId} className="mt-3 flex items-start gap-2 text-sm">
          <input id={activeId} type="checkbox" className="mt-1" checked={ftpActive} onChange={(e) => setFtpActive(e.target.checked)} />
          <span>
            Pasif kipi kapat (etkin kip)
            <span className="block text-xs text-muted-foreground">Yalnızca pasif kipi kapalı sunucular için: veri bağlantısını sunucu açar. Proxy ve çoğu güvenlik duvarıyla çalışmaz.</span>
          </span>
        </label>
      )}
      <div className="mt-3">
        <label htmlFor={mirrorsId} className="mb-1 block text-xs font-medium">Aynalar <span className="font-normal text-muted-foreground">(aynı dosyanın başka adresleri, satır başına bir)</span></label>
        <textarea id={mirrorsId} className={area} value={mirrors} spellCheck={false} placeholder="https://ayna.ornek.org/dosya.iso" onChange={(e) => setMirrors(e.target.value)} />
        <p className="mt-1 text-xs text-muted-foreground">
          Bir ayna yalnızca aynı boyutta ve baştaki, ortadaki, sondaki baytları aynıysa kullanılır. Aynaya bu indirmenin çerezleri, başlıkları ve Referer'ı gitmez; bozulan ayna bırakılır.
        </p>
      </div>
      <div aria-live="polite" className="my-3 min-h-5 text-sm">
        {error && <span role="alert" className="text-destructive">{error}</span>}
        {saved && !error && <span className="text-muted-foreground">Kaydedildi.</span>}
      </div>
      <div className="flex gap-2">
        {onCancel && <Button className="ml-auto" variant="ghost" onClick={onCancel}>Vazgeç</Button>}
        <Button className={onCancel ? "" : "ml-auto"} onClick={save}>Kaydet</Button>
      </div>
      <p className="mt-3 text-xs text-muted-foreground">Sürdürüldüğünde önce aynı dosya olduğu denetlenir; değişmişse eldeki kısım korunur.</p>
    </div>
  );
}

export function DownloadSettingsDialog({ record, onClose }: { record: Record; onClose: () => void }) {
  return (
    <Dialog title="İndirmenin bağlantı ayarları" onClose={onClose}>
      <p className="mb-3 truncate text-xs text-muted-foreground" title={record.url}>{record.name ?? record.url}</p>
      <DownloadSettingsForm record={record} onSaved={onClose} onCancel={onClose} />
    </Dialog>
  );
}

/** "12AB34…" → "12:AB:34:…" (okunabilir parmak izi). */
const grouped = (hex: string) => hex.toUpperCase().match(/.{2}/g)?.join(":") ?? hex;

/**
 * Sertifikası doğrulanamayan site: kullanıcı yalnızca bu sertifikanın parmak izine, yalnızca bu
 * site için güvenebilir (C08). Doğrulama genel olarak asla kapanmaz.
 */
export function CertificateDialog({ record, onClose, onTrusted }: { record: Record; onClose: () => void; onTrusted: () => void }) {
  const [check, setCheck] = useState<CertCheck | null>(null);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    engine.checkCertificate(record.url).then(setCheck, (e) => setError(String(e)));
  }, [record.url]);

  async function trust() {
    if (!check) return;
    setError(null);
    try {
      await engine.trustCertificate(check.host, check.sha256);
      onTrusted();
    } catch (e) {
      setError(String(e));
    }
  }

  return (
    <Dialog title="Sitenin sertifikası" onClose={onClose}>
      {!check && !error && (
        <p className="flex items-center gap-2 text-sm text-muted-foreground"><Loader2 className="size-4 animate-spin" aria-hidden /> Sertifikaya bakılıyor…</p>
      )}
      {check && (
        <div className="grid gap-3 text-sm">
          {check.valid ? (
            <p>Bu sitenin sertifikası artık doğrulanıyor; onay gerekmez. İndirmeyi sürdürebilirsiniz.</p>
          ) : (
            <>
              <p className="flex items-start gap-2 rounded-md bg-destructive/10 px-3 py-2 text-destructive">
                <ShieldAlert className="mt-0.5 size-4 shrink-0" aria-hidden />
                <span>{check.error ?? "Sertifika doğrulanamadı."}</span>
              </p>
              <div>
                <p className="text-xs font-medium">{check.host} — SHA-256 parmak izi</p>
                <code className="mt-1 block break-all rounded-md bg-muted px-2 py-1.5 text-xs">{grouped(check.sha256)}</code>
              </div>
              <p className="text-xs text-muted-foreground">
                Bu parmak izini sitenin sahibinden veya başka güvenilir bir yoldan doğrulayabiliyorsanız güvenin. Akış yalnızca bu sertifikayı, yalnızca {check.host} için kabul eder;
                sertifika değişirse yeniden sorar. Diğer siteler her zamanki gibi doğrulanır.
              </p>
            </>
          )}
        </div>
      )}
      <div aria-live="polite" className="my-3 min-h-5 text-sm">
        {error && <span role="alert" className="text-destructive">{error}</span>}
      </div>
      <div className="flex gap-2">
        <Button className="ml-auto" variant="ghost" onClick={onClose}>Vazgeç</Button>
        {check && !check.valid && <Button variant="destructive" onClick={trust}>Yalnızca bu sertifikaya güven</Button>}
      </div>
    </Dialog>
  );
}
