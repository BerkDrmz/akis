import { useEffect, useId, useState, type ReactNode } from "react";
import { FolderOpen, Globe, Languages } from "lucide-react";
import { AppIcon } from "@/components/AppIcon";
import { Button } from "@/components/ui/button";
import { Dialog } from "@/components/ui/dialog";
import { LanguagePicker } from "@/components/LanguagePicker";
import { BrowserLogo } from "@/components/BrowserLogo";
import { engine, type Language, type SetupInfo } from "@/lib/engine";
import { t } from "@/lib/i18n";

function Section({ icon, title, hint, children }: { icon: ReactNode; title: string; hint?: ReactNode; children?: ReactNode }) {
  return (
    <section className="grid grid-cols-[2rem_1fr] gap-x-3 border-t border-border px-6 py-4">
      <span className="mt-0.5 flex size-8 items-center justify-center rounded-lg bg-muted text-muted-foreground [&_svg]:size-4" aria-hidden>
        {icon}
      </span>
      <div className="grid min-w-0 gap-2">
        <div>
          <h3 className="text-sm font-medium">{title}</h3>
          {hint && <p className="mt-0.5 text-xs text-muted-foreground">{hint}</p>}
        </div>
        {children}
      </div>
    </section>
  );
}

function Check({ checked, disabled, onChange, label, detail }: { checked: boolean; disabled?: boolean; onChange: (v: boolean) => void; label: ReactNode; detail?: ReactNode }) {
  const id = useId();
  return (
    <label htmlFor={id} className={"flex items-start gap-2 text-sm" + (disabled ? " text-muted-foreground" : "")}>
      <input id={id} type="checkbox" className="mt-1" checked={checked} disabled={disabled} onChange={(e) => onChange(e.target.checked)} />
      <span className="min-w-0">
        {label}
        {detail && <span className="block truncate text-xs text-muted-foreground">{detail}</span>}
      </span>
    </label>
  );
}

const toggled = (s: Set<string>, id: string, on: boolean) => {
  const n = new Set(s);
  if (on) n.add(id);
  else n.delete(id);
  return n;
};

/**
 * İlk açılış penceresi (P10, sadeleştirme): Akış ne işe yarar, sonra yalnızca dil, indirme klasörü ve tarayıcı.
 * Video yardımcı araçları burada sorulmaz; video penceresi yt-dlp eksikse önerir.
 * "Başla" seçimleri kaydeder ve seçilen tarayıcılara köprüyü kurar; kapatmak yalnızca görüldü
 * sayar, hiçbir tarayıcıya yazmaz. Tarayıcı seçildiyse ardından kalan adımları gösteren sayfa açılır.
 */
export function SetupDialog({ onClose }: { onClose: (connect?: boolean) => void }) {
  const [info, setInfo] = useState<SetupInfo | null>(null);
  const [browsers, setBrowsers] = useState<Set<string>>(new Set());
  const [dir, setDir] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [saving, setSaving] = useState(false);
  const [language, setLanguage] = useState<Language | null>(null);

  useEffect(() => {
    engine.setupInfo().then((i) => {
      setInfo(i);
      setBrowsers(new Set(i.browsers.filter((b) => b.remind).map((b) => b.id)));
    }, (e) => setError(String(e)));
    engine.getPreferences().then((p) => setLanguage(p.language), () => {});
    engine.defaultDir().then(setDir, () => {});
  }, []);

  // Klasör seçilince hemen kaydedilir ve uygulanır (kategori klasörü olanlar etkilenmez).
  const chooseDir = async () => {
    setError(null);
    try {
      const picked = await engine.pickFolder(dir);
      if (picked) setDir(await engine.setDownloadDir(picked));
    } catch (e) {
      setError(String(e));
    }
  };

  // Seçilince kaydedilir; pencere yeni dille yeniden yüklenir, bu pencere yine açılır.
  const chooseLanguage = async (l: "tr" | "en") => {
    setLanguage(l);
    const p = await engine.getPreferences();
    await engine.setPreferences({ ...p, language: l });
  };

  const dismiss = () => {
    if (saving) return;
    engine.setupFinish(null, null).catch(() => {});
    onClose();
  };
  const start = async () => {
    setSaving(true);
    setError(null);
    try {
      await engine.setupFinish(null, [...browsers]);
      for (const id of browsers) {
        await engine.browserInstall(id).catch(() => {});
      }
      onClose(browsers.size > 0);
    } catch (e) {
      setError(String(e));
      setSaving(false);
    }
  };

  return (
    <Dialog title={t("Akış'a hoş geldiniz", "Welcome to Akış")} onClose={dismiss} className="flex max-h-[calc(100vh-3rem)] max-w-xl flex-col p-0" bare>
      {/* Alçak pencerede içerik kayar, "Başla" hep görünür. */}
      <div className="min-h-0 flex-1 overflow-y-auto">
        <header className="px-6 pt-6 pb-5">
          <AppIcon detailed className="mb-3 size-12" />
          <p className="text-lg font-semibold tracking-tight">{t("Akış'a hoş geldiniz", "Welcome to Akış")}</p>
          <p className="mt-1 text-sm text-muted-foreground">{t("Dosya, video ve müzik indirir; çoğu zaman tarayıcıdan hızlıdır ve internet kopsa da kaldığı yerden sürer. Başlamadan önce üç kısa seçim:", "Downloads files, videos and music. It is usually faster than the browser and continues where it stopped if the connection drops. Three quick choices before you start:")}</p>
        </header>

        <Section icon={<Languages />} title={t("Dil", "Language")} >
          {language !== null && <LanguagePicker value={language} onChange={chooseLanguage} />}
        </Section>

        <Section
          icon={<FolderOpen />}
          title={t("İndirme klasörü", "Download folder")}
          hint={t("İndirilen dosyalar buraya kaydedilir; kendi klasörü olan kategoriler hariç.", "Downloads are saved here, except categories that have their own folder.")}
        >
          <div className="flex min-w-0 items-center gap-2">
            {/* Uzun yol baştan kısaltılır; klasörün adı görünür kalır. */}
            <span className="min-w-0 flex-1 truncate rounded-md border border-border bg-muted/40 px-2.5 py-1.5 text-left font-mono text-xs [direction:rtl]" title={dir ?? ""}>
              <bdi>{dir ?? "…"}</bdi>
            </span>
            <Button size="sm" variant="secondary" onClick={() => void chooseDir()} disabled={dir === null}>
              {t("Değiştir…", "Change…")}
            </Button>
          </div>
        </Section>

        <Section
          icon={<Globe />}
          title={t("Tarayıcınızı bağlayın", "Connect your browser")}
          hint={t("Bağlayınca tarayıcıda tıkladığınız dosyalar Akış'a gelir, videoların yanında İndir düğmesi çıkar. Başla'ya basınca kalan adımları gösteririz.", "Once connected, files you click in the browser come to Akış and videos get a Download button. After you press Start, we show the steps that are left.")}
        >
          {info &&
            (info.browsers.length ? (
              <div className="grid gap-2">
                <div className="flex flex-wrap gap-x-5 gap-y-2">
                  {info.browsers.map((b) => (
                    <Check
                      key={b.id}
                      checked={browsers.has(b.id)}
                      onChange={(v) => setBrowsers((s) => toggled(s, b.id, v))}
                      label={
                        <span className="inline-flex items-center gap-1.5">
                          <BrowserLogo id={b.id} />
                          <span>{b.name}</span>
                        </span>
                      }
                    />
                  ))}
                </div>
              </div>
            ) : (
              <p className="text-xs text-muted-foreground">{t("Bilinen bir tarayıcı bulunamadı.", "No known browser was found.")}</p>
            ))}
          {!!info?.browsers.length && <p className="text-xs text-muted-foreground">
            {t("Şimdi istemezseniz işareti kaldırın; bağlantı yapıştırarak da indirebilirsiniz.", "If you don't want this now, clear the box; you can also download by pasting links.")}
          </p>}
        </Section>

      </div>

      <footer className="flex items-center gap-3 border-t border-border px-6 py-4">
        <p role={error ? "alert" : undefined} className={"flex-1 text-xs " + (error ? "text-destructive" : "text-muted-foreground")}>
          {error ?? t("Genel ayarlardan yeniden açılır.", "You can reopen this from General settings.")}
        </p>
        <Button onClick={start} disabled={saving || !info}>{t("Başla", "Start")}</Button>
      </footer>
    </Dialog>
  );
}
