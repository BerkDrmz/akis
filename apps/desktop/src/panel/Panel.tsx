import { progressBatch } from "@/lib/progress";
import { useCallback, useEffect, useMemo, useRef, useState, type ReactNode } from "react";
import { AnimatePresence, motion } from "motion/react";
import { AppWindow, ArrowDownToLine, CheckCircle2, FileQuestion, FolderOpen, Pause, Play, RotateCw, TriangleAlert } from "lucide-react";
import { engine, type PanelSnapshot, type Record, type Stage } from "@/lib/engine";
import { AppIcon } from "@/components/AppIcon";
import { FileGlyph } from "@/components/add/parts";
import { busyText, displayName, itemsText } from "@/lib/view";
import { explanationOf, loadExplanations, useExplanations } from "@/lib/explain";
import { cn, formatBytes, formatEta, formatSpeed } from "@/lib/utils";
import { t, plural, locale } from "@/lib/i18n";

/** Canlı ilerleme: kayıt saniyede bir değişmez, olaylardan gelir. */
type Live = { downloaded: number; total: number | null; bps: number; stage?: Stage; items?: [number, number] };

const EMPTY: PanelSnapshot = { active: [], active_total: 0, recent: [] };


function ago(ms: number) {
  const s = (Date.now() - ms) / 1000;
  if (s < 60) return t("az önce", "just now");
  if (s < 3600) return t(`${Math.floor(s / 60)} dk önce`, `${Math.floor(s / 60)} min ago`);
  if (s < 86400) return t(`${Math.floor(s / 3600)} sa önce`, `${Math.floor(s / 3600)} h ago`);
  if (s < 172800) return t("dün", "yesterday");
  return new Date(ms).toLocaleDateString(locale(), { day: "numeric", month: "short" });
}

const pctOf = (done: number, total: number | null) => (total && total > 0 ? Math.min(100, Math.floor((done * 100) / total)) : null);

/**
 * Menü çubuğu / tepsi paneli (P01). Ayrı, küçük bir pencere: süren ve sıradaki indirmeler canlı,
 * son bitenler tek tıkla açılır. Esc ya da odak kaybı paneli gizler.
 */
export function Panel() {
  const [snap, setSnap] = useState<PanelSnapshot>(EMPTY);
  const [live, setLive] = useState<Map<number, Live>>(() => new Map());
  const [loaded, setLoaded] = useState(false);
  const known = useRef(new Set<number>());
  const timer = useRef<number | undefined>(undefined);
  const dirty = useRef(false);
  useExplanations();

  const load = useCallback(async () => {
    dirty.current = false;
    const s = await engine.panel();
    known.current = new Set(s.active.map((r) => r.id));
    setSnap(s);
    setLoaded(true);
    // Artık sürmeyenlerin canlı değeri atılır.
    setLive((m) => {
      const n = new Map<number, Live>();
      for (const r of s.active) {
        const v = m.get(r.id);
        if (v && r.status === "running") n.set(r.id, v);
      }
      return n;
    });
  }, []);

  // Durum değişiklikleri art arda gelir (kuyruk başlarken onlarca); tek okumada toplanır.
  const reload = useCallback(() => {
    if (document.hidden) {
      dirty.current = true;
      return;
    }
    window.clearTimeout(timer.current);
    timer.current = window.setTimeout(load, 250);
  }, [load]);

  useEffect(() => {
    load();
    loadExplanations();
    const progress = progressBatch((batch) =>
      setLive((m) => {
        const n = new Map(m);
        for (const e of batch.values()) n.set(e.id, { downloaded: e.downloaded, total: e.total, bps: e.bps, stage: e.detail?.stage, items: e.detail?.items });
        return n;
      }),
    );
    const subs = [
      engine.onEvent((e) => {
        if (e.kind === "progress") {
          if (!known.current.has(e.id)) return reload();
          progress.push(e);
        } else if (e.kind === "updated" || e.kind === "removed" || e.kind === "resync") {
          reload();
        }
      }),
      engine.onPanelShown(load),
    ];
    const onVisible = () => {
      if (!document.hidden && dirty.current) load();
    };
    const onKey = (e: KeyboardEvent) => {
      if (e.key === "Escape") engine.panelHide();
    };
    document.addEventListener("visibilitychange", onVisible);
    window.addEventListener("keydown", onKey);
    return () => {
      progress.stop();
      subs.forEach((p) => p.then((f) => f()));
      document.removeEventListener("visibilitychange", onVisible);
      window.removeEventListener("keydown", onKey);
      window.clearTimeout(timer.current);
    };
  }, [load, reload]);

  const running = snap.active.filter((r) => r.status === "running");
  const queued = snap.active.filter((r) => r.status === "queued");
  const more = snap.active_total - snap.active.length;

  const totals = useMemo(() => {
    let bps = 0;
    let done = 0;
    let total = 0;
    let sized = 0;
    for (const r of running) {
      const l = live.get(r.id);
      const d = l?.downloaded ?? r.downloaded;
      const tot = l?.total ?? r.size;
      bps += l?.bps ?? 0;
      if (tot && tot > 0) {
        done += Math.min(d, tot);
        total += tot;
        sized++;
      }
    }
    return { bps, pct: sized > 0 ? Math.floor((done * 100) / total) : null, left: total - done };
  }, [running, live]);

  const nothing = loaded && snap.active.length === 0 && snap.recent.length === 0;
  const srPanel = loaded
    ? nothing
      ? t("Akış paneli: henüz indirme yok.", "Akış panel: no downloads yet.")
      : t(
          `Akış paneli: ${running.length} sürüyor, ${queued.length + Math.max(0, more)} sırada, ${snap.recent.length} son indirme.`,
          `Akış panel: ${running.length} downloading, ${queued.length + Math.max(0, more)} queued, ${snap.recent.length} recent.`,
        )
    : "";

  return (
    <div className="flex h-full flex-col overflow-hidden bg-background text-foreground">
      <span className="sr-only" role="status" aria-live="polite" aria-atomic="true">
        {srPanel}
      </span>
      <header className="flex shrink-0 items-center gap-2.5 px-4 pt-3.5 pb-2">
        <AppIcon className="size-7" />
        <h1 className="flex-1 text-13 font-semibold tracking-tight">Akış</h1>
        {running.length > 0 && (
          <IconButton label={t("Tümünü durdur", "Pause all")} onClick={() => engine.pauseAll()}>
            <Pause />
          </IconButton>
        )}
        <IconButton label={t("Akış'ı aç", "Open Akış")} onClick={() => engine.panelOpenMain()}>
          <AppWindow />
        </IconButton>
      </header>

      <Summary running={running.length} queued={queued.length + Math.max(0, more)} bps={totals.bps} pct={totals.pct} left={totals.left} loaded={loaded} />

      <main aria-label={t("İndirmeler", "Downloads")} className="min-h-0 flex-1 overflow-y-auto px-2 pb-2 [scrollbar-width:thin]">
        {nothing && <Empty />}
        {running.length > 0 && (
          <Section title={t("Sürüyor", "Downloading")}>
            {running.map((r) => (
              <ActiveRow key={r.id} r={r} live={live.get(r.id)} />
            ))}
          </Section>
        )}
        {queued.length > 0 && (
          <Section title={t("Sırada", "Queued")}>
            {queued.map((r) => (
              <ActiveRow key={r.id} r={r} />
            ))}
          </Section>
        )}
        {snap.recent.length > 0 && (
          <Section title={t("Son", "Recent")}>
            {snap.recent.map((r) => (
              <RecentRow key={r.id} r={r} />
            ))}
          </Section>
        )}
      </main>

      {(more > 0 || !nothing) && loaded && (
        <footer className="shrink-0 border-t border-border/60 p-1.5">
          <button
            type="button"
            onClick={() => engine.panelOpenMain()}
            className="flex h-8 w-full items-center justify-center rounded-lg text-12 font-medium text-muted-foreground transition-colors hover:bg-foreground/[0.05] hover:text-foreground focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring"
          >
            {more > 0 ? t(`${more} indirme daha · Tümünü Akış'ta gör`, `${more} more ${plural(more, "", "download", "downloads")} · See all in Akış`) : t("Tümünü Akış'ta gör", "See all in Akış")}
          </button>
        </footer>
      )}
    </div>
  );
}

function Summary({ running, queued, bps, pct, left, loaded }: { running: number; queued: number; bps: number; pct: number | null; left: number; loaded: boolean }) {
  if (!loaded) return <div className="h-[62px] shrink-0" />;
  const sub = [
    running > 0 ? t(`${running} indirme sürüyor`, `${running} ${plural(running, "", "download", "downloads")} in progress`) : t("Şu an inen yok", "Nothing downloading"),
    queued > 0 ? t(`${queued} sırada`, `${queued} queued`) : null,
    running > 0 && bps > 0 && left / bps >= 1 ? t(`${formatEta(left / bps)} kaldı`, `${formatEta(left / bps)} left`) : null,
  ]
    .filter(Boolean)
    .join(" · ");
  return (
    <div className="mx-4 mb-2 shrink-0" aria-live="polite">
      <div className={cn("text-26 leading-tight font-semibold tracking-tight tabular-nums", running === 0 && "text-muted-foreground/70")}>
        {running > 0 ? formatSpeed(bps) : t("Boşta", "Idle")}
      </div>
      <div className="mt-0.5 truncate text-11h text-muted-foreground tabular-nums">{sub}</div>
      {running > 0 && <Bar pct={pct} busy={pct === null} className="mt-2.5 h-1" label={t("Toplam ilerleme", "Overall progress")} />}
    </div>
  );
}

function Bar({ pct, busy, className, label }: { pct: number | null; busy?: boolean; className?: string; label: string }) {
  return (
    <div
      role="progressbar"
      aria-label={label}
      aria-valuemin={0}
      aria-valuemax={100}
      aria-valuenow={pct ?? undefined}
      className={cn("relative overflow-hidden rounded-full bg-foreground/[0.08]", className)}
    >
      {busy ? (
        // Sürekli animasyon yok (docs/PERF.md): parça her güncellemede bir adım ilerler.
        <div className="absolute inset-y-0 w-1/4 rounded-full bg-primary/80" style={{ left: `${(Math.floor(Date.now() / 1000) % 4) * 25}%` }} />
      ) : (
        <div className="h-full rounded-full bg-primary" style={{ width: `${pct ?? 0}%` }} />
      )}
    </div>
  );
}

function Section({ title, children }: { title: string; children: ReactNode }) {
  return (
    <section className="mt-2 first:mt-0">
      <h2 className="px-2.5 pt-1 pb-1 text-10h font-semibold tracking-wide text-muted-foreground/80 uppercase">{title}</h2>
      <ul className="flex flex-col">
        <AnimatePresence initial={false}>{children}</AnimatePresence>
      </ul>
    </section>
  );
}

function Row({ children }: { children: ReactNode }) {
  return (
    <motion.li
      layout="position"
      initial={{ opacity: 0, y: -4 }}
      animate={{ opacity: 1, y: 0 }}
      exit={{ opacity: 0 }}
      transition={{ duration: 0.18, ease: "easeOut" }}
      className="group relative flex items-center gap-1 rounded-xl transition-colors hover:bg-foreground/[0.045] focus-within:bg-foreground/[0.045]"
    >
      {children}
    </motion.li>
  );
}

function Glyph({ r, badge }: { r: Record; badge?: ReactNode }) {
  return (
    <span className="relative shrink-0">
      <FileGlyph category={r.category} className="size-9 rounded-[10px] [&>svg]:size-[18px]" />
      {badge && <span className="absolute -right-1 -bottom-1 grid size-4 place-items-center rounded-full bg-background">{badge}</span>}
    </span>
  );
}

function ActiveRow({ r, live }: { r: Record; live?: Live }) {
  const name = displayName(r);
  const downloaded = live?.downloaded ?? r.downloaded;
  const total = live?.total ?? r.size;
  const pct = pctOf(downloaded, total);
  const isQueued = r.status === "queued";
  const meta = isQueued
    ? total
      ? t(`Sırada · ${formatBytes(total)}`, `Queued · ${formatBytes(total)}`)
      : t("Sırada", "Queued")
    : busyText(live?.stage) ?? [
        itemsText(live?.items) ?? (total ? `${formatBytes(downloaded)} / ${formatBytes(total)}` : formatBytes(downloaded)),
        live && live.bps > 0 ? formatSpeed(live.bps) : null,
        live && live.bps > 0 && total && (total - downloaded) / live.bps >= 1 ? formatEta((total - downloaded) / live.bps) : null,
      ]
        .filter(Boolean)
        .join(" · ");
  return (
    <Row>
      <div className="flex min-w-0 flex-1 items-center gap-3 py-2 pl-2.5">
        <Glyph r={r} />
        <div className="min-w-0 flex-1">
          <div className="flex items-baseline gap-2">
            <span className="truncate text-13 font-medium" title={name}>
              {name}
            </span>
            {!isQueued && pct !== null && <span className="ml-auto shrink-0 text-11 text-muted-foreground tabular-nums">{t(`%${pct}`, `${pct}%`)}</span>}
          </div>
          {!isQueued && <Bar pct={pct} busy={pct === null} className="mt-1.5 h-[3px]" label={t(`${name} ilerlemesi`, `${name} progress`)} />}
          <div className="mt-1 truncate text-11 text-muted-foreground tabular-nums">{meta}</div>
        </div>
      </div>
      {isQueued ? (
        <RowAction label={t(`${name}: şimdi başlat`, `${name}: start now`)} onClick={() => engine.resume(r.id)}>
          <Play />
        </RowAction>
      ) : (
        <RowAction label={t(`${name}: duraklat`, `${name}: pause`)} onClick={() => engine.pause(r.id)}>
          <Pause />
        </RowAction>
      )}
    </Row>
  );
}

function RecentRow({ r }: { r: Record }) {
  const name = displayName(r);
  const when = ago(r.finished_at ?? r.updated_at);
  if (r.status === "done") {
    const badge = r.missing ? <FileQuestion className="size-3.5 text-muted-foreground" aria-hidden /> : <CheckCircle2 className="size-3.5 text-success" aria-hidden />;
    return (
      <Row>
        <button
          type="button"
          disabled={r.missing}
          onClick={() => engine.panelOpenFile(r.id)}
          className="flex min-w-0 flex-1 items-center gap-3 rounded-xl py-2 pl-2.5 text-left focus-visible:outline-none disabled:cursor-default"
          title={r.missing ? t("Dosya diskte yok", "File is not on disk") : t("Aç", "Open")}
        >
          <Glyph r={r} badge={badge} />
          <div className="min-w-0 flex-1">
            <div className={cn("truncate text-13 font-medium", r.missing && "text-muted-foreground")}>{name}</div>
            <div className="mt-0.5 truncate text-11 text-muted-foreground tabular-nums">
              {r.missing ? t("Dosya taşınmış ya da silinmiş", "File was moved or deleted") : [r.size ? formatBytes(r.size) : null, when].filter(Boolean).join(" · ")}
            </div>
          </div>
        </button>
        {!r.missing && (
          <RowAction label={t(`${name}: klasörde göster`, `${name}: show in Finder`)} onClick={() => engine.panelReveal(r.id)}>
            <FolderOpen />
          </RowAction>
        )}
      </Row>
    );
  }
  const failed = r.status === "failed";
  const pct = pctOf(r.downloaded, r.size);
  const why = failed ? (explanationOf(r.error_code)?.title ?? r.error ?? t("Başarısız", "Failed")) : pct !== null ? t(`Duraklatıldı · %${pct}`, `Paused · ${pct}%`) : t("Duraklatıldı", "Paused");
  return (
    <Row>
      <button
        type="button"
        onClick={() => engine.panelOpenMain()}
        className="flex min-w-0 flex-1 items-center gap-3 rounded-xl py-2 pl-2.5 text-left focus-visible:outline-none"
        title={t("Akış'ta aç", "Open in Akış")}
      >
        <Glyph r={r} badge={failed ? <TriangleAlert className="size-3.5 text-destructive" aria-hidden /> : <Pause className="size-3 text-muted-foreground" aria-hidden />} />
        <div className="min-w-0 flex-1">
          <div className="truncate text-13 font-medium">{name}</div>
          <div className={cn("mt-0.5 truncate text-11 tabular-nums", failed ? "text-destructive" : "text-muted-foreground")}>
            {why} · {when}
          </div>
        </div>
      </button>
      <RowAction label={failed ? t(`${name}: yeniden dene`, `${name}: retry`) : t(`${name}: sürdür`, `${name}: resume`)} onClick={() => engine.resume(r.id)}>
        {failed ? <RotateCw /> : <Play />}
      </RowAction>
    </Row>
  );
}

/** Satırın sağındaki eylem: üzerine gelince ya da klavyeyle odaklanınca görünür. */
function RowAction({ label, onClick, children }: { label: string; onClick: () => void; children: ReactNode }) {
  return (
    <button
      type="button"
      aria-label={label}
      title={label.split(": ").pop()}
      onClick={onClick}
      className="mr-1.5 grid size-7 shrink-0 place-items-center rounded-lg text-muted-foreground opacity-0 transition-[opacity,background-color,color] group-hover:opacity-100 hover:bg-foreground/[0.08] hover:text-foreground focus-visible:opacity-100 focus-visible:ring-2 focus-visible:ring-ring focus-visible:outline-none [&_svg]:size-[15px]"
    >
      {children}
    </button>
  );
}

function IconButton({ label, onClick, children }: { label: string; onClick: () => void; children: ReactNode }) {
  return (
    <button
      type="button"
      aria-label={label}
      title={label}
      onClick={onClick}
      className="grid size-7 place-items-center rounded-lg text-muted-foreground transition-colors hover:bg-foreground/[0.07] hover:text-foreground focus-visible:ring-2 focus-visible:ring-ring focus-visible:outline-none [&_svg]:size-4"
    >
      {children}
    </button>
  );
}

function Empty() {
  return (
    <div className="flex h-full flex-col items-center justify-center gap-3 pb-10 text-center">
      <span className="grid size-12 place-items-center rounded-2xl bg-foreground/[0.05] text-muted-foreground" aria-hidden>
        <ArrowDownToLine className="size-5" strokeWidth={1.8} />
      </span>
      <div>
        <p className="text-13 font-medium">{t("Henüz indirme yok", "No downloads yet")}</p>
        <p className="mt-1 text-11h text-muted-foreground">{t("Bağlantı eklemek için Akış'ı açın.", "Open Akış to add a link.")}</p>
      </div>
      <button
        type="button"
        onClick={() => engine.panelOpenMain()}
        className="h-8 rounded-lg bg-primary px-3.5 text-12 font-medium text-primary-foreground transition-colors hover:bg-primary/90 focus-visible:ring-2 focus-visible:ring-ring focus-visible:outline-none"
      >
        {t("Akış'ı aç", "Open Akış")}
      </button>
    </div>
  );
}
