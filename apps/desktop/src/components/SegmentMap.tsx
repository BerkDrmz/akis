import type { LiveDetail } from "@/lib/engine";
import { t } from "@/lib/i18n";
import { cn } from "@/lib/utils";

interface Props {
  downloaded: number;
  total: number | null;
  detail: LiveDetail | null;
  running: boolean;
  failed?: boolean;
  className?: string;
}

/**
 * Canlı bağlantı haritası çubuğu (C01): tamamlanan bayt aralıklarını, bağlantılara atanan
 * dilimleri ve etkin okuma uçlarını tek çizgide gösterir.
 */
export function SegmentMap({ downloaded, total, detail, running, failed, className }: Props) {
  const pct = total && total > 0 ? Math.min(100, (downloaded / total) * 100) : null;
  const doneRanges = total && total > 0 && detail ? detail.done_ranges : [];
  const conns = total && total > 0 && detail ? detail.conns : [];
  const hasRanges = doneRanges.length > 0 || conns.length > 0;

  return (
    <div className={cn("grid gap-1.5", className)}>
      <div
        role="progressbar"
        aria-label={t("İndirme ilerlemesi", "Download progress")}
        aria-valuemin={0}
        aria-valuemax={100}
        aria-valuenow={pct !== null ? Math.round(pct) : undefined}
        className="relative h-3.5 w-full overflow-hidden rounded-full border border-border/80 bg-muted"
      >
        {total && total > 0 ? (
          hasRanges ? (
            <>
              {/* Bağlantılara atanmış kalan dilimler */}
              {conns.map((c) => {
                if (c.end <= c.pos) return null;
                const left = (c.pos / total) * 100;
                const width = Math.max(0.4, ((c.end - c.pos) / total) * 100);
                return (
                  <div
                    key={`a-${c.id}`}
                    className="absolute inset-y-0 bg-primary/18"
                    style={{ left: `${left}%`, width: `${Math.min(100 - left, width)}%` }}
                  />
                );
              })}
              {/* Tamamlanmış aralıklar */}
              {doneRanges.map(([a, b], i) => {
                if (b <= a) return null;
                const left = (a / total) * 100;
                const width = Math.max(0.35, ((b - a) / total) * 100);
                return (
                  <div
                    key={`d-${i}-${a}`}
                    className={cn(
                      "absolute inset-y-0 transition-[width] duration-150",
                      failed ? "bg-destructive/80" : running ? "bg-primary" : "bg-muted-foreground/75",
                    )}
                    style={{ left: `${left}%`, width: `${Math.min(100 - left, width)}%` }}
                  />
                );
              })}
              {/* Etkin bağlantıların canlı ilerleme uçları */}
              {running &&
                conns.map((c) => {
                  if (c.pos <= 0 || c.pos >= total) return null;
                  const left = Math.min(99.6, (c.pos / total) * 100);
                  return (
                    <div
                      key={`h-${c.id}`}
                      className="absolute inset-y-0 w-0.5 bg-primary-foreground/85 shadow-[0_0_4px_currentColor]"
                      style={{ left: `${left}%` }}
                    />
                  );
                })}
            </>
          ) : (
            <div
              className={cn(
                "h-full transition-[width] duration-150",
                failed ? "bg-destructive/80" : running ? "bg-primary" : "bg-muted-foreground/75",
              )}
              style={{ width: `${pct ?? 0}%` }}
            />
          )
        ) : (
          <div
            className={cn(
              "h-full w-1/3 rounded-full",
              failed ? "bg-destructive/70" : running ? "animate-pulse bg-primary/70" : "bg-muted-foreground/50",
            )}
          />
        )}
      </div>

      {total && total > 0 && hasRanges ? (
        <div className="flex items-center gap-3 text-11 text-muted-foreground">
          <span className="inline-flex items-center gap-1.5">
            <span className={cn("size-2 rounded-full", failed ? "bg-destructive/80" : running ? "bg-primary" : "bg-muted-foreground/75")} />
            {t("İndi", "Downloaded")}
          </span>
          {conns.length > 0 && (
            <span className="inline-flex items-center gap-1.5">
              <span className="size-2 rounded-full bg-primary/25 ring-1 ring-primary/40" />
              {t("Bağlantıya atandı", "Assigned")}
            </span>
          )}
          <span className="inline-flex items-center gap-1.5">
            <span className="size-2 rounded-full bg-muted ring-1 ring-border" />
            {t("Kalan", "Remaining")}
          </span>
        </div>
      ) : null}
    </div>
  );
}
