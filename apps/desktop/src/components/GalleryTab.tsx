import { useCallback, useEffect, useState } from "react";
import { Download, FolderOpen, Images, Loader2, Play, Square, Trash2 } from "lucide-react";
import { Button } from "@/components/ui/button";
import { field } from "@/components/ui/dialog";
import { engine, errorText, type GalleryRecord } from "@/lib/engine";
import { t } from "@/lib/i18n";
import { cn } from "@/lib/utils";

/**
 * Resim galerileri sekmesi (J01–J02):
 * Wikimedia Commons, Flickr, DeviantArt, ArtStation, Imgur, Pixiv, Pinterest,
 * Danbooru, Gelbooru, Tumblr, Bluesky ve gallery-dl destekli siteler.
 */
export function GalleryTab({
  initialUrl,
  defaultDir,
  onNotice,
  onError,
}: {
  initialUrl?: string;
  defaultDir: string;
  onNotice: (msg: string) => void;
  onError: (msg: string) => void;
}) {
  const [url, setUrl] = useState(initialUrl ?? "");
  const [dir, setDir] = useState(defaultDir);
  const [maxFiles, setMaxFiles] = useState("");
  const [items, setItems] = useState<GalleryRecord[]>([]);
  const [busy, setBusy] = useState(false);

  const load = useCallback(async () => {
    try {
      setItems(await engine.galleryList());
    } catch (e) {
      onError(errorText(e));
    }
  }, [onError]);

  useEffect(() => {
    void load();
  }, [load]);

  useEffect(() => {
    if (!dir && defaultDir) setDir(defaultDir);
  }, [defaultDir, dir]);

  const run = async (targetUrl: string, targetDir?: string, cap?: number | null) => {
    const u = targetUrl.trim();
    if (!u) return;
    setBusy(true);
    try {
      const out = await engine.galleryStart({
        url: u,
        dir: targetDir || dir || null,
        max_files: cap ?? (maxFiles.trim() ? Math.max(1, Number(maxFiles) || 0) : null),
      });
      await load();
      onNotice(
        out.stopped_early
          ? t(
              `Durduruldu: ${out.newly_downloaded} dosya indirildi ve diskte korundu.`,
              `Stopped: ${out.newly_downloaded} files downloaded and preserved on disk.`,
            )
          : t(
              `${out.newly_downloaded} yeni dosya indirildi (${out.skipped_existing} mevcut atlandı).`,
              `Downloaded ${out.newly_downloaded} new files (${out.skipped_existing} existing skipped).`,
            ),
      );
    } catch (e) {
      onError(errorText(e));
      await load();
    } finally {
      setBusy(false);
    }
  };

  return (
    <div className="grid gap-3">
      <div className="flex gap-2">
        <input
          type="url"
          value={url}
          onChange={(e) => setUrl(e.target.value)}
          placeholder={t(
            "Galeri adresi (Flickr, Imgur, Pixiv, ArtStation, DeviantArt, Wikimedia, Pinterest, Bluesky…)",
            "Gallery URL (Flickr, Imgur, Pixiv, ArtStation, DeviantArt, Wikimedia, Pinterest, Bluesky…)",
          )}
          className={cn(field, "flex-1")}
        />
        <Button onClick={() => void run(url)} disabled={busy || !url.trim()}>
          {busy ? <Loader2 className="mr-1 h-3.5 w-3.5 animate-spin" /> : <Download className="mr-1 h-3.5 w-3.5" />}
          {t("Galeriyi indir", "Download gallery")}
        </Button>
      </div>

      <div className="grid grid-cols-3 gap-2">
        <label className="grid gap-1">
          <span className="text-muted-foreground">{t("En fazla N dosya (J02)", "At most N files (J02)")}</span>
          <input
            type="number"
            min={1}
            value={maxFiles}
            onChange={(e) => setMaxFiles(e.target.value)}
            placeholder={t("Sınırsız", "Unlimited")}
            className={field}
          />
        </label>
        <label className="col-span-2 grid gap-1">
          <span className="text-muted-foreground">{t("Hedef klasör", "Destination folder")}</span>
          <div className="flex gap-1">
            <input value={dir} onChange={(e) => setDir(e.target.value)} className={cn(field, "min-w-0 flex-1")} />
            <Button
              size="sm"
              variant="secondary"
              onClick={async () => {
                const picked = await engine.pickFolder(dir || null);
                if (picked) setDir(picked);
              }}
            >
              <FolderOpen className="h-3.5 w-3.5" />
            </Button>
          </div>
        </label>
      </div>

      <p className="text-[11px] text-muted-foreground">
        {t(
          "Resimler Akış'ın kendi HTTP motoruyla 4'er 4'er indirilir. Sürdür yalnızca yenilerini getirir; durdurunca inenler, listeden kaldırınca klasör diskte kalır.",
          "Images download 4 at a time via Akış's own HTTP engine. Resume only fetches new files; stopping keeps downloaded files and removing keeps the folder on disk.",
        )}
      </p>

      {items.length > 0 ? (
        <div className="grid max-h-56 gap-1.5 overflow-y-auto">
          {items.map((g) => (
            <div key={g.id} className="flex items-center justify-between gap-2 rounded-lg border border-border p-2.5">
              <div className="min-w-0">
                <div className="flex items-center gap-2">
                  <Images className="h-3.5 w-3.5 shrink-0 text-primary" />
                  <span className="truncate font-medium">{g.title}</span>
                  <span className="rounded bg-muted px-1.5 py-0.5 text-[10px]">{g.site}</span>
                  <span className="text-[11px] text-muted-foreground">
                    {g.downloaded_count}
                    {g.total_known > 0 ? ` / ${g.total_known}` : ""}
                  </span>
                </div>
                <p className="truncate text-[11px] text-muted-foreground">{g.dir}</p>
                {g.last_error && <p className="truncate text-[11px] text-destructive">{g.last_error}</p>}
              </div>
              <div className="flex shrink-0 gap-1">
                {g.status === "running" ? (
                  <Button size="sm" variant="destructive" onClick={() => void engine.galleryStop(g.id)}>
                    <Square className="mr-1 h-3 w-3" />
                    {t("Durdur", "Stop")}
                  </Button>
                ) : (
                  <Button
                    size="sm"
                    variant="secondary"
                    disabled={busy}
                    onClick={() => void run(g.url, g.dir, g.max_files)}
                    title={t("Yalnızca yeni resimleri indir", "Download only new images")}
                  >
                    <Play className="mr-1 h-3 w-3" />
                    {t("Sürdür", "Resume")}
                  </Button>
                )}
                <Button
                  size="sm"
                  variant="ghost"
                  onClick={() => void engine.reveal(g.dir)}
                  title={t("Klasörde göster", "Reveal folder")}
                >
                  <FolderOpen className="h-3.5 w-3.5" />
                </Button>
                <Button
                  size="sm"
                  variant="ghost"
                  onClick={async () => {
                    await engine.galleryRemove(g.id);
                    await load();
                    onNotice(t("Galeri listeden kaldırıldı; klasör diskte korundu.", "Gallery removed from list; folder kept on disk."));
                  }}
                  title={t("Listeden kaldır (klasör silinmez)", "Remove from list (keeps folder)")}
                >
                  <Trash2 className="h-3.5 w-3.5" />
                </Button>
              </div>
            </div>
          ))}
        </div>
      ) : (
        <p className="rounded-lg border border-dashed border-border p-4 text-center text-muted-foreground">
          {t("Henüz galeri kaydı yok.", "No galleries yet.")}
        </p>
      )}
    </div>
  );
}
