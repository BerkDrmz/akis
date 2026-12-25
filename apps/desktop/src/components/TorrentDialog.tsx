import { useCallback, useEffect, useMemo, useState } from "react";
import {
  Copy,
  FileUp,
  FolderOpen,
  Magnet,
  Pause,
  Play,
  Plus,
  Radio,
  RefreshCw,
  Rss,
  Shield,
  ShieldCheck,
  Trash2,
} from "lucide-react";
import { Button } from "@/components/ui/button";
import { area, Dialog, field } from "@/components/ui/dialog";
import {
  engine,
  errorText,
  type FilePriority,
  type PortMapStatus,
  type RssMatchMode,
  type RssState,
  type TorrentRecord,
  type TorrentSettings,
  type TorrentWatchStatus,
} from "@/lib/engine";
import { t } from "@/lib/i18n";
import { isPlayable, torrentExtraApi } from "@/lib/engineExtra";
import { cn, formatBytes, formatSpeed } from "@/lib/utils";

type MainTab = "torrents" | "rss" | "settings";
type DetailTab = "files" | "peers" | "trackers" | "pieces" | "general";

function splitStemExt(name: string): [string, string] {
  const dot = name.lastIndexOf(".");
  if (dot <= 0) return [name, ""];
  return [name.slice(0, dot), name.slice(dot + 1)];
}

/**
 * BitTorrent çalışma alanı (K01–K06, K08):
 * - Magnet & `.torrent` ekleme, dış klasörsüz, var olan dosyalar, sıralı indirme.
 * - 5 sekme: Dosyalar (sonradan seçim + ad/uzantı ayrı yeniden adlandırma), Eşler, Tracker'lar, Parçalar haritası, Genel.
 * - RSS kuralları (joker/regex, bölüm aralıkları 1x5-8 / S01E05, tekilleştirme, kural klasörü, duraklatılmış ekleme).
 * - Ayarlar & Güvenlik (paylaşım oranı/süresi, ≥ 16 KB/s gönderme sınırı, IP blocklist, gelen/UPnP/uTP/DHT/LPD, SOCKS5, bağdaştırıcı).
 */
export function TorrentDialog({
  initialMagnet,
  initialFile,
  onClose,
}: {
  initialMagnet?: string;
  /** Pencereye bırakılan .torrent dosyası; onaylanınca eklenir. */
  initialFile?: string;
  onClose: () => void;
}) {
  const [droppedFile, setDroppedFile] = useState(initialFile ?? null);
  const [mainTab, setMainTab] = useState<MainTab>("torrents");
  const [detailTab, setDetailTab] = useState<DetailTab>("files");
  const [list, setList] = useState<TorrentRecord[]>([]);
  const [selectedId, setSelectedId] = useState<number | null>(null);
  const [cfg, setCfg] = useState<TorrentSettings | null>(null);
  const [rss, setRss] = useState<RssState>({ feeds: [], rules: [] });

  // Ekleme formu (K01)
  const [magnetInput, setMagnetInput] = useState(initialMagnet ?? "");
  const [saveDir, setSaveDir] = useState("");
  const [noOuterFolder, setNoOuterFolder] = useState(false);
  const [useExisting, setUseExisting] = useState(false);
  const [sequentialNew, setSequentialNew] = useState(false);
  const [newTracker, setNewTracker] = useState("");
  const [renaming, setRenaming] = useState<{ idx: number; stem: string; ext: string } | null>(null);

  // RSS formu (K04)
  const [feedName, setFeedName] = useState("");
  const [feedUrl, setFeedUrl] = useState("");
  const [ruleName, setRuleName] = useState("");
  const [ruleInclude, setRuleInclude] = useState("");
  const [ruleExclude, setRuleExclude] = useState("");
  const [ruleMode, setRuleMode] = useState<RssMatchMode>("wildcard");
  const [ruleEpisodes, setRuleEpisodes] = useState("");
  const [ruleDedupe, setRuleDedupe] = useState(true);
  const [rulePaused, setRulePaused] = useState(false);
  const [ruleDir, setRuleDir] = useState("");

  const [portStatus, setPortStatus] = useState<PortMapStatus | null>(null);
  const [watch, setWatch] = useState<TorrentWatchStatus | null>(null);
  const [interfaces, setInterfaces] = useState<string[]>([]);
  const [busy, setBusy] = useState(false);
  const [info, setInfo] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);

  const reload = useCallback(async () => {
    try {
      const [ts, s, r] = await Promise.all([
        engine.torrentList(),
        engine.torrentSettings(),
        engine.torrentRssState(),
      ]);
      setList(ts);
      setCfg(s);
      setRss(r);
      setSelectedId((prev) => (prev && ts.some((x) => x.id === prev) ? prev : ts[0]?.id ?? null));
    } catch (e) {
      setError(errorText(e));
    }
  }, []);

  useEffect(() => {
    void reload();
  }, [reload]);

  useEffect(() => {
    engine.interfaces().then(setInterfaces).catch(() => setInterfaces([]));
  }, []);

  // Motor çalışırken ilerleme, hız ve eşler her saniye tazelenir.
  useEffect(() => {
    const timer = setInterval(() => {
      if (document.hidden) return;
      engine
        .torrentList()
        .then(setList)
        .catch(() => {});
      engine
        .torrentPortStatus()
        .then(setPortStatus)
        .catch(() => {});
      engine
        .torrentWatchStatus()
        .then(setWatch)
        .catch(() => {});
    }, 1000);
    return () => clearInterval(timer);
  }, []);

  const stateText = (tor: TorrentRecord): string => {
    if (tor.state === "downloading" && tor.piece_count === 0) return t("Üst veri aranıyor", "Fetching metadata");
    switch (tor.state) {
      case "downloading":
        return t("İndiriliyor", "Downloading");
      case "seeding":
        return t("Paylaşılıyor", "Seeding");
      case "paused":
        return t("Duraklatıldı", "Paused");
      case "checking":
        return t("Denetleniyor", "Checking");
      case "done":
        return t("Bitti", "Done");
      default:
        return t("Hata", "Error");
    }
  };

  const active = useMemo(() => list.find((x) => x.id === selectedId) ?? null, [list, selectedId]);

  const addMagnet = async (e: React.FormEvent) => {
    e.preventDefault();
    if (!magnetInput.trim()) return;
    setError(null);
    setInfo(null);
    try {
      const rec = await engine.torrentAddMagnet(magnetInput.trim(), {
        save_dir: saveDir.trim() || null,
        no_outer_folder: noOuterFolder,
        use_existing_files: useExisting,
        sequential: sequentialNew,
      });
      setMagnetInput("");
      setSelectedId(rec.id);
      setInfo(t(`"${rec.name}" eklendi.`, `Added "${rec.name}".`));
      await reload();
    } catch (err) {
      setError(errorText(err));
    }
  };

  const addTorrentFile = async () => {
    const picked = await engine.torrentPickFile();
    if (picked) await addTorrentPath(picked);
  };

  const addTorrentPath = async (picked: string) => {
    setError(null);
    setInfo(null);
    try {
      const rec = await engine.torrentAddFile(picked, {
        save_dir: saveDir.trim() || null,
        no_outer_folder: noOuterFolder,
        use_existing_files: useExisting,
        sequential: sequentialNew,
      });
      setSelectedId(rec.id);
      setInfo(t(`"${rec.name}" eklendi.`, `Added "${rec.name}".`));
      await reload();
    } catch (err) {
      setError(errorText(err));
    }
  };

  const updateRec = (updated: TorrentRecord) => {
    setList((prev) => prev.map((x) => (x.id === updated.id ? updated : x)));
  };

  const toggleFile = async (rec: TorrentRecord, idx: number) => {
    const next = rec.files
      .filter((f) => (f.index === idx ? !f.selected : f.selected))
      .map((f) => f.index);
    try {
      updateRec(await engine.torrentSetFiles(rec.id, next));
    } catch (e) {
      setError(errorText(e));
    }
  };

  const watchFile = async (rec: TorrentRecord, idx: number) => {
    setError(null);
    setInfo(null);
    try {
      await torrentExtraApi.watch(rec.id, idx);
      setInfo(
        t(
          "Oynatıcıda açılıyor. Dosya hâlâ iniyorsa, inmemiş yerde kısa süre bekler.",
          "Opening in your player. If the file is still downloading, it pauses briefly where data has not arrived yet.",
        ),
      );
      await reload();
    } catch (e) {
      setError(errorText(e));
    }
  };

  const copyStreamUrl = async (rec: TorrentRecord, idx: number) => {
    setError(null);
    try {
      await engine.clipboardWrite(await torrentExtraApi.streamUrl(rec.id, idx));
      setInfo(t("Akış adresi kopyalandı; oynatıcıda ağ adresi olarak açın.", "Stream address copied; open it in your player as a network URL."));
    } catch (e) {
      setError(errorText(e));
    }
  };

  const setPriority = async (rec: TorrentRecord, idx: number, priority: FilePriority) => {
    try {
      updateRec(await engine.torrentSetFilePriority(rec.id, [idx], priority));
    } catch (e) {
      setError(errorText(e));
    }
  };

  const submitRename = async (rec: TorrentRecord) => {
    if (!renaming) return;
    try {
      updateRec(await engine.torrentRenameFile(rec.id, renaming.idx, renaming.stem, renaming.ext));
      setRenaming(null);
    } catch (e) {
      setError(errorText(e));
    }
  };

  const saveCfg = async (next: TorrentSettings) => {
    setError(null);
    setCfg(next);
    try {
      setCfg(await engine.setTorrentSettings(next));
    } catch (e) {
      setError(errorText(e));
      // Kabul edilmeyen ayar ekranda kalmasın.
      engine.torrentSettings().then(setCfg, () => {});
    }
  };

  const addFeed = async (e: React.FormEvent) => {
    e.preventDefault();
    if (!feedUrl.trim()) return;
    try {
      setRss(
        await engine.torrentRssSaveFeed({
          id: `f-${Date.now()}`,
          name: feedName.trim() || feedUrl.trim(),
          url: feedUrl.trim(),
          enabled: true,
          last_checked: null,
          last_error: null,
        }),
      );
      setFeedName("");
      setFeedUrl("");
    } catch (err) {
      setError(errorText(err));
    }
  };

  const addRule = async (e: React.FormEvent) => {
    e.preventDefault();
    if (!ruleName.trim() && !ruleInclude.trim()) return;
    try {
      setRss(
        await engine.torrentRssSaveRule({
          id: `r-${Date.now()}`,
          name: ruleName.trim() || ruleInclude.trim(),
          enabled: true,
          include: ruleInclude.trim(),
          exclude: ruleExclude.trim(),
          mode: ruleMode,
          episode_filter: ruleEpisodes.trim() || null,
          dedupe_episodes: ruleDedupe,
          save_dir: ruleDir.trim() || null,
          add_paused: rulePaused,
          feed_ids: [],
          seen_keys: [],
        }),
      );
      setRuleName("");
      setRuleInclude("");
      setRuleExclude("");
      setRuleEpisodes("");
      setRuleDir("");
    } catch (err) {
      setError(errorText(err));
    }
  };

  const pollRss = async () => {
    setBusy(true);
    setError(null);
    try {
      const sum = await engine.torrentRssPoll();
      setInfo(
        t(
          `${sum.checked_feeds} besleme tarandı, ${sum.added_torrents} yeni torrent eklendi.`,
          `Polled ${sum.checked_feeds} feeds, added ${sum.added_torrents} new torrents.`,
        ),
      );
      if (sum.errors.length > 0) setError(sum.errors.join("\n"));
      await reload();
    } catch (e) {
      setError(errorText(e));
    } finally {
      setBusy(false);
    }
  };

  return (
    <Dialog
      title={t("BitTorrent ve RSS", "BitTorrent & RSS")}
      onClose={onClose}
      className="flex h-[86vh] w-[92vw] max-w-[1040px] flex-col"
    >
      {/* Ana sekmeler */}
      <div role="tablist" className="mb-3 flex gap-1 rounded-lg bg-muted p-1 text-xs">
        {(
          [
            ["torrents", t("Torrentler", "Torrents"), Magnet],
            ["rss", t("RSS Kuralları", "RSS Rules"), Rss],
            ["settings", t("Ayarlar ve Güvenlik", "Settings & Security"), Shield],
          ] as const
        ).map(([id, label, Icon]) => (
          <button
            key={id}
            type="button"
            role="tab"
            aria-selected={mainTab === id}
            onClick={() => setMainTab(id)}
            className={cn(
              "flex-1 rounded-md px-3 py-1.5 font-medium transition-colors",
              mainTab === id ? "bg-secili text-foreground shadow-sm" : "text-muted-foreground hover:text-foreground",
            )}
          >
            <Icon className="mr-1.5 inline h-3.5 w-3.5" />
            {label}
          </button>
        ))}
      </div>

      {error && <p className="mb-2 rounded-md border border-destructive/40 bg-destructive/10 px-3 py-1.5 text-xs text-destructive">{error}</p>}
      {info && <p className="mb-2 rounded-md border border-emerald-500/40 bg-emerald-500/10 px-3 py-1.5 text-xs text-emerald-700 dark:text-emerald-300">{info}</p>}

      {mainTab === "torrents" && (
        <div className="flex min-h-0 flex-1 flex-col gap-3">
          {droppedFile && (
            <div role="status" className="flex flex-wrap items-center gap-2 rounded-lg border border-primary/40 bg-primary/5 p-2.5 text-xs">
              <span className="min-w-0 flex-1 truncate" title={droppedFile}>
                {t("Bırakılan dosya:", "Dropped file:")} <span className="font-medium">{droppedFile.split(/[\\/]/).pop()}</span>
              </span>
              <Button size="sm" type="button" onClick={() => (setDroppedFile(null), void addTorrentPath(droppedFile))}>
                <Plus className="h-3.5 w-3.5" />
                {t("Ekle", "Add")}
              </Button>
              <Button size="sm" variant="ghost" type="button" onClick={() => setDroppedFile(null)}>
                {t("Vazgeç", "Cancel")}
              </Button>
            </div>
          )}
          {/* Magnet / .torrent ekleme çubuğu (K01) */}
          <form onSubmit={addMagnet} className="grid gap-2 rounded-lg border border-border/80 bg-muted/20 p-2.5 text-xs">
            <div className="flex flex-wrap items-center gap-2">
              <input
                type="text"
                value={magnetInput}
                onChange={(e) => setMagnetInput(e.target.value)}
                placeholder={t("magnet:? bağlantısı yapıştırın…", "Paste a magnet:? link…")}
                className={cn(field, "h-8 min-w-[240px] flex-1 px-2 text-xs")}
              />
              <Button size="sm" type="submit" disabled={!magnetInput.trim()}>
                <Plus className="h-3.5 w-3.5" />
                {t("Magnet ekle", "Add magnet")}
              </Button>
              <Button size="sm" type="button" variant="secondary" onClick={() => void addTorrentFile()}>
                <FileUp className="h-3.5 w-3.5" />
                {t(".torrent aç…", "Open .torrent…")}
              </Button>
            </div>
            <div className="flex flex-wrap items-center gap-3">
              <div className="flex items-center gap-1">
                <input
                  type="text"
                  value={saveDir}
                  onChange={(e) => setSaveDir(e.target.value)}
                  placeholder={t("Varsayılan indirme klasörü", "Default download folder")}
                  className={cn(field, "h-7 w-52 px-2 text-xs")}
                />
                <Button
                  size="sm"
                  type="button"
                  variant="secondary"
                  onClick={async () => {
                    const p = await engine.pickFolder(saveDir || null);
                    if (p) setSaveDir(p);
                  }}
                >
                  <FolderOpen className="h-3.5 w-3.5" />
                </Button>
              </div>
              <label className="inline-flex items-center gap-1.5">
                <input type="checkbox" checked={noOuterFolder} onChange={(e) => setNoOuterFolder(e.target.checked)} />
                {t("Dış klasör oluşturma", "No outer folder")}
              </label>
              <label className="inline-flex items-center gap-1.5">
                <input type="checkbox" checked={useExisting} onChange={(e) => setUseExisting(e.target.checked)} />
                {t("Var olan dosyaları kullan", "Use existing files")}
              </label>
              <label className="inline-flex items-center gap-1.5">
                <input type="checkbox" checked={sequentialNew} onChange={(e) => setSequentialNew(e.target.checked)} />
                {t("Sıralı (ilk & son parça önce)", "Sequential (first & last piece first)")}
              </label>
            </div>
          </form>

          {/* Torrent listesi + 5 sekmeli detay (K02, K03) */}
          <div className="grid min-h-0 flex-1 grid-cols-1 gap-3 md:grid-cols-[260px_1fr]">
            <div className="overflow-y-auto rounded-lg border border-border divide-y divide-border/60">
              {list.length === 0 ? (
                <p className="p-4 text-center text-xs text-muted-foreground">
                  {t("Henüz torrent eklenmedi. Motor yalnızca etkin torrent varken çalışır.", "No torrents yet. The engine starts on demand and stops 1 min after idle.")}
                </p>
              ) : (
                list.map((tor) => {
                  const pct = tor.total_size > 0 ? Math.round((tor.downloaded_bytes / tor.total_size) * 100) : 0;
                  const down = tor.down_bps ?? 0;
                  const up = tor.up_bps ?? 0;
                  // Hız ayrı satırda: dar sütunda durum yazısına yapışıp taşıyordu. Aktarım sürerken
                  // satır 0'da da durur, liste zıplamaz.
                  const speeds = [
                    (down > 0 || tor.state === "downloading") && `↓ ${formatSpeed(down)}`,
                    (up > 0 || tor.state === "seeding") && `↑ ${formatSpeed(up)}`,
                  ].filter(Boolean);
                  return (
                    <button
                      key={tor.id}
                      type="button"
                      onClick={() => {
                        setSelectedId(tor.id);
                        setRenaming(null);
                      }}
                      className={cn(
                        "w-full px-3 py-2 text-left text-xs transition-colors hover:bg-muted/40",
                        selectedId === tor.id && "bg-primary/10",
                      )}
                    >
                      <div className="truncate font-medium">{tor.name}</div>
                      <div className="mt-1 flex items-center justify-between gap-2 text-[11px] text-muted-foreground">
                        <span className={cn("truncate", tor.state === "error" && "text-destructive")}>{stateText(tor)}</span>
                        <span className="shrink-0 font-mono tabular-nums">
                          {pct}% · {tor.total_size > 0 ? formatBytes(tor.total_size) : "—"}
                        </span>
                      </div>
                      {speeds.length > 0 && (
                        <div className="mt-0.5 truncate font-mono text-[11px] tabular-nums text-muted-foreground">{speeds.join(" · ")}</div>
                      )}
                    </button>
                  );
                })
              )}
            </div>

            {active ? (
              <div className="flex min-h-0 flex-col rounded-lg border border-border p-3">
                {/* Komut çubuğu (K03) */}
                <div className="flex flex-wrap items-center gap-1.5 border-b border-border/70 pb-2 text-xs">
                  <Button
                    size="sm"
                    variant="secondary"
                    onClick={async () =>
                      updateRec(
                        await engine.torrentSetState(
                          active.id,
                          active.state === "paused" ? "downloading" : "paused",
                        ),
                      )
                    }
                  >
                    {active.state === "paused" ? <Play className="h-3.5 w-3.5" /> : <Pause className="h-3.5 w-3.5" />}
                    {active.state === "paused" ? t("Sürdür", "Resume") : t("Duraklat", "Pause")}
                  </Button>
                  <Button
                    size="sm"
                    variant="secondary"
                    onClick={async () => {
                      try {
                        updateRec(await engine.torrentRecheck(active.id));
                        setInfo(t("Parçalar SHA-1 ile yeniden denetlendi.", "Rechecked pieces with SHA-1."));
                      } catch (e) {
                        setError(errorText(e));
                      }
                    }}
                  >
                    <ShieldCheck className="h-3.5 w-3.5" />
                    {t("Yeniden denetle", "Recheck")}
                  </Button>
                  <Button
                    size="sm"
                    variant="secondary"
                    onClick={async () => {
                      try {
                        updateRec(await engine.torrentReannounce(active.id));
                        setInfo(t("Tracker'lara yeniden duyuruldu.", "Reannounced to trackers."));
                      } catch (e) {
                        setError(errorText(e));
                      }
                    }}
                  >
                    <Radio className="h-3.5 w-3.5" />
                    {t("Yeniden duyur", "Reannounce")}
                  </Button>
                  <Button
                    size="sm"
                    variant="secondary"
                    onClick={async () => {
                      await engine.torrentCopyMagnet(active.id);
                      setInfo(t("Magnet bağlantısı panoya kopyalandı.", "Magnet link copied to clipboard."));
                    }}
                  >
                    <Copy className="h-3.5 w-3.5" />
                    {t("Magnet kopyala", "Copy magnet")}
                  </Button>
                  <label className="ml-auto inline-flex items-center gap-1.5 text-[11px]">
                    <input
                      type="checkbox"
                      checked={active.sequential}
                      onChange={async (e) => updateRec(await engine.torrentSetSequential(active.id, e.target.checked))}
                    />
                    {t("Sıralı", "Sequential")}
                  </label>
                  <Button
                    size="sm"
                    variant="destructive"
                    onClick={async () => {
                      await engine.torrentDelete(active.id, false);
                      await reload();
                    }}
                    title={t("Listeden kaldır (dosyalar korunur)", "Remove from list (keeps files)")}
                  >
                    <Trash2 className="h-3.5 w-3.5" />
                  </Button>
                </div>

                {/* 5 İlerleme Sekmesi (K02) */}
                <div role="tablist" className="my-2 flex gap-1 text-xs">
                  {(
                    [
                      ["files", `${t("Dosyalar", "Files")} (${active.files.filter((f) => !f.pad).length})`],
                      ["peers", `${t("Eşler", "Peers")} (${active.peers.length})`],
                      ["trackers", `${t("Tracker'lar", "Trackers")} (${active.trackers.length})`],
                      ["pieces", `${t("Parçalar", "Pieces")} (${active.piece_count})`],
                      ["general", t("Genel", "General")],
                    ] as const
                  ).map(([id, label]) => (
                    <button
                      key={id}
                      type="button"
                      role="tab"
                      aria-selected={detailTab === id}
                      onClick={() => setDetailTab(id)}
                      className={cn(
                        "rounded-md px-2.5 py-1 font-medium",
                        detailTab === id ? "bg-primary/15 text-primary" : "text-muted-foreground hover:bg-muted",
                      )}
                    >
                      {label}
                    </button>
                  ))}
                </div>

                <div className="min-h-0 flex-1 overflow-y-auto pr-3 text-xs">
                  {detailTab === "files" && (
                    <div className="divide-y divide-border/50">
                      {active.files.length === 0 ? (
                        <p className="py-4 text-center text-muted-foreground">
                          {t("Magnet üst verisi henüz alınmadı.", "Magnet metadata not fetched yet.")}
                        </p>
                      ) : (
                        active.files.filter((f) => !f.pad).map((f) => (
                          <div key={f.index} className="flex flex-wrap items-center gap-2 py-1.5">
                            <input
                              type="checkbox"
                              aria-label={t(`${f.display_name}: indir`, `${f.display_name}: download`)}
                              checked={f.selected}
                              onChange={() => void toggleFile(active, f.index)}
                            />
                            {renaming && renaming.idx === f.index ? (
                              <div className="flex flex-1 items-center gap-1">
                                <input
                                  type="text"
                                  value={renaming.stem}
                                  onChange={(e) => setRenaming({ ...renaming, stem: e.target.value })}
                                  aria-label={t("Dosya adı", "File name")}
                                  className={cn(field, "h-7 flex-1 px-1.5 text-xs")}
                                />
                                <span>.</span>
                                <input
                                  type="text"
                                  value={renaming.ext}
                                  onChange={(e) => setRenaming({ ...renaming, ext: e.target.value })}
                                  aria-label={t("Uzantı", "Extension")}
                                  className={cn(field, "h-7 w-20 px-1.5 text-xs")}
                                />
                                <Button size="sm" onClick={() => void submitRename(active)}>
                                  {t("Kaydet", "Save")}
                                </Button>
                                <Button size="sm" variant="ghost" onClick={() => setRenaming(null)}>
                                  {t("İptal", "Cancel")}
                                </Button>
                              </div>
                            ) : (
                              <>
                                <span className="min-w-0 flex-1 truncate font-medium" title={f.rel_path}>
                                  {f.display_name}
                                </span>
                                <span className="font-mono text-[11px] text-muted-foreground">{formatBytes(f.size)}</span>
                                <select
                                  value={f.priority ?? "normal"}
                                  disabled={!f.selected}
                                  aria-label={t(`${f.display_name}: öncelik`, `${f.display_name}: priority`)}
                                  title={t("Öncelik: yüksekler önce, düşükler en son iner", "Priority: high goes first, low goes last")}
                                  onChange={(e) => void setPriority(active, f.index, e.target.value as FilePriority)}
                                  className={cn(field, "h-7 w-auto px-1.5 text-[11px] disabled:opacity-40", f.priority === "high" && f.selected && "text-primary")}
                                >
                                  <option value="high">{t("Yüksek", "High")}</option>
                                  <option value="normal">Normal</option>
                                  <option value="low">{t("Düşük", "Low")}</option>
                                </select>
                                {isPlayable(f.display_name) && (
                                  <>
                                    <button
                                      type="button"
                                      onClick={() => void watchFile(active, f.index)}
                                      title={t("İnmesini beklemeden oynatıcıda açar", "Opens in a player without waiting for the download")}
                                      className="inline-flex items-center gap-1 font-medium text-primary hover:underline"
                                    >
                                      <Play className="h-3 w-3" aria-hidden />
                                      {t("İzle", "Watch")}
                                    </button>
                                    <button
                                      type="button"
                                      onClick={() => void copyStreamUrl(active, f.index)}
                                      title={t("Başka bir oynatıcıya yapıştırmak için akış adresini kopyalar", "Copies the stream address to paste into another player")}
                                      className="text-muted-foreground hover:text-foreground hover:underline"
                                    >
                                      {t("Adres", "Address")}
                                    </button>
                                  </>
                                )}
                                <button
                                  type="button"
                                  onClick={() => {
                                    const [stem, ext] = splitStemExt(f.display_name);
                                    setRenaming({ idx: f.index, stem, ext });
                                  }}
                                  className="text-muted-foreground hover:text-foreground hover:underline"
                                >
                                  {t("Adlandır", "Rename")}
                                </button>
                              </>
                            )}
                          </div>
                        ))
                      )}
                    </div>
                  )}

                  {detailTab === "peers" && (
                    <div className="divide-y divide-border/50">
                      {active.peers.length === 0 ? (
                        <p className="py-4 text-center text-muted-foreground">{t("Bağlı eş yok.", "No connected peers.")}</p>
                      ) : (
                        active.peers.map((p) => (
                          <div key={`${p.ip}:${p.port}`} className="flex items-center justify-between py-1.5 font-mono">
                            <span>{p.port ? `${p.ip}:${p.port}` : p.ip}</span>
                            <span className="text-muted-foreground">
                              {p.client}
                              {p.transport ? <span className="ml-1.5 text-[10px] uppercase tracking-wide opacity-70">{p.transport}</span> : null}
                            </span>
                            <span className="tabular-nums text-muted-foreground">
                              ↓ {formatSpeed(p.down_bps)} · ↑ {formatSpeed(p.up_bps)}
                            </span>
                            <span>{Math.round(p.progress * 100)}%</span>
                          </div>
                        ))
                      )}
                    </div>
                  )}

                  {detailTab === "trackers" && (
                    <div className="space-y-2">
                      <div className="flex items-center gap-1.5">
                        <input
                          type="text"
                          value={newTracker}
                          onChange={(e) => setNewTracker(e.target.value)}
                          placeholder="https://tracker.example.org/announce"
                          className={cn(field, "h-7 flex-1 px-2 text-xs")}
                        />
                        <Button
                          size="sm"
                          variant="secondary"
                          disabled={!newTracker.trim()}
                          onClick={async () => {
                            try {
                              updateRec(await engine.torrentAddTracker(active.id, newTracker.trim()));
                              setNewTracker("");
                            } catch (e) {
                              setError(errorText(e));
                            }
                          }}
                        >
                          <Plus className="h-3.5 w-3.5" />
                          {t("Tracker ekle", "Add tracker")}
                        </Button>
                      </div>
                      <div className="divide-y divide-border/50">
                        {active.trackers.map((tr) => (
                          <div key={tr.url} className="flex items-center justify-between gap-2 py-1.5">
                            <span className="truncate font-mono">{tr.url}</span>
                            <span className="shrink-0 text-muted-foreground">
                              {tr.status}
                              {tr.seeders != null ? ` · S:${tr.seeders} L:${tr.leechers ?? 0}` : ""}
                            </span>
                          </div>
                        ))}
                      </div>
                    </div>
                  )}

                  {detailTab === "pieces" && (
                    <div className="space-y-2">
                      <p className="text-muted-foreground">
                        {t(
                          `${active.pieces_have.filter(Boolean).length} / ${active.piece_count} parça doğrulandı`,
                          `${active.pieces_have.filter(Boolean).length} / ${active.piece_count} pieces verified`,
                        )}
                      </p>
                      <div className="grid grid-cols-16 gap-0.5 rounded border border-border/60 bg-muted/20 p-2 sm:grid-cols-24">
                        {active.pieces_have.slice(0, 480).map((have, idx) => (
                          <span
                            key={idx}
                            title={`#${idx}`}
                            className={cn("h-2.5 rounded-[2px]", have ? "bg-emerald-500" : "bg-muted-foreground/20")}
                          />
                        ))}
                      </div>
                    </div>
                  )}

                  {detailTab === "general" && (
                    <dl className="grid grid-cols-[130px_1fr] gap-y-1.5">
                      {active.error && (
                        <>
                          <dt className="text-destructive">{t("Hata", "Error")}</dt>
                          <dd className="text-destructive">{active.error}</dd>
                        </>
                      )}
                      <dt className="text-muted-foreground">{t("Durum", "Status")}</dt>
                      <dd>
                        {stateText(active)}
                        {active.private ? ` · ${t("gizli torrent (DHT kapalı)", "private torrent (no DHT)")}` : ""}
                      </dd>
                      {(active.web_seeds?.length ?? 0) > 0 && (
                        <>
                          <dt className="text-muted-foreground">WebSeed</dt>
                          <dd className="break-all font-mono">{active.web_seeds?.join(", ")}</dd>
                        </>
                      )}
                      <dt className="text-muted-foreground">Info Hash (v1)</dt>
                      <dd className="font-mono break-all">{active.info_hash}</dd>
                      {active.info_hash_v2 && (
                        <>
                          <dt className="text-muted-foreground">Info Hash (v2)</dt>
                          <dd className="font-mono break-all">{active.info_hash_v2}</dd>
                        </>
                      )}
                      <dt className="text-muted-foreground">{t("Klasör", "Save folder")}</dt>
                      <dd className="font-mono break-all">{active.save_dir}</dd>
                      <dt className="text-muted-foreground">{t("Oran", "Ratio")}</dt>
                      <dd>
                        {active.downloaded_bytes > 0
                          ? (active.uploaded_bytes / active.downloaded_bytes).toFixed(2)
                          : "0.00"}
                      </dd>
                      <dt className="text-muted-foreground">{t("Paylaşım süresi", "Seeding time")}</dt>
                      <dd>{Math.floor(active.seeding_secs / 60)} dk</dd>
                    </dl>
                  )}
                </div>
              </div>
            ) : (
              <div className="flex items-center justify-center rounded-lg border border-border text-xs text-muted-foreground">
                {t("Ayrıntıları görmek için bir torrent seçin.", "Select a torrent to inspect details.")}
              </div>
            )}
          </div>
        </div>
      )}

      {mainTab === "rss" && (
        <div className="grid min-h-0 flex-1 grid-cols-1 gap-3 overflow-y-auto text-xs md:grid-cols-2">
          <div className="space-y-2.5">
            <div className="flex items-center justify-between">
              <h3 className="font-semibold">{t("RSS Beslemeleri", "RSS Feeds")}</h3>
              <Button size="sm" variant="secondary" disabled={busy} onClick={() => void pollRss()}>
                <RefreshCw className={cn("h-3.5 w-3.5", busy && "animate-spin")} />
                {t("Şimdi tara", "Poll now")}
              </Button>
            </div>
            <form onSubmit={addFeed} className="grid gap-1.5 rounded-md border border-border p-2.5">
              <input
                type="text"
                value={feedName}
                onChange={(e) => setFeedName(e.target.value)}
                placeholder={t("Besleme adı", "Feed name")}
                className={cn(field, "h-7 px-2 text-xs")}
              />
              <div className="flex gap-1.5">
                <input
                  type="text"
                  value={feedUrl}
                  onChange={(e) => setFeedUrl(e.target.value)}
                  placeholder="https://example.org/rss.xml"
                  className={cn(field, "h-7 flex-1 px-2 text-xs")}
                />
                <Button size="sm" type="submit" disabled={!feedUrl.trim()}>
                  {t("Ekle", "Add")}
                </Button>
              </div>
            </form>
            <div className="divide-y divide-border/60 rounded-md border border-border">
              {rss.feeds.map((f) => (
                <div key={f.id} className="flex items-center justify-between gap-2 px-2.5 py-1.5">
                  <div className="min-w-0">
                    <div className="truncate font-medium">{f.name}</div>
                    <div className="truncate text-[11px] text-muted-foreground">{f.url}</div>
                  </div>
                  <button
                    type="button"
                    onClick={async () => setRss(await engine.torrentRssDeleteFeed(f.id))}
                    className="text-muted-foreground hover:text-destructive"
                  >
                    <Trash2 className="h-3.5 w-3.5" />
                  </button>
                </div>
              ))}
            </div>
          </div>

          <div className="space-y-2.5">
            <h3 className="font-semibold">{t("İndirme Kuralları", "Download Rules")}</h3>
            <form onSubmit={addRule} className="grid gap-1.5 rounded-md border border-border p-2.5">
              <div className="grid grid-cols-2 gap-1.5">
                <input
                  type="text"
                  value={ruleName}
                  onChange={(e) => setRuleName(e.target.value)}
                  placeholder={t("Kural adı", "Rule name")}
                  className={cn(field, "h-7 px-2 text-xs")}
                />
                <select
                  value={ruleMode}
                  onChange={(e) => setRuleMode(e.target.value as RssMatchMode)}
                  className={cn(field, "h-7 px-2 text-xs")}
                >
                  <option value="wildcard">{t("Joker (*, ?)", "Wildcard (*, ?)")}</option>
                  <option value="regex">Regex</option>
                </select>
                <input
                  type="text"
                  value={ruleInclude}
                  onChange={(e) => setRuleInclude(e.target.value)}
                  placeholder={t("İçermeli (ör. Belgesel*)", "Must contain (e.g. Show*)")}
                  className={cn(field, "h-7 px-2 text-xs")}
                />
                <input
                  type="text"
                  value={ruleExclude}
                  onChange={(e) => setRuleExclude(e.target.value)}
                  placeholder={t("İçermemeli (ör. *CAM*)", "Must not contain (e.g. *CAM*)")}
                  className={cn(field, "h-7 px-2 text-xs")}
                />
                <input
                  type="text"
                  value={ruleEpisodes}
                  onChange={(e) => setRuleEpisodes(e.target.value)}
                  placeholder={t("Bölümler (ör. 1x5-8, S01E05)", "Episodes (e.g. 1x5-8, S01E05)")}
                  className={cn(field, "h-7 px-2 text-xs")}
                />
                <input
                  type="text"
                  value={ruleDir}
                  onChange={(e) => setRuleDir(e.target.value)}
                  placeholder={t("Kural klasörü (isteğe bağlı)", "Rule folder (optional)")}
                  className={cn(field, "h-7 px-2 text-xs")}
                />
              </div>
              <div className="flex flex-wrap items-center gap-3">
                <label className="inline-flex items-center gap-1">
                  <input type="checkbox" checked={ruleDedupe} onChange={(e) => setRuleDedupe(e.target.checked)} />
                  {t("Her bölümü bir kez al", "Download each episode once")}
                </label>
                <label className="inline-flex items-center gap-1">
                  <input type="checkbox" checked={rulePaused} onChange={(e) => setRulePaused(e.target.checked)} />
                  {t("Başlatmadan ekle", "Add paused")}
                </label>
                <Button size="sm" type="submit" className="ml-auto">
                  {t("Kural ekle", "Add rule")}
                </Button>
              </div>
            </form>
            <div className="divide-y divide-border/60 rounded-md border border-border">
              {rss.rules.map((r) => (
                <div key={r.id} className="flex items-center justify-between gap-2 px-2.5 py-1.5">
                  <div className="min-w-0">
                    <div className="font-medium">{r.name}</div>
                    <div className="text-[11px] text-muted-foreground">
                      +{r.include || "*"} {r.exclude ? `−${r.exclude}` : ""}{" "}
                      {r.episode_filter ? `· ${r.episode_filter}` : ""}
                    </div>
                  </div>
                  <button
                    type="button"
                    onClick={async () => setRss(await engine.torrentRssDeleteRule(r.id))}
                    className="text-muted-foreground hover:text-destructive"
                  >
                    <Trash2 className="h-3.5 w-3.5" />
                  </button>
                </div>
              ))}
            </div>
          </div>
        </div>
      )}

      {mainTab === "settings" && cfg && (
        <div className="grid min-h-0 flex-1 gap-3 overflow-y-auto pr-1 text-xs">
          <div className="grid grid-cols-1 gap-2 rounded-lg border border-border p-3 sm:grid-cols-2">
            <label className="flex items-center gap-2">
              <input
                type="checkbox"
                checked={cfg.seed_after_finish}
                onChange={(e) => void saveCfg({ ...cfg, seed_after_finish: e.target.checked })}
              />
              {t("Bitince paylaşmaya devam et", "Keep seeding after finish")}
            </label>
            <label className="flex items-center gap-2">
              <input
                type="checkbox"
                checked={cfg.save_torrent_links_as_file}
                onChange={(e) => void saveCfg({ ...cfg, save_torrent_links_as_file: e.target.checked })}
              />
              {t(".torrent bağlantılarını normal dosya olarak kaydet", "Save .torrent links as normal files")}
            </label>
            <label className="flex items-center gap-2">
              <input
                type="checkbox"
                checked={cfg.incoming_enabled}
                onChange={(e) => void saveCfg({ ...cfg, incoming_enabled: e.target.checked })}
              />
              {t("Gelen bağlantılara izin ver", "Allow incoming connections")}
            </label>
            <label className="flex items-center gap-2">
              {t("Dinleme portu", "Listening port")}
              <input
                type="number"
                min={1024}
                max={65535}
                defaultValue={cfg.listen_port ?? 6881}
                onBlur={(e) => {
                  const v = Number(e.target.value);
                  if (Number.isInteger(v) && v >= 1024 && v <= 65535 && v !== (cfg.listen_port ?? 6881)) {
                    void saveCfg({ ...cfg, listen_port: v });
                  }
                }}
                className={cn(field, "h-7 w-24 px-2 text-xs")}
              />
            </label>
            <label className="flex items-center gap-2">
              <input
                type="checkbox"
                checked={cfg.upnp_enabled}
                onChange={(e) => void saveCfg({ ...cfg, upnp_enabled: e.target.checked })}
              />
              {t("Yönlendiricide port aç (UPnP / NAT-PMP / PCP)", "Open port on router (UPnP / NAT-PMP / PCP)")}
            </label>
            {cfg.upnp_enabled && (
              <p className="pl-6 text-xs text-muted-foreground" aria-live="polite">
                {portStatus?.active
                  ? `${portStatus.protocol}: ${t("dış port", "external port")} ${portStatus.external_port}${
                      portStatus.external_ip ? ` · ${t("dış adres", "public address")} ${portStatus.external_ip}` : ""
                    }${portStatus.udp ? "" : ` · ${t("yalnızca TCP", "TCP only")}`}`
                  : portStatus?.error
                    ? `${t("Port açılamadı", "Could not open port")}: ${portStatus.error}`
                    : portStatus?.enabled
                      ? t("Yönlendiriciye soruluyor…", "Asking the router…")
                      : t(
                          "Gelen bağlantı açık, proxy kapalı ve bir torrent etkinken çalışır.",
                          "Works while incoming connections are on, no proxy is set and a torrent is active.",
                        )}
              </p>
            )}
            <label className="flex items-center gap-2">
              <input
                type="checkbox"
                checked={cfg.utp_enabled}
                onChange={(e) => void saveCfg({ ...cfg, utp_enabled: e.target.checked })}
              />
              {t("uTP (UDP üstünden, ağı tıkamadan; proxy varken kapalı)", "uTP (over UDP, yields to other traffic; off while a proxy is set)")}
            </label>
            <label className="flex items-center gap-2">
              <input
                type="checkbox"
                checked={cfg.dht_enabled}
                onChange={(e) => void saveCfg({ ...cfg, dht_enabled: e.target.checked })}
              />
              DHT
            </label>
            <label className="flex items-center gap-2">
              <input
                type="checkbox"
                checked={cfg.local_peer_discovery}
                onChange={(e) => void saveCfg({ ...cfg, local_peer_discovery: e.target.checked })}
              />
              {t(
                "Yerel eş keşfi (LPD): yerel ağdaki eşleri duy ve kabul et; kapalıyken LAN eşleri engellenir",
                "Local peer discovery (LPD): hear and accept peers on your LAN; LAN peers are blocked when off",
              )}
            </label>
            <label className="flex items-center gap-2">
              <input
                type="checkbox"
                checked={cfg.announce_local_network}
                onChange={(e) => void saveCfg({ ...cfg, announce_local_network: e.target.checked })}
              />
              {t(
                "Torrentlerimi yerel ağa duyur (yerel eş keşfi ve gelen bağlantı açıkken; gizli torrentler hiç)",
                "Announce my torrents on the LAN (with local discovery and incoming connections on; never private torrents)",
              )}
            </label>
          </div>

          <div className="grid grid-cols-1 gap-2 rounded-lg border border-border p-3 sm:grid-cols-3">
            <label className="grid gap-1">
              <span className="text-muted-foreground">{t("Paylaşım oranı sınırı", "Seed ratio limit")}</span>
              <input
                type="number"
                step="0.1"
                min="0"
                value={cfg.seed_ratio_limit ?? ""}
                onChange={(e) =>
                  void saveCfg({ ...cfg, seed_ratio_limit: e.target.value ? Number(e.target.value) : null })
                }
                className={cn(field, "h-8 px-2 text-xs")}
              />
            </label>
            <label className="grid gap-1">
              <span className="text-muted-foreground">{t("Paylaşım süresi (dk)", "Seed time limit (min)")}</span>
              <input
                type="number"
                min="0"
                value={cfg.seed_minutes_limit ?? ""}
                onChange={(e) =>
                  void saveCfg({ ...cfg, seed_minutes_limit: e.target.value ? Number(e.target.value) : null })
                }
                className={cn(field, "h-8 px-2 text-xs")}
              />
            </label>
            <label className="grid gap-1">
              <span className="text-muted-foreground">{t("Gönderme sınırı (KB/s, en az 16)", "Upload limit (KB/s, min 16)")}</span>
              <input
                type="number"
                min="16"
                value={cfg.global_upload_limit_kib ?? ""}
                onChange={(e) =>
                  void saveCfg({
                    ...cfg,
                    global_upload_limit_kib: e.target.value ? Math.max(16, Number(e.target.value)) : null,
                  })
                }
                className={cn(field, "h-8 px-2 text-xs")}
              />
            </label>
            <label className="grid gap-1">
              <span className="text-muted-foreground">SOCKS5 Proxy</span>
              <input
                type="text"
                value={cfg.socks5_proxy ?? ""}
                onChange={(e) => setCfg({ ...cfg, socks5_proxy: e.target.value || null })}
                onBlur={() => void saveCfg(cfg)}
                placeholder="socks5h://127.0.0.1:1080"
                className={cn(field, "h-8 px-2 text-xs")}
              />
            </label>
            <label className="grid gap-1">
              <span className="text-muted-foreground">{t("Ağ bağdaştırıcısı", "Network adapter")}</span>
              <select
                value={cfg.bind_interface ?? ""}
                onChange={(e) => void saveCfg({ ...cfg, bind_interface: e.target.value || null })}
                className={cn(field, "h-8 px-2 text-xs")}
              >
                <option value="">{t("Genel ağ ayarındaki", "Same as network settings")}</option>
                {[...new Set([...(cfg.bind_interface ? [cfg.bind_interface] : []), ...interfaces])].map((i) => (
                  <option key={i} value={i}>
                    {i}
                  </option>
                ))}
              </select>
              <span className="text-[11px] text-muted-foreground">
                {t(
                  "Eşler, tracker, DHT ve uTP yalnızca bu bağdaştırıcıdan; düşerse torrent trafiği başka yoldan gitmez.",
                  "Peers, trackers, DHT and uTP use only this adapter; if it goes down, torrent traffic takes no other route.",
                )}
              </span>
            </label>
            <div className="grid gap-1">
              <span className="text-muted-foreground">{t("IP engel listesi (P2P / CIDR)", "IP blocklist (P2P / CIDR)")}</span>
              <div className="flex gap-1">
                <input
                  type="text"
                  readOnly
                  value={cfg.blocklist_path ?? t("Seçilmedi", "Not set")}
                  className={cn(field, "h-8 flex-1 px-2 text-[11px] text-muted-foreground")}
                />
                <Button
                  size="sm"
                  variant="secondary"
                  onClick={async () => {
                    const p = await engine.torrentPickBlocklist();
                    if (p) await saveCfg({ ...cfg, blocklist_path: p });
                  }}
                >
                  {t("Seç", "Pick")}
                </Button>
              </div>
            </div>
          </div>

          <div className="grid gap-2 rounded-lg border border-border p-3">
            <div className="flex flex-wrap items-center gap-2">
              <span className="text-muted-foreground">{t("İzlenen klasör", "Watched folder")}</span>
              <span className={cn("min-w-0 flex-1 truncate", !cfg.watch_dir && "text-muted-foreground")} title={cfg.watch_dir ?? undefined}>
                {cfg.watch_dir ?? t("Kapalı", "Off")}
              </span>
              <Button
                size="sm"
                variant="secondary"
                onClick={async () => {
                  const p = await engine.torrentPickWatchDir(cfg.watch_dir ?? null);
                  if (p) await saveCfg({ ...cfg, watch_dir: p });
                }}
              >
                <FolderOpen className="h-3.5 w-3.5" />
                {t("Klasör seç", "Choose folder")}
              </Button>
              {cfg.watch_dir && (
                <Button size="sm" variant="ghost" onClick={() => void saveCfg({ ...cfg, watch_dir: null })}>
                  {t("Kapat", "Turn off")}
                </Button>
              )}
            </div>
            <p className="text-[11px] text-muted-foreground">
              {t(
                "Bu klasöre sonradan attığınız .torrent dosyaları birkaç saniye içinde kendiliğinden eklenir. Klasörde zaten duranlar eklenmez, dosyalarınıza dokunulmaz.",
                "Any .torrent file you put in this folder from now on is added within seconds. Files already there are not added, and your files are left as they are.",
              )}
            </p>
            {cfg.watch_dir && (
              <>
                <label className="flex items-center gap-2">
                  <input
                    type="checkbox"
                    checked={cfg.watch_start_paused ?? false}
                    onChange={(e) => void saveCfg({ ...cfg, watch_start_paused: e.target.checked })}
                  />
                  {t("Duraklatılmış ekle (dosyaları önce ben seçeyim)", "Add paused (let me pick the files first)")}
                </label>
                <div aria-live="polite" className="grid gap-1 text-[11px]">
                  {watch?.dir_error && (
                    <p className="text-destructive">
                      {t("Klasör okunamıyor", "Cannot read the folder")}: {watch.dir_error}
                    </p>
                  )}
                  {!!watch?.added && (
                    <p className="text-muted-foreground">
                      {t(`Bu oturumda ${watch.added} torrent eklendi, son: ${watch.last_added}`, `${watch.added} added this session, latest: ${watch.last_added}`)}
                    </p>
                  )}
                  {watch?.errors.map((e) => (
                    <p key={e.file} className="text-destructive">
                      {t("Eklenemedi", "Could not add")}: {e.file} — {e.invalid ? t("geçerli bir .torrent dosyası değil", "not a valid .torrent file") : e.message}
                    </p>
                  ))}
                </div>
              </>
            )}
          </div>

          <div className="grid gap-1.5 rounded-lg border border-border p-3">
            <span className="text-muted-foreground">{t("Kendi tracker'larınız (satır başına bir tane)", "Custom trackers (one per line)")}</span>
            <textarea
              value={cfg.custom_trackers.join("\n")}
              onChange={(e) =>
                setCfg({
                  ...cfg,
                  custom_trackers: e.target.value
                    .split(/\r?\n/)
                    .map((s) => s.trim())
                    .filter(Boolean),
                })
              }
              onBlur={() => void saveCfg(cfg)}
              className={cn(area, "min-h-[64px] font-mono text-[11px]")}
            />
          </div>
        </div>
      )}
    </Dialog>
  );
}
