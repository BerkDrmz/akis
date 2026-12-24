import { useState } from "react";
import { Clock, Download, Loader2 } from "lucide-react";
import { Button } from "@/components/ui/button";
import { field } from "@/components/ui/dialog";
import { Cookies, Disclosure, FolderRow, ProblemCard, problemOf, small, type Problem } from "@/components/video/parts";
import { engine, type GallerySpec, type ToolStatus, type VideoPreferences } from "@/lib/engine";
import { t } from "@/lib/i18n";
import { cn } from "@/lib/utils";

type Props = {
  initialUrl?: string;
  dir: string;
  onDir: (d: string) => void;
  prefs: VideoPreferences;
  savePrefs: (patch: Partial<VideoPreferences>) => void;
  tools: ToolStatus[];
  queueId: number | null;
  /** Listedeki galerinin seçimleri; klasörü değişmez. */
  existing?: GallerySpec;
  onAdded: (text: string, id?: number) => void;
};

/** Resim galerisi (J01–J02): adres → İndir. Galeri ana listede tek satırdır, resimler kendi klasörüne iner. */
export function GalleryTab({ initialUrl, dir, onDir, prefs, savePrefs, tools, queueId, existing, onAdded }: Props) {
  const ready = tools.some((x) => x.kind === "gallery_dl" && x.path);
  const [url, setUrl] = useState(initialUrl ?? "");
  const [max, setMax] = useState(existing?.max_files ? String(existing.max_files) : "");
  const [adding, setAdding] = useState(false);
  const [problem, setProblem] = useState<Problem | null>(null);
  const cap = Math.floor(Number(max));

  async function download(queue: number | null) {
    setAdding(true);
    setProblem(null);
    try {
      const rec = await engine.galleryAdd({ url: url.trim(), dir: dir || null, max_files: cap > 0 ? cap : null, cookie_browser: prefs.cookie_browser, cookie_profile: prefs.cookie_profile }, queue);
      onAdded(queue === null ? t("Galeri indiriliyor", "Downloading the gallery") : t("Galeri sıraya eklendi", "Gallery added to the queue"), rec.id);
    } catch (e) {
      setProblem(problemOf(e));
      setAdding(false);
    }
  }

  const off = !ready || adding || !url.trim();
  return (
    <form
      className="grid gap-4"
      onSubmit={(e) => {
        e.preventDefault();
        if (!off) void download(queueId);
      }}
    >
      <input
        type="url"
        aria-label={t("Galeri adresi", "Gallery address")}
        value={url}
        disabled={!ready}
        onChange={(e) => setUrl(e.target.value)}
        placeholder={t("Albüm, profil ya da gönderi adresi", "Album, profile or post address")}
        spellCheck={false}
        className={cn(field, "w-full")}
      />
      {problem && <ProblemCard p={problem} />}
      <p className="text-xs leading-relaxed text-muted-foreground">
        {t(
          "Imgur, Flickr, Pixiv, DeviantArt, ArtStation, Pinterest, Tumblr, Bluesky ve yüzlerce site. Resimler kendi klasörüne iner; aynı adresi yeniden verirseniz yalnızca yeniler gelir.",
          "Imgur, Flickr, Pixiv, DeviantArt, ArtStation, Pinterest, Tumblr, Bluesky and hundreds more sites. Images go into their own folder; give the same address again to get only the new ones.",
        )}
      </p>
      {!existing && <FolderRow dir={dir} onDir={onDir} />}
      <Disclosure open={!!existing} label={t("Daha fazla seçenek", "More options")} hint={t("resim sınırı, oturum", "image limit, sign-in")}>
        <label className="grid max-w-60 gap-1 text-xs">
          <span className="text-muted-foreground">{t("En fazla kaç resim", "At most how many images")}</span>
          <input type="number" min={1} step={1} value={max} onChange={(e) => setMax(e.target.value)} placeholder={t("Hepsi", "All")} className={small} />
        </label>
        <Cookies prefs={prefs} savePrefs={savePrefs} />
      </Disclosure>
      <div data-dialog-footer className="flex items-center justify-end gap-2 pt-3">
        {queueId === null && !existing && (
          <Button type="button" variant="ghost" disabled={off} onClick={() => void download(1)}><Clock aria-hidden /> {t("Sonra indir", "Download later")}</Button>
        )}
        <Button type="submit" disabled={off}>
          {adding ? <Loader2 className="animate-spin" aria-hidden /> : <Download aria-hidden />}
          {queueId === null ? t("İndir", "Download") : t("Sıraya ekle", "Add to queue")}
        </Button>
      </div>
    </form>
  );
}
