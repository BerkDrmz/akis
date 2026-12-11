import { useEffect, useId, useState, type ReactNode } from "react";
import { ArrowDownToLine, Clapperboard, Globe, Languages } from "lucide-react";
import { Button } from "@/components/ui/button";
import { Dialog } from "@/components/ui/dialog";
import { LanguagePicker } from "@/components/LanguagePicker";
import { BrowserLogo } from "@/components/BrowserLogo";
import { engine, type Language, type SetupInfo, type SetupTool } from "@/lib/engine";
import { t } from "@/lib/i18n";

const mac = navigator.platform.includes("Mac");

const PURPOSE: Record<SetupTool["id"], string> = {
  "yt-dlp": t("Video sitelerinden indirme", "Downloading from video sites"),
  ffmpeg: t("Ayrı gelen ses ve görüntüyü birleştirme, dönüştürme", "Merging separate audio and video, converting"),
  "gallery-dl": t("Görsel galerilerini indirme", "Downloading image galleries"),
  js: t("Bazı sitelerde yt-dlp'nin ihtiyaç duyduğu", "Needed by yt-dlp on some sites"),
};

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
 * İlk açılış penceresi (P10): dil, video yardımcı araçları (her biri ayrı izinle), tarayıcılar.
 * "Başla" seçimleri kaydeder; kapatmak yalnızca görüldü sayar, hiçbir izin vermez.
 */
export function SetupDialog({ onClose }: { onClose: () => void }) {
  const [info, setInfo] = useState<SetupInfo | null>(null);
  const [tools, setTools] = useState<Set<string>>(new Set());
  const [browsers, setBrowsers] = useState<Set<string>>(new Set());
  const [installNow, setInstallNow] = useState(false);
  const [clip, setClip] = useState<boolean | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [saving, setSaving] = useState(false);
  const [language, setLanguage] = useState<Language | null>(null);

  useEffect(() => {
    engine.setupInfo().then((i) => {
      setInfo(i);
      setTools(new Set(i.tools.filter((x) => x.allowed).map((x) => x.id)));
      setBrowsers(new Set(i.browsers.filter((b) => b.remind).map((b) => b.id)));
    }, (e) => setError(String(e)));
    engine.getPreferences().then((p) => {
      setClip(p.watch_clipboard);
      setLanguage(p.language);
    }, () => {});
  }, []);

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
      await engine.setupFinish([...tools], [...browsers]);
      if (installNow && browsers.size > 0) {
        for (const id of browsers) {
          await engine.browserInstall(id).catch(() => {});
        }
      }
      if (clip !== null) {
        const p = await engine.getPreferences();
        if (p.watch_clipboard !== clip) await engine.setPreferences({ ...p, watch_clipboard: clip });
      }
      onClose();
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
          <ArrowDownToLine className="mb-3 size-6 text-primary" aria-hidden />
          <p className="text-lg font-semibold tracking-tight">{t("Akış'a hoş geldiniz", "Welcome to Akış")}</p>
          <p className="mt-1 text-sm text-muted-foreground">{t("Birkaç seçim; hepsi sonradan Genel ayarlardan değişir.", "A few choices; you can change all of them later in General settings.")}</p>
        </header>

        <Section icon={<Languages />} title={t("Dil", "Language")} hint={t("Sonradan Genel ayarlardan da değişir.", "You can change this later in General settings.")}>
          {language !== null && <LanguagePicker value={language} onChange={chooseLanguage} />}
        </Section>

        <Section
          icon={<Clapperboard />}
          title={t("Video yardımcı araçları", "Video helper tools")}
          hint={t("Video, ses ve galeri indirmelerinde yalnızca izin verdikleriniz kullanılır. Akış bunları siz istemeden çalıştırmaz veya indirmez; eksikleri sonradan Video → Yardımcı Araçlar sekmesinden yönetebilirsiniz.", "Only the tools you allow are used for video, audio and gallery downloads. Akış never runs or downloads them without permission; you can manage missing ones anytime in Video → Helper Tools.")}
        >
          {info ? (
            info.tools.map((tool) => (
              <Check
                key={tool.id}
                checked={tools.has(tool.id)}
                disabled={!tool.path && !tools.has(tool.id)}
                onChange={(v) => setTools((s) => toggled(s, tool.id, v))}
                label={
                  <>
                    <span className="font-medium">{tool.name}</span> <span className="text-muted-foreground">· {PURPOSE[tool.id]}</span>
                  </>
                }
                detail={tool.path ? <span className="font-mono" title={tool.path}>{tool.path}</span> : t("Bu bilgisayarda bulunamadı", "Not found on this computer")}
              />
            ))
          ) : (
            <p className="text-xs text-muted-foreground">{t("Aranıyor…", "Searching…")}</p>
          )}
        </Section>

        <Section
          icon={<Globe />}
          title={t("Tarayıcılar", "Browsers")}
          hint={t("Akış tarayıcı uzantısını kullanmak istediğiniz tarayıcıları seçin. Hiçbir tarayıcıya sizin onayınız olmadan yazılmaz.", "Select the browsers you want to integrate with the Akış extension. Nothing is written to any browser without your consent.")}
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
                {browsers.size > 0 && (
                  <Check
                    checked={installNow}
                    onChange={setInstallNow}
                    label={t("Seçili tarayıcılara yerel köprü bildirimini hemen kur", "Install native host manifests for selected browsers now")}
                    detail={t("İsterseniz sonradan Ayarlar → Tarayıcı entegrasyonu ekranından tek tıkla kurup kaldırabilirsiniz.", "You can also install or uninstall anytime from Settings → Browser integration.")}
                  />
                )}
              </div>
            ) : (
              <p className="text-xs text-muted-foreground">{t("Bilinen bir tarayıcı bulunamadı.", "No known browser was found.")}</p>
            ))}
          {clip !== null && (
            <div className="mt-1 rounded-lg bg-muted/50 p-3">
              <Check
                checked={clip}
                onChange={setClip}
                label={t("Şimdilik: panoyu izle", "For now: watch the clipboard")}
                detail={<span className="whitespace-normal">{t("Bir dosya bağlantısı kopyalayınca eklemeyi önerir. Pano hiçbir yere gönderilmez.", "Suggests adding a file link when you copy one. The clipboard is never sent anywhere.")}</span>}
              />
              <p className="mt-2 pl-6 text-xs text-muted-foreground">
                {t("Bağlantıyı pencereye sürükleyebilir ya da ", "You can drag a link into the window or paste it into the box with ")}{mac ? "⌘L" : "Ctrl+L"}{t(" ile kutuya yapıştırabilirsiniz.", ".")}
              </p>
            </div>
          )}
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
