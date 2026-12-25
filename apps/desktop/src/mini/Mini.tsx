import { progressBatch } from "@/lib/progress";
import { useCallback, useEffect, useMemo, useRef, useState, type ReactNode } from "react";
import { AnimatePresence, motion } from "motion/react";
import { AppWindow, Pause, Play, X } from "lucide-react";
import { engine, type MiniSnapshot, type Record, type Stage, type TorrentBrief } from "@/lib/engine";
import { busyText, displayName, itemsText } from "@/lib/view";
import { cn, formatBytes, formatEta, formatSpeed } from "@/lib/utils";
import { plural, t } from "@/lib/i18n";

type Live = { downloaded: number; total: number | null; bps: number; stage?: Stage; items?: [number, number] };

/** İndirme ile torrent aynı satırda gösterilir. */
type Item = {
  key: string;
  name: string;
  state: "running" | "queued" | "paused";
  done: number;
  total: number | null;
  bps: number;
  stage?: Stage;
  items?: [number, number];
  toggle: () => Promise<unknown>;
};

const EMPTY: MiniSnapshot = { active: [], active_total: 0, paused: [], torrents: [] };

function fromRecord(r: Record, live?: Live): Item {
  const running = r.status === "running";
  return {
    key: `d${r.id}`,
    name: displayName(r),
    state: running ? "running" : r.status === "queued" ? "queued" : "paused",
    done: (running ? live?.downloaded : undefined) ?? r.downloaded,
    total: live?.total ?? r.size,
    stage: running ? live?.stage : undefined,
    items: running ? live?.items : undefined,
    bps: running ? (live?.bps ?? 0) : 0,
    toggle: () => (running ? engine.pause(r.id) : engine.resume(r.id)),
  };
}

function fromTorrent(x: TorrentBrief): Item {
  const running = x.state === "downloading";
  return {
    key: `t${x.id}`,
    name: x.name,
    state: running ? "running" : "paused",
    done: x.done,
    total: x.total || null,
    bps: running ? x.bps : 0,
    toggle: () => engine.torrentSetState(x.id, running ? "paused" : "downloading"),
  };
}

const ORDER = { running: 0, queued: 1, paused: 2 } as const;

/**
 * Mini pencere (P01, `mini.rs`): her zaman üstte, süren indirmelerin adı, hızı ve ilerlemesi.
 * Yüksekliği içeriğe uyar; her yerinden sürüklenir. İndirmeler olaylarla, torrentler saniyede bir
 * okunarak güncellenir.
 */
export function Mini() {
  const [snap, setSnap] = useState<MiniSnapshot>(EMPTY);
  const [live, setLive] = useState<Map<number, Live>>(() => new Map());
  const [loaded, setLoaded] = useState(false);
  const known = useRef(new Set<number>());
  const timer = useRef<number | undefined>(undefined);
  const head = useRef<HTMLElement>(null);
  const list = useRef<HTMLDivElement>(null);

  const load = useCallback(async () => {
    const s = await engine.miniSnapshot();
    known.current = new Set(s.active.map((r) => r.id));
    setSnap(s);
    setLoaded(true);
    setLive((m) => {
      const n = new Map<number, Live>();
      for (const r of s.active) {
        const v = m.get(r.id);
        if (v && r.status === "running") n.set(r.id, v);
      }
      return n;
    });
  }, []);

  // Durum olayları art arda gelir; tek okumada toplanır.
  const reload = useCallback(() => {
    if (timer.current !== undefined) return;
    timer.current = window.setTimeout(() => {
      timer.current = undefined;
      void load().catch(() => {});
    }, 200);
  }, [load]);

  useEffect(() => {
    void load().catch(() => {});
    const progress = progressBatch((batch) =>
      setLive((m) => {
        const n = new Map(m);
        for (const e of batch.values()) n.set(e.id, { downloaded: e.downloaded, total: e.total, bps: e.bps, stage: e.detail?.stage, items: e.detail?.items });
        return n;
      }),
    );
    const sub = engine.onEvent((e) => {
      if (e.kind === "progress") {
        if (!known.current.has(e.id)) return reload();
        progress.push(e);
      } else if (e.kind === "updated" || e.kind === "removed" || e.kind === "resync") {
        reload();
      }
    });
    return () => {
      progress.stop();
      void sub.then((f) => f());
      window.clearTimeout(timer.current);
      timer.current = undefined;
    };
  }, [load, reload]);

  // Torrentler olay yollamaz: inen varken saniyede bir, yokken seyrek bakılır.
  const torrentLive = snap.torrents.some((x) => x.state === "downloading");
  useEffect(() => {
    const id = window.setInterval(() => document.hidden || reload(), torrentLive ? 1000 : 4000);
    return () => window.clearInterval(id);
  }, [reload, torrentLive]);

  // Pencere içeriğin boyuna uyar; sığmayan liste kendi içinde kayar.
  useEffect(() => {
    if (!loaded || !head.current || !list.current) return;
    const fit = () => void engine.miniFit((head.current?.offsetHeight ?? 0) + (list.current?.offsetHeight ?? 0)).catch(() => {});
    const ro = new ResizeObserver(fit);
    ro.observe(head.current);
    ro.observe(list.current);
    return () => ro.disconnect();
  }, [loaded]);

  const items = useMemo(
    () =>
      [...snap.active.map((r) => fromRecord(r, live.get(r.id))), ...snap.torrents.map(fromTorrent), ...snap.paused.map((r) => fromRecord(r))].sort(
        (a, b) => ORDER[a.state] - ORDER[b.state],
      ),
    [snap, live],
  );
  const running = items.filter((x) => x.state === "running");
  const more = Math.max(0, snap.active_total - snap.active.length);
  const queued = items.filter((x) => x.state === "queued").length + more;
  const bps = running.reduce((s, x) => s + x.bps, 0);

  const sub = [
    running.length > 0 && t(`${running.length} sürüyor`, `${running.length} downloading`),
    queued > 0 && t(`${queued} sırada`, `${queued} queued`),
  ]
    .filter(Boolean)
    .join(" · ");

  const pauseAll = () => {
    void engine.pauseAll().catch(() => {});
    for (const x of snap.torrents) if (x.state === "downloading") void engine.torrentSetState(x.id, "paused").then(reload, () => {});
  };

  return (
    <main
      aria-label={t("Akış mini pencere", "Akış mini window")}
      className="flex h-screen w-screen flex-col overflow-hidden bg-background text-foreground select-none"
    >
      <header ref={head} data-tauri-drag-region className="flex h-14 shrink-0 items-center gap-1 pr-2 pl-3.5">
        <div data-tauri-drag-region className="min-w-0 flex-1">
          <p data-tauri-drag-region className={cn("truncate text-15 leading-tight font-semibold tracking-tight tabular-nums", running.length === 0 && "text-muted-foreground")}>
            {running.length > 0 ? formatSpeed(bps) : t("Boşta", "Idle")}
          </p>
          <p data-tauri-drag-region role="status" className="mt-0.5 truncate text-11 leading-tight text-muted-foreground tabular-nums">
            {sub || (loaded ? t("Süren indirme yok", "Nothing downloading") : "\u00a0")}
          </p>
        </div>
        {running.length > 0 && (
          <IconButton label={t("Tümünü durdur", "Pause all")} onClick={pauseAll}>
            <Pause />
          </IconButton>
        )}
        <IconButton label={t("Akış'ı aç", "Open Akış")} onClick={() => void engine.panelOpenMain()}>
          <AppWindow />
        </IconButton>
        <IconButton label={t("Mini pencereyi kapat", "Close mini window")} onClick={() => void engine.miniClose()}>
          <X />
        </IconButton>
      </header>

      <div className="min-h-0 flex-1 overflow-y-auto [scrollbar-width:thin]">
        <div ref={list}>
          {items.length > 0 && (
            <ul aria-label={t("İndirmeler", "Downloads")} className="flex flex-col px-1.5 pb-1.5">
              <AnimatePresence initial={false}>
                {items.map((x) => (
                  <Row key={x.key} x={x} onToggle={() => void x.toggle().then(reload, reload)} />
                ))}
              </AnimatePresence>
            </ul>
          )}
          {more > 0 && (
            <button
              type="button"
              onClick={() => void engine.panelOpenMain()}
              className="mb-1.5 flex h-7 w-full items-center justify-center text-11 text-muted-foreground transition-colors outline-none hover:text-foreground focus-visible:text-foreground focus-visible:underline"
            >
              {t(`${more} indirme daha`, `${more} more ${plural(more, "", "download", "downloads")}`)}
            </button>
          )}
        </div>
      </div>
    </main>
  );
}

function Row({ x, onToggle }: { x: Item; onToggle: () => void }) {
  const pct = x.total && x.total > 0 ? Math.min(100, Math.floor((x.done * 100) / x.total)) : null;
  const running = x.state === "running";
  const left = running && x.bps > 0 && x.total ? (x.total - x.done) / x.bps : 0;
  const meta = running
    ? busyText(x.stage) ?? [itemsText(x.items) ?? (x.total ? formatBytes(x.total) : formatBytes(x.done)), x.bps > 0 && formatSpeed(x.bps), left >= 1 && formatEta(left)].filter(Boolean).join(" · ")
    : [x.state === "queued" ? t("Sırada", "Queued") : t("Duraklatıldı", "Paused"), x.total && formatBytes(x.total)].filter(Boolean).join(" · ");
  const label = running ? t(`${x.name}: duraklat`, `${x.name}: pause`) : x.state === "queued" ? t(`${x.name}: şimdi başlat`, `${x.name}: start now`) : t(`${x.name}: sürdür`, `${x.name}: resume`);
  return (
    <motion.li
      layout="position"
      initial={{ opacity: 0 }}
      animate={{ opacity: 1 }}
      exit={{ opacity: 0 }}
      transition={{ duration: 0.16, ease: "easeOut" }}
      onDoubleClick={() => void engine.panelOpenMain()}
      className="group relative flex items-center rounded-lg transition-colors hover:bg-foreground/[0.045] focus-within:bg-foreground/[0.045]"
    >
      <div data-tauri-drag-region className={cn("min-w-0 flex-1 px-2 py-1.5", !running && "opacity-65")}>
        <div className="pointer-events-none flex items-baseline gap-2">
          <span className="truncate text-12 font-medium">{x.name}</span>
          {pct !== null && x.state !== "queued" && <span className="ml-auto shrink-0 text-11 text-muted-foreground tabular-nums">{t(`%${pct}`, `${pct}%`)}</span>}
        </div>
        {x.state !== "queued" && (
          <div
            role="progressbar"
            aria-label={t(`${x.name} ilerlemesi`, `${x.name} progress`)}
            aria-valuemin={0}
            aria-valuemax={100}
            aria-valuenow={pct ?? undefined}
            className="pointer-events-none mt-1 h-[3px] overflow-hidden rounded-full bg-foreground/[0.08]"
          >
            <div
              className={cn("h-full rounded-full", running ? "bg-primary" : "bg-foreground/25", pct === null && running && "opacity-50")}
              style={{ width: `${pct ?? (running ? 100 : 0)}%` }}
            />
          </div>
        )}
        <div className="pointer-events-none mt-1 truncate text-10h text-muted-foreground tabular-nums">{meta}</div>
      </div>
      <button
        type="button"
        aria-label={label}
        title={label.split(": ").pop()}
        onClick={onToggle}
        onDoubleClick={(e) => e.stopPropagation()}
        className="mr-1 grid size-7 shrink-0 place-items-center rounded-lg text-muted-foreground transition-colors outline-none hover:bg-foreground/[0.08] hover:text-foreground focus-visible:ring-2 focus-visible:ring-ring [&_svg]:size-3.5"
      >
        {running ? <Pause aria-hidden /> : <Play aria-hidden />}
      </button>
    </motion.li>
  );
}

function IconButton({ label, onClick, children }: { label: string; onClick: () => void; children: ReactNode }) {
  return (
    <button
      type="button"
      aria-label={label}
      title={label}
      onClick={onClick}
      className="grid size-7 shrink-0 place-items-center rounded-lg text-muted-foreground transition-colors outline-none hover:bg-foreground/[0.07] hover:text-foreground focus-visible:ring-2 focus-visible:ring-ring [&_svg]:size-[15px]"
    >
      {children}
    </button>
  );
}
