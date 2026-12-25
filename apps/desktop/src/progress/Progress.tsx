import { progressBatch } from "@/lib/progress";
import { useCallback, useEffect, useId, useState } from "react";
import { CheckCircle2, ChevronDown, ChevronUp, EyeOff, Pause, Play, RefreshCw, RotateCcw, Save, ShieldAlert, X } from "lucide-react";
import { FileGlyph } from "@/components/add/parts";
import { SegmentMap } from "@/components/SegmentMap";
import { ServerPlace } from "@/components/ServerPlace";
import { Button } from "@/components/ui/button";
import {
  engine,
  errorText,
  type AfterDownload,
  type LiveDetail,
  type ProgressSettings,
  type Record as DownloadRecord,
} from "@/lib/engine";
import { explanationOf, loadExplanations, useExplanations } from "@/lib/explain";
import { throttleApi, type QuotaStatus, type ThrottleConfig } from "@/lib/engineExtra";
import { plural, t } from "@/lib/i18n";
import { cn, formatBytes, formatEta, formatSpeed, mbpsInput, parseMbps } from "@/lib/utils";
import { busyText, itemsText, canKeep, canPause, canResume, displayName, hostOf, isQuotaWait, toItem } from "@/lib/view";

function protocolLabel(proto: string): string {
  switch (proto.toLowerCase()) {
    case "h3":
      return "HTTP/3";
    case "h2":
      return "HTTP/2";
    case "h1":
      return "HTTP/1.1";
    case "ftps":
      return "FTPS";
    case "ftpes":
      return "FTPES";
    case "ftp":
      return "FTP";
    default:
      return proto.toUpperCase();
  }
}

/** Hız ya da "—" (inmiyorsa). */
const speedText = (bps: number) => (bps > 0 ? formatSpeed(bps) : "—");

const mac = navigator.platform.includes("Mac");

const AFTER_OPTIONS: { value: AfterDownload; label: string; countdown?: boolean }[] = [
  { value: "nothing", label: t("Hiçbir şey yapma", "Do nothing") },
  { value: "open_file", label: t("Dosyayı aç", "Open file") },
  { value: "reveal_folder", label: t("Klasörde göster", mac ? "Show in Finder" : "Show in folder") },
  { value: "quit", label: t("Akış'tan çık", "Quit Akış"), countdown: true },
  { value: "sleep", label: t("Bilgisayarı uyut", "Put computer to sleep"), countdown: true },
  { value: "hibernate", label: t("Hazırda beklet", "Hibernate"), countdown: true },
  { value: "shutdown", label: t("Bilgisayarı kapat", "Shut down computer"), countdown: true },
];

type TabId = "connections" | "limit" | "after";

/**
 * İlerleme penceresi (C01, C04): indirme durumu, devam edilebilirlik, sunucu konumu (C03),
 * canlı bağlantı haritası çubuğu, Duraklat / Sürdür, İptal ve tepsiye gizleme. Bağlantı tablosu,
 * HTTP sürümü, sunucu, Hız sınırı / Bitince sekmeleri ve simge durumunda başlatma katlanan
 * "Ayrıntılar" bölümündedir (sadeleştirme: varsayılan kapalı).
 */
export function Progress() {
  const id = Number(new URLSearchParams(window.location.search).get("id"));
  const [record, setRecord] = useState<DownloadRecord | null>(null);
  const [detail, setDetail] = useState<LiveDetail | null>(null);
  const [bps, setBps] = useState(0);
  const [connsCount, setConnsCount] = useState(0);
  const [settings, setSettings] = useState<ProgressSettings>({ show_on_start: true, start_minimized: false, show_details: false });
  const [after, setAfter] = useState<AfterDownload>("nothing");
  const [hibernate, setHibernate] = useState(false);
  const [tab, setTab] = useState<TabId>("connections");
  const [throttle, setThrottle] = useState<ThrottleConfig | null>(null);
  const [quota, setQuota] = useState<QuotaStatus | null>(null);
  const [limitMb, setLimitMb] = useState("");
  const [confirmCancel, setConfirmCancel] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const minId = useId();
  const afterId = useId();
  useExplanations();

  const load = useCallback(() => {
    if (!Number.isFinite(id) || id <= 0) return;
    engine
      .progressSnapshot(id)
      .then((snap) => {
        setRecord(snap.record);
        setDetail(snap.detail);
        setBps(snap.bps);
        setConnsCount(snap.connections);
        setSettings(snap.settings);
        setAfter(snap.after);
      })
      .catch((e) => setError(errorText(e)));
  }, [id]);

  useEffect(() => {
    void loadExplanations();
    engine.canHibernate().then(setHibernate).catch(() => {});
    throttleApi.get().then((cfg) => {
      setThrottle(cfg);
      const cur = cfg.per_download_bps[String(id)] ?? 0;
      setLimitMb(mbpsInput(cur));
    }).catch(() => {});
    throttleApi.quota().then(setQuota).catch(() => {});
    load();
    const progress = progressBatch((batch) => {
      const e = batch.get(id);
      if (!e) return;
      setRecord((r) =>
        // Durum değiştikten sonra gelen gecikmiş ilerleme sonucu geri almasın.
        r?.status === "running" ? { ...r, downloaded: e.downloaded, size: e.total ?? r.size, name: e.name ?? r.name } : r,
      );
      setBps(e.bps);
      setConnsCount(e.connections);
      if (e.detail !== undefined) setDetail(e.detail);
    });
    const off = engine.onEvent((e) => {
      if (e.kind === "progress" && e.id === id) {
        progress.push(e);
      } else if (e.kind === "updated" && e.record.id === id) {
        setRecord(e.record);
        if (e.record.status !== "running") {
          progress.drop(id);
          setBps(0);
          setConnsCount(0);
          if (e.record.status !== "done") {
            // Yarım dosyanın kayıtlı segment haritasını koru / yenile.
            engine
              .progressSnapshot(id)
              .then((snap) => setDetail(snap.detail))
              .catch(() => {});
          }
        }
      } else if (e.kind === "removed" && e.id === id) {
        void engine.progressClose(id);
      } else if (e.kind === "resync") {
        load();
      }
    });
    const onKey = (ev: KeyboardEvent) => {
      if (ev.key === "Escape") {
        if (confirmCancel) setConfirmCancel(false);
        else void engine.progressClose(id);
      } else if (ev.key === "Tab" && ev.ctrlKey) {
        ev.preventDefault();
        setTab((cur) => (cur === "connections" ? "after" : "connections"));
      }
    };
    window.addEventListener("keydown", onKey);
    return () => {
      progress.stop();
      off.then((f) => f());
      window.removeEventListener("keydown", onKey);
    };
  }, [id, load, confirmCancel]);

  const act = (p: Promise<unknown>) => {
    setError(null);
    p.catch((e) => setError(errorText(e)));
  };

  if (!record) {
    return (
      <div className="flex h-screen items-center justify-center bg-background p-4 text-xs text-muted-foreground">
        {error ?? t("Yükleniyor…", "Loading…")}
      </div>
    );
  }

  const item = toItem(
    { ...record },
    { ...record, bps, live: connsCount },
  );
  const running = record.status === "running";
  const failed = record.status === "failed";
  const total = record.size;
  const pct = total && total > 0 ? Math.min(100, (record.downloaded / total) * 100) : null;
  const eta = running && total && bps > 0 ? formatEta((total - record.downloaded) / bps) : "—";
  const expl = explanationOf(record.error_code);
  // Açıklayıcının ilk önerisi "baştan indir"se (ör. dosya sunucuda değişmiş) yeniden denemek aynı
  // hataya düşer; ana penceredeki hata kartıyla aynı eylem sunulur.
  const restartFirst = failed && expl?.fixes[0]?.kind === "restart";
  const conns = detail?.conns ?? [];

  const statusPill = (() => {
    switch (record.status) {
      case "running":
        return { text: busyText(detail?.stage) ?? t("İniyor", "Downloading"), cls: "bg-primary/12 text-primary" };
      case "paused":
        return { text: t("Duraklatıldı", "Paused"), cls: "bg-muted text-muted-foreground" };
      case "queued":
        return { text: t("Sırada", "Queued"), cls: "bg-muted text-muted-foreground" };
      case "failed":
        return { text: t("Başarısız", "Failed"), cls: "bg-destructive/12 text-destructive" };
      case "done":
        return { text: t("Tamamlandı", "Completed"), cls: "bg-success/15 text-success" };
    }
  })();

  const toggleStartMinimized = (start_minimized: boolean) => {
    const next = { ...settings, start_minimized };
    setSettings(next);
    engine.setProgressSettings(next).then(setSettings, () => setSettings(settings));
  };

  const details = settings.show_details;
  const toggleDetails = () => {
    const show = !details;
    setSettings((s) => ({ ...s, show_details: show }));
    engine.progressSetDetails(id, show).then(setSettings, () => setSettings(settings));
  };

  const detailsToggle = (
    <button
      type="button"
      onClick={toggleDetails}
      aria-expanded={details}
      className="inline-flex shrink-0 items-center gap-1 rounded-md px-2 py-1 text-11 text-muted-foreground outline-none transition-colors hover:bg-muted hover:text-foreground focus-visible:ring-2 focus-visible:ring-ring"
    >
      {details ? <ChevronUp className="size-3.5" aria-hidden /> : <ChevronDown className="size-3.5" aria-hidden />}
      {t("Ayrıntılar", "Details")}
    </button>
  );

  const changeAfter = (action: AfterDownload) => {
    setAfter(action);
    engine.progressSetAfter(id, action).then(setAfter, (e) => setError(errorText(e)));
  };

  const cancelDownload = async () => {
    setError(null);
    try {
      await engine.remove(id, true);
      await engine.progressClose(id);
    } catch (e) {
      setError(errorText(e));
      setConfirmCancel(false);
    }
  };

  // Yalnızca pencere açılışı ve durum değişiminde duyur (saniyede birkaç kez yüzde spam'i yapmasın).
  const srProgress = `${displayName(record)}: ${statusPill.text}`;

  return (
    <main aria-label={t("İndirme ilerlemesi", "Download progress")} className="flex h-screen flex-col overflow-hidden bg-background text-foreground select-none">
      <span className="sr-only" role="status" aria-live="polite" aria-atomic="true">
        {srProgress}
      </span>
      {/* Üst başlık: dosya adı, site, durum, protokol, devam edilebilirlik */}
      <header className="flex items-start gap-3 border-b border-border px-4 py-3">
        <FileGlyph category={record.category ?? "general"} className="mt-0.5 size-9 shrink-0 rounded-lg" />
        <div className="min-w-0 flex-1">
          <div className="flex items-center gap-2">
            <h1 className="min-w-0 flex-1 truncate text-sm font-semibold tracking-tight" title={displayName(record)}>
              {displayName(record)}
            </h1>
            <span className={cn("shrink-0 rounded-full px-2 py-0.5 text-11 font-medium", statusPill.cls)}>
              {statusPill.text}
            </span>
          </div>
          <div className="mt-1 flex flex-wrap items-center gap-x-2.5 gap-y-1 text-11 text-muted-foreground">
            <span className="truncate font-mono" title={record.url}>
              {hostOf(record.url)}
            </span>
            {details && detail?.protocol && (
              <span className="rounded bg-muted px-1.5 py-0.5 font-mono text-10h text-foreground/80">
                {protocolLabel(detail.protocol)}
              </span>
            )}
            {detail !== null && (details || !detail.resumable) && (
              <span
                className={cn(
                  "inline-flex items-center gap-1",
                  detail.resumable ? "text-success" : "text-amber-600 dark:text-amber-400",
                )}
              >
                {detail.resumable ? (
                  <>
                    <CheckCircle2 className="size-3" aria-hidden />
                    {t("Devam edebilir", "Resumable")}
                  </>
                ) : (
                  <>
                    <ShieldAlert className="size-3" aria-hidden />
                    {t("Devam edemez", "Not resumable")}
                  </>
                )}
              </span>
            )}
          </div>
        </div>
      </header>

      {/* Özet ölçütler + Sunucu konumu (C03) */}
      <section className={cn("grid grid-cols-3 gap-2 border-b border-border bg-muted/20 px-4 py-2.5", details && "grid-cols-2 sm:grid-cols-4")}>
        <div className="min-w-0">
          <p className="text-10h tracking-wide text-muted-foreground uppercase">{t("İnen", "Downloaded")}</p>
          <p className="truncate text-xs font-medium tabular-nums">
            {formatBytes(record.downloaded)}
            {total ? ` / ${formatBytes(total)}` : ""}
          </p>
          {pct !== null && (
            <p className="text-11 text-muted-foreground tabular-nums">
              {t(`%${pct.toFixed(1).replace(".", ",")}`, `${pct.toFixed(1)}%`)}
            </p>
          )}
        </div>
        <div className="min-w-0">
          <p className="text-10h tracking-wide text-muted-foreground uppercase">{t("Hız", "Speed")}</p>
          <p className="truncate text-xs font-medium tabular-nums">{speedText(bps)}</p>
          <p className="text-11 text-muted-foreground tabular-nums">
            {!details ? null : running
              ? itemsText(detail?.items) ?? plural(connsCount, `${connsCount} bağlantı`, `${connsCount} connection`, `${connsCount} connections`)
              : "—"}
          </p>
        </div>
        <div className="min-w-0">
          <p className="text-10h tracking-wide text-muted-foreground uppercase">{t("Kalan süre", "Time left")}</p>
          <p className="truncate text-xs font-medium tabular-nums">{eta}</p>
          <p className="truncate text-11 text-muted-foreground" title={record.dir}>
            {record.dir.split(/[\\/]/).filter(Boolean).pop() ?? record.dir}
          </p>
        </div>
        {details && (
          <div className="min-w-0">
            <p className="text-10h tracking-wide text-muted-foreground uppercase">{t("Sunucu", "Server")}</p>
            <div className="mt-0.5 text-xs">
              <ServerPlace id={record.id} url={record.url} />
            </div>
          </div>
        )}
      </section>

      {/* Canlı bağlantı haritası çubuğu + Bağlantı tablosu */}
      <main className="flex min-h-0 flex-1 flex-col gap-3 overflow-hidden px-4 py-3">
        <SegmentMap
          downloaded={record.downloaded}
          total={total}
          detail={detail}
          running={running}
          failed={failed}
        />

        {failed && (expl || record.error) && (
          <div role="alert" className="rounded-md border border-destructive/30 bg-destructive/5 px-3 py-2 text-xs">
            <p className="font-medium text-destructive">{expl?.title ?? t("İndirme başarısız", "Download failed")}</p>
            <p className="mt-0.5 text-muted-foreground">{expl?.why ?? record.error}</p>
          </div>
        )}

        {error && (
          <p role="alert" className="text-xs text-destructive">
            {error}
          </p>
        )}

        {/* Sekme çubuğu ve katlanan "Ayrıntılar" (C04; sadeleştirme: varsayılan kapalı) */}
        {details && (
        <div className="flex items-center justify-between gap-2">
            <div role="tablist" aria-label={t("İlerleme ayrıntıları", "Progress details")} className="inline-flex rounded-lg bg-muted p-0.5">
              <button
                type="button"
                role="tab"
                aria-selected={tab === "connections"}
                onClick={() => setTab("connections")}
                className={cn(
                  "inline-flex items-center gap-1.5 rounded-md px-2.5 py-1 text-xs font-medium outline-none transition-colors focus-visible:ring-2 focus-visible:ring-ring",
                  tab === "connections" ? "bg-secili text-foreground shadow-sm" : "text-muted-foreground hover:text-foreground",
                )}
              >
                {t("Bağlantılar", "Connections")}
                {conns.length > 0 && (
                  <span className="rounded-full bg-muted px-1.5 text-10h tabular-nums text-muted-foreground">
                    {conns.length}
                  </span>
                )}
              </button>
              <button
                type="button"
                role="tab"
                aria-selected={tab === "limit"}
                onClick={() => setTab("limit")}
                className={cn(
                  "inline-flex items-center gap-1.5 rounded-md px-2.5 py-1 text-xs font-medium outline-none transition-colors focus-visible:ring-2 focus-visible:ring-ring",
                  tab === "limit" ? "bg-secili text-foreground shadow-sm" : "text-muted-foreground hover:text-foreground",
                )}
              >
                {t("Hız sınırı", "Speed limit")}
                {((throttle?.per_download_bps[String(id)] ?? 0) > 0 || (throttle?.enabled && (throttle.global_bps > 0 || throttle.only_this_download === id))) && (
                  <span className="size-1.5 rounded-full bg-amber-500" aria-hidden />
                )}
              </button>
              <button
                type="button"
                role="tab"
                aria-selected={tab === "after"}
                onClick={() => setTab("after")}
                className={cn(
                  "inline-flex items-center gap-1.5 rounded-md px-2.5 py-1 text-xs font-medium outline-none transition-colors focus-visible:ring-2 focus-visible:ring-ring",
                  tab === "after" ? "bg-secili text-foreground shadow-sm" : "text-muted-foreground hover:text-foreground",
                )}
              >
                {t("Bitince", "When done")}
                {after !== "nothing" && <span className="size-1.5 rounded-full bg-primary" aria-hidden />}
              </button>
            </div>
          {detailsToggle}
        </div>
        )}

        {details && tab === "connections" && (
          <div role="tabpanel" className="flex min-h-0 flex-1 flex-col overflow-hidden rounded-lg border border-border">
            <div className="grid grid-cols-[2.25rem_1fr_7.5rem_6.5rem_5.5rem] items-center gap-2 border-b border-border bg-muted/40 px-2.5 py-1.5 text-11 font-medium text-muted-foreground">
              <span>#</span>
              <span>{t("Durum", "Status")}</span>
              <span>{t("Aralık", "Range")}</span>
              <span>{t("İnen", "Downloaded")}</span>
              <span className="text-right">{t("Hız", "Speed")}</span>
            </div>
            <div className="min-h-0 flex-1 overflow-y-auto divide-y divide-border/60">
              {conns.length > 0 ? (
                conns.map((c, idx) => {
                  const segTotal = Math.max(0, c.end - c.start);
                  const segDone = Math.max(0, Math.min(segTotal, c.pos - c.start));
                  const segPct = segTotal > 0 ? Math.min(100, (segDone / segTotal) * 100) : 0;
                  const receiving = running && c.bps > 0;
                  return (
                    <div
                      key={c.id}
                      className="grid grid-cols-[2.25rem_1fr_7.5rem_6.5rem_5.5rem] items-center gap-2 px-2.5 py-1.5 text-xs tabular-nums"
                    >
                      <span className="text-muted-foreground">{idx + 1}</span>
                      <span className="flex items-center gap-1.5 truncate">
                        <span
                          className={cn(
                            "size-1.5 shrink-0 rounded-full",
                            receiving ? "bg-primary" : "bg-muted-foreground/50",
                          )}
                        />
                        <span className="truncate">
                          {receiving
                            ? t("Veri alınıyor", "Receiving")
                            : running
                              ? t("Bağlanıyor…", "Connecting…")
                              : t("Beklemede", "Idle")}
                        </span>
                      </span>
                      <span className="truncate text-11 text-muted-foreground">
                        {c.end > c.start
                          ? `${formatBytes(c.start)} – ${formatBytes(c.end)}`
                          : t("Tek akış", "Single stream")}
                      </span>
                      <span className="grid gap-0.5">
                        <span className="truncate text-11">{formatBytes(segDone)}</span>
                        {segTotal > 0 && (
                          <span className="h-1 w-full overflow-hidden rounded-full bg-muted">
                            <span className="block h-full bg-primary" style={{ width: `${segPct}%` }} />
                          </span>
                        )}
                      </span>
                      <span className="truncate text-right text-11 text-muted-foreground">
                        {speedText(c.bps)}
                      </span>
                    </div>
                  );
                })
              ) : (
                <div className="flex h-full items-center justify-center px-4 py-6 text-center text-xs text-muted-foreground">
                  {running
                    ? t("Sunucuya bağlanılıyor…", "Connecting to server…")
                    : record.status === "paused"
                      ? t("İndirme duraklatıldı. Sürdür düğmesiyle kaldığı yerden devam eder.", "Download is paused. Click Resume to continue where it left off.")
                      : isQuotaWait(record)
                        ? t(record.error ?? "Veri kotası doldu.", "Data quota reached; resumes automatically when the quota window frees up.")
                        : record.status === "queued"
                        ? t("Sırasını bekliyor.", "Waiting in queue.")
                        : failed
                          ? t("Etkin bağlantı yok.", "No active connections.")
                          : t("Tamamlandı.", "Completed.")}
                </div>
              )}
            </div>
          </div>
        )}

        {details && tab === "limit" && (
          <div role="tabpanel" className="flex min-h-0 flex-1 flex-col gap-2.5 overflow-y-auto rounded-lg border border-border p-3 text-xs">
            <div className="flex flex-wrap items-center gap-2">
              <label className="font-medium" htmlFor="dl-limit-mb">
                {t("Bu indirme sınırı (MB/sn)", "Limit for this download (MB/s)")}
              </label>
              <input
                id="dl-limit-mb"
                type="text"
                inputMode="decimal"
                value={limitMb}
                onChange={(e) => setLimitMb(e.target.value)}
                placeholder={t("0 = sınırsız", "0 = unlimited")}
                className="h-7 w-28 rounded-md border border-border bg-transparent px-2 text-xs tabular-nums outline-none focus-visible:ring-2 focus-visible:ring-ring"
              />
              <Button
                type="button"
                size="sm"
                variant="secondary"
                onClick={() => {
                  const bps = parseMbps(limitMb);
                  if (bps === null) {
                    setError(t("Sınırı MB/sn olarak bir sayıyla yazın (ör. 1,5).", "Enter the limit in MB/s as a number (e.g. 1.5)."));
                    return;
                  }
                  throttleApi.setDownloadLimit(id, bps).then(setThrottle, (e) => setError(errorText(e)));
                }}
              >
                {t("Uygula", "Apply")}
              </Button>
            </div>
            <div className="flex flex-wrap gap-1.5">
              {[
                [0, t("Sınırsız", "Unlimited")],
                [500_000, t("0,5 MB/sn", "0.5 MB/s")],
                [1_000_000, t("1 MB/sn", "1 MB/s")],
                [5_000_000, t("5 MB/sn", "5 MB/s")],
                [10_000_000, t("10 MB/sn", "10 MB/s")],
              ].map(([b, lbl]) => (
                <button
                  key={String(b)}
                  type="button"
                  onClick={() => {
                    const n = Number(b);
                    setLimitMb(mbpsInput(n));
                    throttleApi.setDownloadLimit(id, n).then(setThrottle, (e) => setError(errorText(e)));
                  }}
                  className="rounded-md border border-border px-2 py-0.5 text-11 hover:bg-muted"
                >
                  {lbl}
                </button>
              ))}
            </div>
            {throttle && (
              <label className="flex items-center gap-2 text-muted-foreground">
                <input
                  type="checkbox"
                  checked={throttle.enabled && throttle.only_this_download === id}
                  onChange={(e) => {
                    const next: ThrottleConfig = {
                      ...throttle,
                      enabled: e.target.checked ? true : throttle.enabled,
                      only_this_download: e.target.checked ? id : null,
                    };
                    throttleApi.set(next).then(setThrottle, (err) => setError(errorText(err)));
                  }}
                />
                {t("Yalnızca bu indirmeye öncelik ver (diğerleri neredeyse durur)", "Focus on this download only (others slow to a crawl)")}
              </label>
            )}
            {quota && quota.enabled && (
              <p className="text-11 text-muted-foreground">
                {t(
                  `Kota (${quota.window_hours} saat): ${formatBytes(quota.used_bytes)} / ${formatBytes(quota.max_bytes)}${quota.exceeded ? " · doldu, indirmeler bekliyor" : ""}`,
                  `Quota (${quota.window_hours}h): ${formatBytes(quota.used_bytes)} / ${formatBytes(quota.max_bytes)}${quota.exceeded ? " · reached, downloads are waiting" : ""}`,
                )}
              </p>
            )}
          </div>
        )}

        {details && tab === "after" && (
          <div role="tabpanel" className="flex min-h-0 flex-1 flex-col gap-2.5 overflow-y-auto rounded-lg border border-border p-3">
            <div className="grid gap-1.5">
              <label htmlFor={afterId} className="text-xs font-medium">
                {t("Bu indirme bitince", "When this download finishes")}
              </label>
              <select
                id={afterId}
                className="h-8 rounded-md border border-border bg-transparent px-2 text-xs outline-none focus-visible:ring-2 focus-visible:ring-ring"
                value={after}
                onChange={(e) => changeAfter(e.target.value as AfterDownload)}
              >
                {AFTER_OPTIONS.filter((o) => o.value !== "hibernate" || hibernate || after === "hibernate").map((o) => (
                  <option key={o.value} value={o.value}>
                    {o.label}
                  </option>
                ))}
              </select>
            </div>
            <p className="text-xs text-muted-foreground">
              {AFTER_OPTIONS.find((o) => o.value === after)?.countdown
                ? t(
                    "İndirme bitince 60 saniyelik geri sayım başlar; vazgeçebilir ya da hemen yaptırabilirsiniz. Başka bir uygulama tam ekrandayken ertelenir. Bu pencereyi tepsiye gizleseniz de seçim geçerli kalır.",
                    "A 60-second countdown starts when the download finishes; you can cancel or run it right away. Deferred while another app is full-screen. Applies even if you hide this window to the tray.",
                  )
                : t(
                    "Seçim yalnızca bu indirme içindir ve pencere tepsiye gizlense de bitince uygulanır.",
                    "Applies only to this download and still runs if you hide this window to the tray.",
                  )}
            </p>
          </div>
        )}
      </main>

      {/* Alt denetimler: simge durumunda başlat, tepsiye gizle, Duraklat/Sürdür, İptal */}
      <footer className="flex flex-wrap items-center justify-between gap-2 border-t border-border bg-muted/20 px-4 py-2.5">
        {confirmCancel ? (
          <div className="flex w-full items-center justify-between gap-2 text-xs">
            <span className="text-muted-foreground">
              {t("İndirme iptal edilsin mi? (10 sn geri alınabilir)", "Cancel this download? (Undoable for 10 s)")}
            </span>
            <div className="flex shrink-0 items-center gap-1.5">
              <Button size="sm" variant="ghost" onClick={() => setConfirmCancel(false)}>
                {t("Vazgeç", "Keep")}
              </Button>
              <Button size="sm" variant="destructive" onClick={cancelDownload}>
                <X className="size-3.5" aria-hidden />
                {t("İptal et", "Cancel download")}
              </Button>
            </div>
          </div>
        ) : (
          <>
            {details ? <label htmlFor={minId} className="flex items-center gap-1.5 text-xs text-muted-foreground">
              <input
                id={minId}
                type="checkbox"
                checked={settings.start_minimized}
                onChange={(e) => toggleStartMinimized(e.target.checked)}
              />
              {t("Simge durumunda başlat", "Start minimized")}
            </label> : (
              <div className="flex min-w-0 items-center gap-1.5">
                {detailsToggle}
                {after !== "nothing" && (
                  <span className="truncate text-11 text-muted-foreground">
                    {`${t("Bitince", "When done")}: ${AFTER_OPTIONS.find((o) => o.value === after)?.label ?? ""}`}
                  </span>
                )}
              </div>
            )}
            <div className="flex items-center gap-1.5">
              <Button
                size="sm"
                variant="ghost"
                onClick={() => void engine.progressClose(id)}
                title={t("Pencereyi kapatır; indirme arka planda sürer", "Closes this window; the download keeps running in the background")}
              >
                <EyeOff className="size-3.5" aria-hidden />
                {t("Tepsiye gizle", "Hide to tray")}
              </Button>
              {canKeep(item) && (
                <Button size="sm" variant="secondary" onClick={() => act(engine.stopAndKeep(id))}>
                  <Save className="size-3.5" aria-hidden />
                  {t("Durdur ve sakla", "Stop and keep")}
                </Button>
              )}
              {canPause(item) && (
                <Button size="sm" variant="secondary" onClick={() => act(engine.pause(id))}>
                  <Pause className="size-3.5" aria-hidden />
                  {t("Duraklat", "Pause")}
                </Button>
              )}
              {restartFirst && (
                <Button size="sm" onClick={() => act(engine.restart(id))}>
                  <RotateCcw className="size-3.5" aria-hidden />
                  {t("Baştan indir", "Download from scratch")}
                </Button>
              )}
              {canResume(item) && !restartFirst && (
                <Button size="sm" onClick={() => act(engine.resume(id))}>
                  {failed ? <RefreshCw className="size-3.5" aria-hidden /> : <Play className="size-3.5" aria-hidden />}
                  {failed ? t("Yeniden dene", "Try again") : t("Sürdür", "Resume")}
                </Button>
              )}
              <Button size="sm" variant="ghost" className="text-destructive hover:text-destructive" onClick={() => setConfirmCancel(true)}>
                <X className="size-3.5" aria-hidden />
                {t("İptal", "Cancel")}
              </Button>
            </div>
          </>
        )}
      </footer>
    </main>
  );
}
