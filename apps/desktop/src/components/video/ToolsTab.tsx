import { useCallback, useEffect, useState } from "react";
import { Download, Loader2, RefreshCw, RotateCcw } from "lucide-react";
import { Button } from "@/components/ui/button";
import { engine, errorText, type ToolInstall, type ToolKind, type ToolsConfig, type ToolStatus } from "@/lib/engine";
import { t } from "@/lib/i18n";
import { cn } from "@/lib/utils";
import { toolName } from "@/lib/video";
import { Check, Disclosure } from "./parts";
import { percent } from "./useInstalls";

/** "ffmpeg version 9.1-https://… Copyright…" → "9.1". */
const shortVersion = (v: string | null) => v?.match(/\d[\w.]*(?:\.\d+)+/)?.[0] ?? v?.slice(0, 24) ?? null;
const sourceName = (s: string) => (s === "managed" ? t("Akış kurdu", "Installed by Akış") : s === "custom" ? t("Sizin seçtiğiniz", "Chosen by you") : t("Bilgisayarda kurulu", "Found on this computer"));
const ABOUT: { [k in ToolKind]: () => string } = {
  yt_dlp: () => t("Videoyu siteden alır", "Fetches videos from sites"),
  ffmpeg: () => t("Görüntüyle sesi birleştirir, dönüştürür", "Joins and converts picture and sound"),
  ffprobe: () => t("Video dosyalarını denetler", "Inspects video files"),
  gallery_dl: () => t("İsteğe bağlı: yalnızca Resim galerisi için", "Optional: only for Image gallery"),
  js_runtime: () => t("YouTube için gerekli", "Required for YouTube"),
};

/** Yardımcı araçlar: durum, kurma, güncelleme; yol seçme ve geri alma ayrıntılarda. */
export function ToolsTab({ installs, onChanged }: { installs: ToolInstall[]; onChanged: () => void }) {
  const [tools, setTools] = useState<ToolStatus[] | null>(null);
  const [cfg, setCfg] = useState<ToolsConfig | null>(null);
  const [busy, setBusy] = useState<ToolKind | null>(null);
  const [notes, setNotes] = useState<{ [k in ToolKind]?: { text: string; bad?: boolean } }>({});
  const [error, setError] = useState<string | null>(null);

  const refresh = useCallback(async () => {
    setTools(await engine.toolsInspect());
    onChanged();
  }, [onChanged]);
  useEffect(() => {
    engine.toolsConfig().then(setCfg, (e) => setError(errorText(e)));
    engine.toolsInspect().then(setTools, (e) => setError(errorText(e)));
  }, []);

  // Biten her araç listede hemen görünsün; kurulum başka yerden başlatılmış olsa da.
  const running = installs.map((x) => x.kind).join();
  useEffect(() => {
    engine.toolsInspect().then(setTools, () => {});
  }, [running]);
  const working = busy !== null || installs.length > 0;

  async function update(kinds: ToolKind[]) {
    for (const k of kinds) {
      setBusy(k);
      setNotes((n) => ({ ...n, [k]: undefined }));
      try {
        const u = await engine.toolsUpdate(k);
        setNotes((n) => ({ ...n, [k]: { text: u.outcome === "up_to_date" ? t("Güncel", "Up to date") : u.outcome === "installed" ? t("Kuruldu", "Installed") : t("Güncellendi", "Updated") } }));
      } catch (e) {
        setNotes((n) => ({ ...n, [k]: { text: errorText(e), bad: true } }));
      }
    }
    setBusy(null);
    await refresh();
  }
  const save = async (next: ToolsConfig) => {
    try {
      setCfg(await engine.setToolsConfig(next));
      await refresh();
    } catch (e) {
      setError(errorText(e));
    }
  };

  if (!tools) return <p role="status" className="flex items-center gap-1.5 text-xs text-muted-foreground"><Loader2 className="size-3.5 animate-spin" aria-hidden /> {t("Araçlar denetleniyor…", "Checking tools…")}</p>;
  const all = tools.filter((x) => x.updatable && (x.source === "managed" || !x.path)).map((x) => x.kind);
  return (
    <div className="grid gap-4">
      <div className="flex items-center gap-3">
        <p className="min-w-0 flex-1 text-xs leading-relaxed text-muted-foreground">{t("Bir site çalışmayı bıraktıysa önce araçları güncelleyin.", "If a site stops working, update the tools first.")}</p>
        {all.length > 0 && (
          <Button disabled={working} onClick={() => void update(all)}>
            {working ? <Loader2 className="animate-spin" aria-hidden /> : <RefreshCw aria-hidden />} {tools.some((x) => x.updatable && !x.path) ? t("Eksikleri kur ve güncelle", "Install and update all") : t("Hepsini güncelle", "Update all")}
          </Button>
        )}
      </div>
      {error && <p role="alert" className="text-xs text-destructive">{error}</p>}
      <ul className="divide-y divide-border rounded-xl ring-1 ring-border ring-inset">
        {tools.map((x) => {
          const live = installs.find((i) => i.kind === x.kind);
          const pct = percent(live);
          const note = live ? { text: pct === null ? t("Kuruluyor…", "Installing…") : t(`İniyor %${pct}`, `Downloading ${pct}%`), bad: false } : notes[x.kind];
          return (
            <li key={x.kind} className="flex items-center gap-3 px-3.5 py-2.5 text-xs">
              <span className={cn("size-2 shrink-0 rounded-full", x.path ? "bg-success" : "bg-muted-foreground/40")} aria-hidden />
              <div className="min-w-0 flex-1">
                <p className="flex items-baseline gap-2">
                  <span className="text-13 font-medium">{toolName(x)}</span>
                  <span className="text-muted-foreground tabular-nums">{x.path ? shortVersion(x.version) : t("Kurulu değil", "Not installed")}</span>
                </p>
                <p className={cn("truncate text-muted-foreground", note?.bad && "whitespace-normal text-destructive", live && "tabular-nums")} title={x.path ?? undefined}>
                  {note?.text ?? (x.path ? `${ABOUT[x.kind]()} · ${sourceName(x.source)}` : ABOUT[x.kind]())}
                  {!note && !x.path && !x.updatable && x.hint && <>{t(" · Kurmak için: ", " · To install: ")}<code className="font-mono select-text">{x.hint}</code></>}
                </p>
              </div>
              {x.can_rollback && (
                <Button size="sm" variant="ghost" disabled={x.in_use || working} title={t("Önceki sürüme dön", "Go back to the previous version")} aria-label={t(`${toolName(x)}: önceki sürüme dön`, `${toolName(x)}: go back to the previous version`)} onClick={() => void engine.toolsRollback(x.kind).then(refresh, (e) => setError(errorText(e)))}>
                  <RotateCcw aria-hidden />
                </Button>
              )}
              {x.updatable && (x.source === "managed" || !x.path) ? (
                <Button size="sm" variant="secondary" disabled={x.in_use || working} onClick={() => void update([x.kind])}>
                  {live || busy === x.kind ? <Loader2 className="animate-spin" aria-hidden /> : x.path ? <RefreshCw aria-hidden /> : <Download aria-hidden />} {x.path ? t("Güncelle", "Update") : t("Kur", "Install")}
                </Button>
              ) : null}
            </li>
          );
        })}
      </ul>
      {cfg && (
        <>
          <div className="grid gap-2">
            <Check checked={cfg.auto_update} onChange={(v) => void save({ ...cfg, auto_update: v })}>{t("Akış'ın kurduğu araçları günde bir kez kendiliğinden güncelle", "Update tools installed by Akış automatically, once a day")}</Check>
            <Check checked={cfg.skip_update_on_metered} onChange={(v) => void save({ ...cfg, skip_update_on_metered: v })}>{t("Sınırlı internet bağlantısında güncelleme yapma", "Don't update on a metered connection")}</Check>
          </div>
          <Disclosure label={t("Gelişmiş", "Advanced")} hint={t("kendi kopyanızı kullanın", "use your own copies")}>
            <ul className="grid gap-1.5">
              {tools.map((x) => (
                <li key={x.kind} className="flex items-center gap-2 text-xs">
                  <span className="w-28 shrink-0">{toolName(x)}</span>
                  <span className="min-w-0 flex-1 truncate text-muted-foreground" title={x.path ?? undefined}>{x.path ?? "—"}</span>
                  <Button
                    size="sm"
                    variant="ghost"
                    className="h-7"
                    onClick={async () => {
                      const p = await engine.toolsPickBinary(x.kind);
                      if (p) await save({ ...cfg, custom_paths: { ...cfg.custom_paths, [x.kind]: p } });
                    }}
                  >
                    {t("Yol seç…", "Pick path…")}
                  </Button>
                  {x.source === "custom" && (
                    <Button
                      size="sm"
                      variant="ghost"
                      className="h-7"
                      onClick={() => {
                        const rest = { ...cfg.custom_paths };
                        delete rest[x.kind];
                        void save({ ...cfg, custom_paths: rest });
                      }}
                    >
                      {t("Sıfırla", "Reset")}
                    </Button>
                  )}
                </li>
              ))}
              <li className="flex items-center gap-2 text-xs">
                <span className="w-28 shrink-0">{t("yt-dlp ayar dosyası", "yt-dlp config")}</span>
                <span className="min-w-0 flex-1 truncate text-muted-foreground">{cfg.yt_dlp_config_path ?? "—"}</span>
                <Button
                  size="sm"
                  variant="ghost"
                  className="h-7"
                  onClick={async () => {
                    const p = await engine.toolsPickYtdlpConfig();
                    if (p) await save({ ...cfg, yt_dlp_config_path: p });
                  }}
                >
                  {t("Dosya seç…", "Pick file…")}
                </Button>
                {cfg.yt_dlp_config_path && <Button size="sm" variant="ghost" className="h-7" onClick={() => void save({ ...cfg, yt_dlp_config_path: null })}>{t("Sıfırla", "Reset")}</Button>}
              </li>
            </ul>
          </Disclosure>
        </>
      )}
    </div>
  );
}
