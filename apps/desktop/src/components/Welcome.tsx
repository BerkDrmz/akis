import { useEffect, useState, type ReactNode } from "react";
import { CheckCircle2, ClipboardPaste, Film, Gauge, Globe, Layers, Link2, RotateCcw } from "lucide-react";
import { Button } from "@/components/ui/button";
import { engine } from "@/lib/engine";
import { t } from "@/lib/i18n";

function Way({ icon, title, text, children }: { icon: ReactNode; title: string; text: string; children: ReactNode }) {
  return (
    <li className="flex flex-col rounded-[22px] bg-kart p-4.5 text-left shadow-[0_0_0_0.5px_var(--cizgi)]">
      <span className="grid size-9 place-items-center rounded-xl bg-primary/10 text-primary [&_svg]:size-4.5" aria-hidden>
        {icon}
      </span>
      <h3 className="mt-3 text-sm font-semibold">{title}</h3>
      <p className="mt-1 mb-4 text-13 leading-relaxed text-muted-foreground">{text}</p>
      <div className="mt-auto">{children}</div>
    </li>
  );
}

/**
 * Liste boşken görünen karşılama: indirmenin üç yolu ve Akış'ın ne kazandırdığı. Yeni kullanıcı
 * başka hiçbir yere bakmadan ilk indirmesini yapabilmeli.
 */
export function Welcome({ onPaste, onVideo, onBrowser }: { onPaste: () => void; onVideo: () => void; onBrowser: () => void }) {
  const [linked, setLinked] = useState<string[]>([]);
  useEffect(() => {
    const load = () => void engine.browserList().then((l) => setLinked(l.filter((b) => b.installed && b.linked !== null).map((b) => b.name)), () => {});
    load();
    const off = engine.onBrowsersChanged(load);
    return () => void off.then((f) => f());
  }, []);

  const why = [
    [<Gauge key="i" />, t("Daha hızlı", "Faster"), t("Dosyayı parçalara bölüp aynı anda indirir.", "Splits a file and downloads the parts at once.")],
    [<RotateCcw key="i" />, t("Yarıda kalmaz", "Never starts over"), t("İnternet kopsa da kaldığı yerden sürer.", "Continues where it stopped if the connection drops.")],
    [<Layers key="i" />, t("Hepsi bir yerde", "All in one place"), t("Dosyalar, videolar ve müzikler tek listede.", "Files, videos and music in a single list.")],
  ] as const;

  return (
    <div id="download-list" tabIndex={-1} className="min-h-0 flex-1 overflow-y-auto outline-none">
      <div className="mx-auto flex min-h-full max-w-3xl flex-col justify-center px-6 py-8">
        <h2 className="text-26 font-bold tracking-[-0.025em] text-balance">{t("Ne indirmek istiyorsunuz?", "What do you want to download?")}</h2>
        <p className="mt-1 text-sm text-muted-foreground">{t("Üç yolu var; hangisi kolayınıza gelirse.", "There are three ways; pick whichever suits you.")}</p>
        <ul className="mt-5 grid grid-cols-1 gap-3 sm:grid-cols-3">
          <Way icon={<Link2 />} title={t("Bir dosya", "A file")} text={t("Dosyanın bağlantısını kopyalayın, yukarıdaki kutuya yapıştırın, İndir'e basın.", "Copy the file's link, paste it in the box above and press Download.")}>
            <Button size="sm" onClick={onPaste}>
              <ClipboardPaste aria-hidden /> {t("Bağlantıyı yapıştır", "Paste the link")}
            </Button>
          </Way>
          <Way icon={<Film />} title={t("Bir video ya da şarkı", "A video or song")} text={t("YouTube gibi bir sitedeki videonun adresini verin, kaliteyi seçin.", "Give the address of a video on a site like YouTube and pick the quality.")}>
            <Button size="sm" variant="secondary" onClick={onVideo}>
              <Film aria-hidden /> {t("Video indir", "Download video")}
            </Button>
          </Way>
          <Way
            icon={<Globe />}
            title={t("Tarayıcıda gezerken", "While you browse")}
            text={
              linked.length
                ? t("Tarayıcıda bir dosyaya tıklayın, Akış indirir. Videoların yanında İndir düğmesi çıkar.", "Click a file in the browser and Akış downloads it. Videos get a Download button.")
                : t("Tarayıcınızı bir kez bağlayın. Tıkladığınız dosyalar kendiliğinden buraya gelir.", "Connect your browser once. Files you click come here by themselves.")
            }
          >
            {linked.length ? (
              <button type="button" onClick={onBrowser} className="inline-flex h-8 items-center gap-1.5 rounded-md text-13 font-medium text-success outline-none hover:underline focus-visible:ring-2 focus-visible:ring-ring">
                <CheckCircle2 className="size-4" aria-hidden /> {t(`${linked.join(", ")} bağlı`, `${linked.join(", ")} connected`)}
              </button>
            ) : (
              <Button size="sm" variant="secondary" onClick={onBrowser}>
                <Globe aria-hidden /> {t("Tarayıcıyı bağla", "Connect browser")}
              </Button>
            )}
          </Way>
        </ul>
        <h2 className="mt-8 text-13 font-semibold">{t("Neden tarayıcı yerine Akış?", "Why Akış instead of the browser?")}</h2>
        <ul className="mt-3 grid grid-cols-1 gap-x-6 gap-y-3 sm:grid-cols-3">
          {why.map(([icon, title, text]) => (
            <li key={title} className="flex gap-2.5 [&_svg]:mt-0.5 [&_svg]:size-4 [&_svg]:shrink-0 [&_svg]:text-muted-foreground">
              {icon}
              <p className="text-13 leading-relaxed text-muted-foreground">
                <span className="font-medium text-foreground">{title}.</span> {text}
              </p>
            </li>
          ))}
        </ul>
      </div>
    </div>
  );
}
