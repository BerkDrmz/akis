import { useCallback, useEffect, useState } from "react";
import { BarChart3, CheckCircle2, Gauge, HardDrive, Timer } from "lucide-react";
import { Dialog } from "@/components/ui/dialog";
import { engine, errorText, type StatsSummary, type StatsWindow } from "@/lib/engine";
import { t } from "@/lib/i18n";
import { cn, formatBytes, formatSpeed } from "@/lib/utils";

/**
 * İstatistik paneli (§13 #20): gün / hafta / ay / tüm zamanlar toplamı, ortalama hız,
 * en hızlı / en yavaş sunucular, başarı oranı ve kategori dağılımı.
 */
export function StatsDialog({ onClose }: { onClose: () => void }) {
  const [win, setWin] = useState<StatsWindow>("week");
  const [st, setSt] = useState<StatsSummary | null>(null);
  const [error, setError] = useState<string | null>(null);

  const load = useCallback(async (w: StatsWindow) => {
    try {
      setError(null);
      setSt(await engine.statsSummary(w));
    } catch (e) {
      setError(errorText(e));
    }
  }, []);

  useEffect(() => {
    void load(win);
  }, [win, load]);

  const maxCatBytes = Math.max(1, ...(st?.categories.map((c) => c.bytes) ?? [1]));

  return (
    <Dialog title={t("İstatistikler", "Statistics")} onClose={onClose} className="max-w-3xl">
      <div className="grid gap-3 text-xs">
        <div role="tablist" className="flex gap-1 rounded-lg bg-muted p-1">
          {(
            [
              ["day", t("Son 24 saat", "Last 24h")],
              ["week", t("Son 7 gün", "Last 7 days")],
              ["month", t("Son 30 gün", "Last 30 days")],
              ["all", t("Tüm zamanlar", "All time")],
            ] as const
          ).map(([id, label]) => (
            <button
              key={id}
              type="button"
              role="tab"
              aria-selected={win === id}
              onClick={() => setWin(id)}
              className={cn(
                "flex-1 rounded-md px-3 py-1.5 font-medium transition-colors",
                win === id ? "bg-background text-foreground shadow-sm" : "text-muted-foreground hover:text-foreground",
              )}
            >
              {label}
            </button>
          ))}
        </div>

        {error && <p className="rounded-md border border-destructive/40 bg-destructive/10 px-3 py-2 text-destructive">{error}</p>}

        {st && (
          <>
            <div className="grid grid-cols-4 gap-2">
              <KpiCard
                icon={HardDrive}
                label={t("Toplam veri", "Total downloaded")}
                value={formatBytes(st.total_bytes)}
                sub={t(`${st.total_downloads} indirme`, `${st.total_downloads} downloads`)}
              />
              <KpiCard
                icon={Gauge}
                label={t("Ortalama hız", "Average speed")}
                value={st.avg_bps > 0 ? formatSpeed(st.avg_bps) : "—"}
                sub={t("Etkin aktarım", "Active transfer")}
              />
              <KpiCard
                icon={CheckCircle2}
                label={t("Başarı oranı", "Success rate")}
                value={`${st.success_rate_pct.toFixed(1)}%`}
                sub={`${st.completed} ✓ · ${st.failed} ✗`}
              />
              <KpiCard
                icon={Timer}
                label={t("Toplam indirme süresi", "Active duration")}
                value={`${Math.round(st.total_active_secs)} sn`}
                sub={t(`${st.active} sürüyor`, `${st.active} running`)}
              />
            </div>

            <div className="grid grid-cols-2 gap-3">
              <div className="grid gap-1.5 rounded-lg border border-border p-3">
                <span className="flex items-center gap-1.5 font-medium">
                  <BarChart3 className="h-3.5 w-3.5 text-primary" />
                  {t("Kategori dağılımı", "Category breakdown")}
                </span>
                {st.categories.length === 0 ? (
                  <p className="text-muted-foreground">{t("Bu aralıkta kayıt yok.", "No downloads in this period.")}</p>
                ) : (
                  st.categories.slice(0, 7).map((c) => (
                    <div key={c.category} className="grid gap-0.5">
                      <div className="flex justify-between text-[11px]">
                        <span className="truncate">{c.category} ({c.count})</span>
                        <span className="tabular-nums text-muted-foreground">{formatBytes(c.bytes)}</span>
                      </div>
                      <div className="h-1.5 overflow-hidden rounded-full bg-muted">
                        <div
                          className="h-full rounded-full bg-primary"
                          style={{ width: `${Math.max(4, Math.round((c.bytes / maxCatBytes) * 100))}%` }}
                        />
                      </div>
                    </div>
                  ))
                )}
              </div>

              <div className="grid gap-2 rounded-lg border border-border p-3">
                <span className="font-medium">{t("En hızlı sunucular", "Fastest hosts")}</span>
                {st.fastest_hosts.length === 0 ? (
                  <p className="text-muted-foreground">{t("Hız verisi yok.", "No speed data yet.")}</p>
                ) : (
                  st.fastest_hosts.slice(0, 4).map((h) => (
                    <div key={`f-${h.host}`} className="flex items-center justify-between text-[11px]">
                      <span className="truncate">{h.host}</span>
                      <span className="tabular-nums font-medium text-emerald-600 dark:text-emerald-400">
                        {formatSpeed(h.avg_bps)}
                      </span>
                    </div>
                  ))
                )}
                {st.slowest_hosts.length > 0 && (
                  <>
                    <span className="mt-1 border-t border-border pt-2 font-medium">
                      {t("En yavaş sunucular", "Slowest hosts")}
                    </span>
                    {st.slowest_hosts.slice(0, 3).map((h) => (
                      <div key={`s-${h.host}`} className="flex items-center justify-between text-[11px]">
                        <span className="truncate">{h.host}</span>
                        <span className="tabular-nums text-amber-600 dark:text-amber-400">
                          {formatSpeed(h.avg_bps)}
                        </span>
                      </div>
                    ))}
                  </>
                )}
              </div>
            </div>
          </>
        )}
      </div>
    </Dialog>
  );
}

function KpiCard({
  icon: Icon,
  label,
  value,
  sub,
}: {
  icon: typeof HardDrive;
  label: string;
  value: string;
  sub: string;
}) {
  return (
    <div className="grid gap-1 rounded-lg border border-border p-2.5">
      <span className="flex items-center gap-1 text-[11px] text-muted-foreground">
        <Icon className="h-3.5 w-3.5 text-primary" />
        {label}
      </span>
      <span className="text-base font-semibold tabular-nums">{value}</span>
      <span className="text-[11px] text-muted-foreground">{sub}</span>
    </div>
  );
}
