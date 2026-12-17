import { useEffect, useState } from "react";
import { Gauge, Plus, Trash2 } from "lucide-react";
import { Dialog } from "@/components/ui/dialog";
import { Button } from "@/components/ui/button";
import { errorText } from "@/lib/engine";
import { throttleApi, type QuotaStatus, type ThrottleConfig } from "@/lib/engineExtra";
import { t } from "@/lib/i18n";
import { formatBytes, formatSpeed, mbpsInput, parseMbps } from "@/lib/utils";

/**
 * Genel hız sınırlayıcı (C11), saat pencereleri ve dönen N saatlik veri kotası (C12) penceresi.
 */
export function ThrottleQuotaDialog({ onClose }: { onClose: () => void }) {
  const [cfg, setCfg] = useState<ThrottleConfig | null>(null);
  const [quota, setQuota] = useState<QuotaStatus | null>(null);
  const [globalMb, setGlobalMb] = useState("");
  const [qHours, setQHours] = useState("24");
  const [qMb, setQMb] = useState("2048");
  const [qEnabled, setQEnabled] = useState(false);
  const [winName, setWinName] = useState("");
  const [winStart, setWinStart] = useState("9");
  const [winEnd, setWinEnd] = useState("18");
  const [winMb, setWinMb] = useState("2");
  const [info, setInfo] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    Promise.all([throttleApi.get(), throttleApi.quota()])
      .then(([c, q]) => {
        setCfg(c);
        setQuota(q);
        setGlobalMb(mbpsInput(c.global_bps));
        if (c.quota) {
          setQEnabled(c.quota.enabled);
          setQHours(String(c.quota.window_hours));
          // MB ondalık (1 MB = 1 000 000 bayt): formatBytes ile aynı birim.
          setQMb(String(Math.round(c.quota.max_bytes / 1_000_000)));
        }
      })
      .catch((e) => setError(errorText(e)));
  }, []);

  if (!cfg) return null;

  async function save(next: ThrottleConfig) {
    setError(null);
    setInfo(null);
    try {
      const saved = await throttleApi.set(next);
      setCfg(saved);
      setQuota(await throttleApi.quota());
      setInfo(t("Hız sınırı ve kota ayarları kaydedildi; etkin indirmelere anında uygulandı.", "Speed limit and quota saved; applied live to active downloads."));
    } catch (e) {
      setError(errorText(e));
    }
  }

  return (
    <Dialog title={t("Hız sınırlayıcı ve veri kotası", "Speed limiter & data quota")} onClose={onClose} className="max-w-xl">
      <div className="grid gap-3 text-xs">
        <label className="flex items-center gap-2 text-sm font-medium">
          <input
            type="checkbox"
            checked={cfg.enabled}
            onChange={(e) => setCfg({ ...cfg, enabled: e.target.checked })}
          />
          <Gauge className="size-4 text-primary" aria-hidden />
          {t("Genel hız sınırlayıcıyı etkinleştir (HTTP ve BitTorrent)", "Enable global speed limiter (HTTP & BitTorrent)")}
        </label>

        <div className="flex flex-wrap items-center gap-2">
          <label className="text-muted-foreground" htmlFor="global-mb">{t("Genel sınır (MB/sn, boş = sınırsız):", "Global limit (MB/s, empty = unlimited):")}</label>
          <input
            id="global-mb"
            type="text"
            inputMode="decimal"
            placeholder={t("ör. 1,5", "e.g. 1.5")}
            value={globalMb}
            onChange={(e) => setGlobalMb(e.target.value)}
            className="h-8 w-28 rounded-md border border-border bg-transparent px-2 tabular-nums"
          />
        </div>

        {/* Saat pencereleri */}
        <div className="grid gap-1.5 rounded-lg border border-border p-2.5">
          <span className="font-medium">{t("Saat pencereleri (gece / mesai)", "Time-of-day speed windows")}</span>
          {cfg.windows.map((w, i) => (
            <div key={i} className="flex items-center justify-between gap-2 rounded bg-muted/40 px-2 py-1">
              <span>
                {w.name} ({String(w.start_hour).padStart(2, "0")}:00 – {String(w.end_hour).padStart(2, "0")}:00) · {formatSpeed(w.limit_bps)}
              </span>
              <button
                type="button"
                onClick={() => setCfg({ ...cfg, windows: cfg.windows.filter((_, idx) => idx !== i) })}
                aria-label={t("Pencereyi kaldır", "Remove window")}
              >
                <Trash2 className="size-3.5 text-destructive" />
              </button>
            </div>
          ))}
          <div className="flex flex-wrap items-center gap-1.5 pt-1">
            <input value={winName} onChange={(e) => setWinName(e.target.value)} placeholder={t("Ad (Mesai)", "Name")} className="h-7 w-24 rounded border border-border bg-transparent px-2" />
            <input type="number" min={0} max={23} value={winStart} onChange={(e) => setWinStart(e.target.value)} className="h-7 w-14 rounded border border-border bg-transparent px-1.5" />
            <span>–</span>
            <input type="number" min={0} max={23} value={winEnd} onChange={(e) => setWinEnd(e.target.value)} className="h-7 w-14 rounded border border-border bg-transparent px-1.5" />
            <input type="text" inputMode="decimal" value={winMb} onChange={(e) => setWinMb(e.target.value)} aria-label={t("Pencere sınırı (MB/sn)", "Window limit (MB/s)")} className="h-7 w-20 rounded border border-border bg-transparent px-1.5" />
            <span className="text-muted-foreground">{t("MB/sn", "MB/s")}</span>
            <Button
              type="button"
              size="sm"
              variant="secondary"
              onClick={() => {
                const bps = parseMbps(winMb);
                if (!bps) {
                  setError(t("Pencere sınırını MB/sn olarak sıfırdan büyük bir sayıyla yazın.", "Enter the window limit in MB/s as a number above zero."));
                  return;
                }
                setError(null);
                setCfg({
                  ...cfg,
                  windows: [
                    ...cfg.windows,
                    {
                      name: winName.trim() || t("Pencere", "Window"),
                      start_hour: Number(winStart) % 24,
                      end_hour: Number(winEnd) % 24,
                      limit_bps: bps,
                    },
                  ],
                });
                setWinName("");
              }}
            >
              <Plus className="size-3.5" />
            </Button>
          </div>
        </div>

        {/* C12 Dönen N saatlik kota */}
        <div className="grid gap-2 rounded-lg border border-border p-2.5">
          <label className="flex items-center gap-2 font-medium">
            <input type="checkbox" checked={qEnabled} onChange={(e) => setQEnabled(e.target.checked)} />
            {t("Veri miktarı kotası (her N saatte en fazla X MB)", "Data transfer quota (max X MB per N hours)")}
          </label>
          <div className="flex flex-wrap items-center gap-2">
            <input type="number" min={1} max={168} value={qHours} onChange={(e) => setQHours(e.target.value)} className="h-8 w-20 rounded border border-border bg-transparent px-2 tabular-nums" />
            <span className="text-muted-foreground">{t("saatte en fazla", "hours max")}</span>
            <input type="number" min={1} value={qMb} onChange={(e) => setQMb(e.target.value)} className="h-8 w-24 rounded border border-border bg-transparent px-2 tabular-nums" />
            <span className="text-muted-foreground">MB</span>
          </div>
          {quota && quota.enabled && (
            <p className="text-[11px] text-muted-foreground">
              {t(
                `Mevcut pencere: ${formatBytes(quota.used_bytes)} / ${formatBytes(quota.max_bytes)} (kalan ${formatBytes(quota.remaining_bytes)})`,
                `Current window: ${formatBytes(quota.used_bytes)} / ${formatBytes(quota.max_bytes)} (${formatBytes(quota.remaining_bytes)} remaining)`,
              )}
            </p>
          )}
        </div>

        {error && <p className="text-destructive">{error}</p>}
        {info && <p className="text-emerald-700 dark:text-emerald-300">{info}</p>}

        <div data-dialog-footer className="flex justify-end gap-2 py-2">
          <Button type="button" variant="ghost" onClick={onClose}>{t("Kapat", "Close")}</Button>
          <Button
            type="button"
            onClick={() => {
              const gbps = parseMbps(globalMb);
              if (gbps === null) {
                setError(t("Genel sınırı MB/sn olarak bir sayıyla yazın (ör. 1,5).", "Enter the global limit in MB/s as a number (e.g. 1.5)."));
                return;
              }
              const next: ThrottleConfig = {
                ...cfg,
                global_bps: gbps,
                quota: qEnabled
                  ? {
                      enabled: true,
                      window_hours: Math.max(1, Number(qHours) || 24),
                      max_bytes: Math.max(1, Number(qMb) || 1000) * 1_000_000,
                    }
                  : null,
              };
              void save(next);
            }}
          >
            {t("Kaydet ve uygula", "Save & apply")}
          </Button>
        </div>
      </div>
    </Dialog>
  );
}
