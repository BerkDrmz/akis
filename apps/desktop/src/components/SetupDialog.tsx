import { useEffect, useId, useState, type ReactNode } from "react";
import { ArrowDownToLine, Clapperboard, Globe, Languages } from "lucide-react";
import { Button } from "@/components/ui/button";
import { Dialog } from "@/components/ui/dialog";
import { engine, type SetupInfo, type SetupTool } from "@/lib/engine";

const mac = navigator.platform.includes("Mac");

const PURPOSE: Record<SetupTool["id"], string> = {
  "yt-dlp": "Video sitelerinden indirme",
  ffmpeg: "Ayrı gelen ses ve görüntüyü birleştirme, dönüştürme",
  "gallery-dl": "Görsel galerilerini indirme",
  js: "Bazı sitelerde yt-dlp'nin ihtiyaç duyduğu",
};

/** Sistem dilinin Türkçe adı ("İngilizce"); Türkçeyse `null`. */
function systemLanguage(): string | null {
  const code = (navigator.language || "tr").split("-")[0].toLowerCase();
  if (code === "tr") return null;
  try {
    const name = new Intl.DisplayNames(["tr"], { type: "language" }).of(code) ?? code;
    return name.charAt(0).toLocaleUpperCase("tr") + name.slice(1);
  } catch {
    return code;
  }
}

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
  const [clip, setClip] = useState<boolean | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [saving, setSaving] = useState(false);
  const other = systemLanguage();

  useEffect(() => {
    engine.setupInfo().then((i) => {
      setInfo(i);
      setTools(new Set(i.tools.filter((t) => t.allowed).map((t) => t.id)));
      setBrowsers(new Set(i.browsers.filter((b) => b.remind).map((b) => b.id)));
    }, (e) => setError(String(e)));
    engine.getPreferences().then((p) => setClip(p.watch_clipboard), () => {});
  }, []);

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
    <Dialog title="Akış'a hoş geldiniz" onClose={dismiss} className="flex max-h-[calc(100vh-3rem)] max-w-xl flex-col p-0" bare>
      {/* Alçak pencerede içerik kayar, "Başla" hep görünür. */}
      <div className="min-h-0 flex-1 overflow-y-auto">
        <header className="px-6 pt-6 pb-5">
          <ArrowDownToLine className="mb-3 size-6 text-primary" aria-hidden />
          <p className="text-lg font-semibold tracking-tight">Akış'a hoş geldiniz</p>
          <p className="mt-1 text-sm text-muted-foreground">Birkaç seçim; hepsi sonradan Genel ayarlardan değişir.</p>
        </header>

        <Section
          icon={<Languages />}
          title="Dil"
          hint={other ? `Sistem diliniz ${other}. Akış şimdilik yalnızca Türkçe; başka diller eklenince burada seçilecek.` : "Sistem dilinizle aynı."}
        >
          <p className="text-sm">Türkçe</p>
        </Section>

        <Section
          icon={<Clapperboard />}
          title="Video yardımcı araçları"
          hint="Video indirme henüz yok; gelince yalnızca izin verdikleriniz kullanılır. Akış bunları şimdi çalıştırmaz ve kendiliğinden indirmez."
        >
          {info ? (
            info.tools.map((t) => (
              <Check
                key={t.id}
                checked={tools.has(t.id)}
                disabled={!t.path && !tools.has(t.id)}
                onChange={(v) => setTools((s) => toggled(s, t.id, v))}
                label={
                  <>
                    <span className="font-medium">{t.name}</span> <span className="text-muted-foreground">· {PURPOSE[t.id]}</span>
                  </>
                }
                detail={t.path ? <span className="font-mono" title={t.path}>{t.path}</span> : "Bu bilgisayarda bulunamadı"}
              />
            ))
          ) : (
            <p className="text-xs text-muted-foreground">Aranıyor…</p>
          )}
        </Section>

        <Section
          icon={<Globe />}
          title="Tarayıcılar"
          hint="Tarayıcı uzantısı henüz hazır değil. Hazır olunca hangilerine kurmayı önerelim?"
        >
          {info &&
            (info.browsers.length ? (
              <div className="flex flex-wrap gap-x-5 gap-y-2">
                {info.browsers.map((b) => (
                  <Check key={b.id} checked={browsers.has(b.id)} onChange={(v) => setBrowsers((s) => toggled(s, b.id, v))} label={b.name} />
                ))}
              </div>
            ) : (
              <p className="text-xs text-muted-foreground">Bilinen bir tarayıcı bulunamadı.</p>
            ))}
          {clip !== null && (
            <div className="mt-1 rounded-lg bg-muted/50 p-3">
              <Check
                checked={clip}
                onChange={setClip}
                label="Şimdilik: panoyu izle"
                detail={<span className="whitespace-normal">Bir dosya bağlantısı kopyalayınca eklemeyi önerir. Pano hiçbir yere gönderilmez.</span>}
              />
              <p className="mt-2 pl-6 text-xs text-muted-foreground">
                Bağlantıyı pencereye sürükleyebilir ya da {mac ? "⌘L" : "Ctrl+L"} ile kutuya yapıştırabilirsiniz.
              </p>
            </div>
          )}
        </Section>

      </div>

      <footer className="flex items-center gap-3 border-t border-border px-6 py-4">
        <p role={error ? "alert" : undefined} className={"flex-1 text-xs " + (error ? "text-destructive" : "text-muted-foreground")}>
          {error ?? "Genel ayarlardan yeniden açılır."}
        </p>
        <Button onClick={start} disabled={saving || !info}>Başla</Button>
      </footer>
    </Dialog>
  );
}
