import { useEffect, useId, useState } from "react";
import { RotateCcw } from "lucide-react";
import { Button } from "@/components/ui/button";
import { engine } from "@/lib/engine";
import { setRenderInfo, useRenderInfo } from "@/lib/render";
import { t } from "@/lib/i18n";

/** Genel penceresindeki "Çizim" bölümü (P08): grafik hızlandırma ve bu açılışın durumu. */
export function RenderSection() {
  const [info, probed] = useRenderInfo();
  const [error, setError] = useState<string | null>(null);
  const [restarting, setRestarting] = useState(false);
  const id = useId();

  useEffect(() => {
    if (!info) engine.renderInfo().then(setRenderInfo).catch(() => {});
  }, [info]);
  if (!info) return null;

  const toggle = (on: boolean) => {
    setError(null);
    engine.setHardwareAcceleration(on).then(setRenderInfo).catch((e) => setError(String(e)));
  };
  const restart = () => {
    setRestarting(true);
    engine.restartForRender().catch((e) => (setRestarting(false), setError(String(e))));
  };

  let status: string;
  if (!info.can_disable)
    status = info.hardware
      ? t("Grafik kartıyla çiziliyor.", "Rendering with the graphics card.")
      : info.fallback
        ? t("Önceki iki açılış arayüz çizilemeden kapandı; Akış saydamlık ve canlandırmaları azalttı. Grafik hızlandırmayı açıp yeniden deneyebilirsiniz.", "The previous two launches quit before the interface could be drawn; Akış reduced transparency and animations. You can turn on graphics acceleration and try again.")
        : t("Saydamlık ve canlandırmalar azaltıldı.", "Transparency and animations have been reduced.");
  else if (info.restart_needed)
    status = info.hardware ? t("Yeniden başlatınca grafik kartıyla çizilecek.", "After restarting, it will render with the graphics card.") : t("Yeniden başlatınca grafik kartı kullanılmadan çizilecek.", "After restarting, it will render without the graphics card.");
  else if (info.reason === "no_gpu") status = t("Grafik aygıtı bulunamadı; arayüz yazılımsal çiziliyor ve efektler azaltıldı.", "No graphics device found; the interface is rendered in software and effects are reduced.");
  else if (info.reason === "fallback")
    status = t("Önceki iki açılış arayüz çizilemeden kapandı; Akış yazılımsal çizime geçti. Grafik hızlandırmayı açıp yeniden deneyebilirsiniz.", "The previous two launches quit before the interface could be drawn; Akış switched to software rendering. You can turn on graphics acceleration and try again.");
  else if (info.software) status = t("Arayüz grafik kartı kullanılmadan çiziliyor; efektler azaltıldı.", "The interface is rendered without the graphics card; effects are reduced.");
  else if (probed?.software) status = t(`Sistem grafik kartı sunmuyor (${probed.name}); efektler azaltıldı.`, `The system does not provide a graphics card (${probed.name}); effects are reduced.`);
  else if (!info.hardware) status = t("Saydamlık ve canlandırmalar azaltıldı.", "Transparency and animations have been reduced.");
  else status = probed ? t(`Grafik kartıyla çiziliyor (${probed.name}).`, `Rendering with the graphics card (${probed.name}).`) : t("Grafik kartıyla çiziliyor.", "Rendering with the graphics card.");

  return (
    <div className="grid gap-2">
      <h3 className="mt-2 text-xs font-semibold tracking-wide text-muted-foreground uppercase">{t("Çizim", "Rendering")}</h3>
      <label htmlFor={id} className="flex items-start gap-2 text-sm">
        <input id={id} type="checkbox" className="mt-1" checked={info.hardware} onChange={(e) => toggle(e.target.checked)} />
        <span>
          {t("Grafik hızlandırmayı kullan", "Use graphics acceleration")}
          <span className="block text-xs text-muted-foreground">
            {info.can_disable
              ? t("Kapatınca arayüz grafik kartı olmadan çizilir, saydamlık ve canlandırmalar azalır. Boş ya da titreyen pencere için.", "When off, the interface is drawn without the graphics card, and transparency and animations are reduced. For a blank or flickering window.")
              : t("macOS çizimi kendisi yönetir; kapatınca yalnızca saydamlık ve canlandırmalar azalır.", "macOS manages rendering itself; turning this off only reduces transparency and animations.")}
          </span>
        </span>
      </label>
      <p role="status" className="text-xs break-words text-muted-foreground">{status}</p>
      {info.restart_needed && (
        <div className="flex">
          <Button size="sm" disabled={restarting} onClick={restart}>
            <RotateCcw aria-hidden />
            {restarting ? t("Yeniden başlatılıyor…", "Restarting…") : t("Yeniden başlat", "Restart")}
          </Button>
        </div>
      )}
      {error && <p role="alert" className="text-xs text-destructive">{error}</p>}
    </div>
  );
}
