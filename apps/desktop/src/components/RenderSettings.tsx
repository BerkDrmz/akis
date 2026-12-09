import { useEffect, useId, useState } from "react";
import { RotateCcw } from "lucide-react";
import { Button } from "@/components/ui/button";
import { engine } from "@/lib/engine";
import { setRenderInfo, useRenderInfo } from "@/lib/render";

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
      ? "Grafik kartıyla çiziliyor."
      : info.fallback
        ? "Önceki iki açılış arayüz çizilemeden kapandı; Akış saydamlık ve canlandırmaları azalttı. Grafik hızlandırmayı açıp yeniden deneyebilirsiniz."
        : "Saydamlık ve canlandırmalar azaltıldı.";
  else if (info.restart_needed)
    status = info.hardware ? "Yeniden başlatınca grafik kartıyla çizilecek." : "Yeniden başlatınca grafik kartı kullanılmadan çizilecek.";
  else if (info.reason === "no_gpu") status = "Grafik aygıtı bulunamadı; arayüz yazılımsal çiziliyor ve efektler azaltıldı.";
  else if (info.reason === "fallback")
    status = "Önceki iki açılış arayüz çizilemeden kapandı; Akış yazılımsal çizime geçti. Grafik hızlandırmayı açıp yeniden deneyebilirsiniz.";
  else if (info.software) status = "Arayüz grafik kartı kullanılmadan çiziliyor; efektler azaltıldı.";
  else if (probed?.software) status = `Sistem grafik kartı sunmuyor (${probed.name}); efektler azaltıldı.`;
  else if (!info.hardware) status = "Saydamlık ve canlandırmalar azaltıldı.";
  else status = probed ? `Grafik kartıyla çiziliyor (${probed.name}).` : "Grafik kartıyla çiziliyor.";

  return (
    <div className="grid gap-2">
      <h3 className="mt-2 text-xs font-semibold tracking-wide text-muted-foreground uppercase">Çizim</h3>
      <label htmlFor={id} className="flex items-start gap-2 text-sm">
        <input id={id} type="checkbox" className="mt-1" checked={info.hardware} onChange={(e) => toggle(e.target.checked)} />
        <span>
          Grafik hızlandırmayı kullan
          <span className="block text-xs text-muted-foreground">
            {info.can_disable
              ? "Kapatınca arayüz grafik kartı olmadan çizilir, saydamlık ve canlandırmalar azalır. Boş ya da titreyen pencere için."
              : "macOS çizimi kendisi yönetir; kapatınca yalnızca saydamlık ve canlandırmalar azalır."}
          </span>
        </span>
      </label>
      <p role="status" className="text-xs break-words text-muted-foreground">{status}</p>
      {info.restart_needed && (
        <div className="flex">
          <Button size="sm" disabled={restarting} onClick={restart}>
            <RotateCcw aria-hidden />
            {restarting ? "Yeniden başlatılıyor…" : "Yeniden başlat"}
          </Button>
        </div>
      )}
      {error && <p role="alert" className="text-xs text-destructive">{error}</p>}
    </div>
  );
}
