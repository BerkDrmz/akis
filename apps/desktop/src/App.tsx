import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { AnimatePresence } from "motion/react";
import { ArrowDownToLine, ArrowDownWideNarrow, ArrowUpNarrowWide, ChevronsDown, ChevronsUp, CircleStop, ListChecks, Network, Pause, Play, Plus, Search, Settings2, SlidersHorizontal, Square, Trash2, X } from "lucide-react";
import { CategoriesDialog } from "@/components/CategoriesDialog";
import { ConnectionsDialog } from "@/components/ConnectionsDialog";
import { CertificateDialog, DownloadSettingsDialog } from "@/components/DownloadDialogs";
import { DownloadTable } from "@/components/DownloadTable";
import { Inspector } from "@/components/Inspector";
import { AfterQueueDialog, DuplicateDialog, GeneralDialog, UndoToast } from "@/components/ListDialogs";
import { QueueDialog } from "@/components/QueueDialog";
import { NetworkSettings } from "@/components/NetworkSettings";
import { Sidebar } from "@/components/Sidebar";
import { Button } from "@/components/ui/button";
import { engine, errorText, isAddError, MAIN_QUEUE, type AddRequest, type AfterPending, type Category, type DuplicatePolicy, type EngineEvent, type Prefill, type Queue, type Record } from "@/lib/engine";
import { canPause, canResume, inView, matchesSearch, nextSort, sameView, sortItems, toItem, type Item, type Sort, type View } from "@/lib/view";
import { cn, formatBytes } from "@/lib/utils";

type Pending = { existing: Record; req: AddRequest };
type Toast = { ids: number[]; text: string; until: number };

export default function App() {
  const [items, setItems] = useState<Item[]>([]);
  const [queues, setQueues] = useState<Queue[]>([]);
  const [categories, setCategories] = useState<Category[]>([]);
  const [view, setView] = useState<View>({ kind: "all" });
  const [search, setSearch] = useState("");
  const [sort, setSort] = useState<Sort>(null);
  const [selected, setSelected] = useState<Set<number>>(new Set());
  const [focus, setFocus] = useState<number | null>(null);

  const [url, setUrl] = useState("");
  const [target, setTarget] = useState<string>("now");
  const [error, setError] = useState<string | null>(null);
  const [info, setInfo] = useState<string | null>(null);
  const [prefill, setPrefill] = useState<Prefill | null>(null);
  const [duplicates, setDuplicates] = useState<Pending[]>([]);
  const [toast, setToast] = useState<Toast | null>(null);

  const [showNetwork, setShowNetwork] = useState(false);
  const [showGeneral, setShowGeneral] = useState(false);
  const [after, setAfter] = useState<AfterPending | null>(null);
  const [showConnections, setShowConnections] = useState(false);
  const [showCategories, setShowCategories] = useState(false);
  const [editQueue, setEditQueue] = useState<Queue | null | undefined>(undefined);
  const [settingsFor, setSettingsFor] = useState<Record | null>(null);
  const [certFor, setCertFor] = useState<Record | null>(null);

  const addRef = useRef<HTMLInputElement>(null);
  const searchRef = useRef<HTMLInputElement>(null);
  const undoMs = useRef(10_000);

  const applyPrefill = (p: Prefill) => {
    setPrefill(p);
    setUrl(p.url);
    setTarget(p.queue ? String(MAIN_QUEUE) : "now");
    addRef.current?.focus();
  };

  const reloadCategories = useCallback(() => engine.categories().then(setCategories), []);

  useEffect(() => {
    const reload = () =>
      engine
        .list()
        .then((list) => setItems((cur) => list.map((r) => toItem(r, cur.find((x) => x.id === r.id)))))
        .catch((e) => setError(String(e)));
    reload();
    engine.queues().then(setQueues);
    reloadCategories();
    engine.undoWindowMs().then((ms) => (undoMs.current = ms));
    engine.takePending().then((p) => p && applyPrefill(p));
    engine.afterQueuePending().then(setAfter);
    const off = engine.onEvent((e: EngineEvent) => {
      switch (e.kind) {
        case "prefill":
          engine.takePending();
          applyPrefill(e.request);
          return;
        case "notice":
          setError(e.text);
          return;
        case "resync":
          reload();
          engine.queues().then(setQueues);
          return;
        case "queues":
          setQueues(e.queues);
          return;
        case "queuedone":
          setInfo(`"${e.name}" kuyruğu bitti.`);
          return;
        case "afterqueue":
          setAfter(e.pending);
          return;
        case "removed":
          setItems((l) => l.filter((x) => x.id !== e.id));
          setSelected((s) => {
            if (!s.has(e.id)) return s;
            const n = new Set(s);
            n.delete(e.id);
            return n;
          });
          return;
        case "updated":
          setItems((l) => {
            const prev = l.find((x) => x.id === e.record.id);
            const next = toItem(e.record, prev);
            return prev ? l.map((x) => (x.id === next.id ? next : x)) : [next, ...l];
          });
          return;
        case "progress":
          setItems((l) =>
            l.map((x) =>
              // Sonuçtan sonra gelen gecikmiş ilerleme durumu geri almasın.
              x.id !== e.id || x.status !== "running" ? x : { ...x, downloaded: e.downloaded, size: e.total ?? x.size, bps: e.bps, live: e.connections, name: e.name ?? x.name },
            ),
          );
      }
    });
    return () => {
      off.then((f) => f());
    };
  }, [reloadCategories]);

  // Kısayollar: ⌘F arama, ⌘L / ⌘N bağlantı ekle.
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (!(e.metaKey || e.ctrlKey)) return;
      if (e.key === "f") {
        e.preventDefault();
        searchRef.current?.focus();
        searchRef.current?.select();
      } else if (e.key === "l" || e.key === "n") {
        e.preventDefault();
        addRef.current?.focus();
      }
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, []);

  useEffect(() => {
    if (!info) return;
    const t = setTimeout(() => setInfo(null), 6000);
    return () => clearTimeout(t);
  }, [info]);

  useEffect(() => {
    if (!toast) return;
    const t = setTimeout(() => setToast(null), Math.max(0, toast.until - Date.now()));
    return () => clearTimeout(t);
  }, [toast]);

  const act = useCallback(async (p: Promise<unknown>) => {
    setError(null);
    try {
      await p;
    } catch (e) {
      setError(errorText(e));
    }
  }, []);

  /** Tek bağlantıyı ekler; yinelenen bağlantıda karar sırasına koyar (A13). */
  async function addOne(req: AddRequest, policy?: DuplicatePolicy) {
    try {
      const r = await engine.add({ ...req, on_duplicate: policy ?? null });
      if (policy === "reuse" && r.status === "done" && r.path) await engine.openFile(r.path);
      return true;
    } catch (e) {
      if (isAddError(e) && e.duplicate) setDuplicates((d) => [...d, { existing: e.duplicate!, req }]);
      else setError(errorText(e));
      return false;
    }
  }

  async function add(e: React.FormEvent) {
    e.preventDefault();
    const links = url.split(/\s+/).map((s) => s.trim()).filter(Boolean);
    if (links.length === 0) return;
    setUrl("");
    setError(null);
    const p = prefill?.url === links[0] ? prefill : null;
    setPrefill(null);
    const queue = target !== "now";
    const queue_id = queue ? Number(target) : null;
    for (const l of links) {
      const base: AddRequest = p && l === p.url ? { url: l, dir: p.dir, name: p.name } : { url: l };
      await addOne({ ...base, queue, queue_id });
    }
    addRef.current?.focus();
  }

  async function chooseDuplicate(policy: DuplicatePolicy, remember: boolean) {
    const [first, ...rest] = duplicates;
    setDuplicates([]);
    if (remember) {
      const prefs = await engine.getPreferences();
      await act(engine.setPreferences({ ...prefs, duplicates: policy }));
    }
    await addOne(first.req, policy);
    // Diğerleri: "hep böyle" seçildiyse aynı kararla, değilse yeniden sorulur.
    for (const d of rest) await addOne(d.req, remember ? policy : undefined);
  }

  const visible = useMemo(() => sortItems(items.filter((it) => inView(it, view, queues) && matchesSearch(it, search.trim())), sort, view), [items, view, queues, search, sort]);
  const selectedItems = useMemo(() => visible.filter((x) => selected.has(x.id)), [visible, selected]);
  const totals = useMemo(() => {
    const active = items.filter((i) => i.status === "running");
    return { active: active.length, bps: active.reduce((s, i) => s + i.bps, 0), missing: items.filter((i) => i.missing).length, done: items.filter((i) => i.status === "done").length };
  }, [items]);

  function changeView(v: View) {
    setView(v);
    setSelected(new Set());
    setFocus(null);
  }

  async function remove(ids: number[], withFile: boolean) {
    if (ids.length === 0) return;
    setError(null);
    try {
      const n = await engine.deleteDownloads(ids, withFile);
      setSelected(new Set());
      setToast({ ids, text: withFile ? `${n} indirme kaldırıldı, dosyaları çöpe gidiyor` : `${n} indirme listeden kaldırıldı`, until: Date.now() + undoMs.current });
    } catch (e) {
      setError(errorText(e));
    }
  }

  async function undo() {
    if (!toast) return;
    const t = toast;
    setToast(null);
    try {
      const back = await engine.undoDelete(t.ids);
      if (back.length < t.ids.length) setError("Geri alma süresi geçtiği için bazıları geri getirilemedi.");
      setSelected(new Set(back.map((r) => r.id)));
    } catch (e) {
      setError(errorText(e));
    }
  }

  function activate(it: Item) {
    if (it.status === "done" && it.path && !it.missing) act(engine.openFile(it.path));
    else if (canResume(it)) act(engine.resume(it.id));
  }

  function togglePause() {
    const pausable = selectedItems.filter(canPause);
    if (pausable.length) pausable.forEach((x) => act(engine.pause(x.id)));
    else selectedItems.filter(canResume).forEach((x) => act(engine.resume(x.id)));
  }

  const currentQueue = view.kind === "queue" ? queues.find((q) => q.id === view.id) : undefined;

  /** Kuyruk sırası (E06): görünen sırada `ids`, `before`un önüne taşınır. */
  function reorder(ids: number[], before: number | null) {
    if (!currentQueue) return;
    const order = visible.map((x) => x.id).filter((id) => !ids.includes(id));
    const moving = visible.map((x) => x.id).filter((id) => ids.includes(id));
    const at = before === null ? order.length : Math.max(0, order.indexOf(before));
    order.splice(at, 0, ...moving);
    act(engine.reorderQueue(currentQueue.id, order));
  }

  function shift(where: "top" | "up" | "down" | "bottom") {
    const ids = selectedItems.map((x) => x.id);
    if (!ids.length) return;
    const order = visible.map((x) => x.id);
    const firstIdx = order.indexOf(ids[0]);
    const lastIdx = order.indexOf(ids[ids.length - 1]);
    const rest = order.filter((id) => !ids.includes(id));
    const before = where === "top" ? (rest[0] ?? null) : where === "bottom" ? null : where === "up" ? (order[firstIdx - 1] ?? rest[0] ?? null) : (order[lastIdx + 2] ?? null);
    reorder(ids, before);
  }

  const pausable = selectedItems.filter(canPause);
  const resumable = selectedItems.filter(canResume);
  const emptyReason = items.length === 0 ? "none" : search.trim() ? "search" : "view";

  return (
    <div className="flex h-full flex-col">
      <header className="flex items-center gap-3 border-b border-border px-4 py-2.5" data-tauri-drag-region>
        <ArrowDownToLine className="size-5 shrink-0 text-primary" aria-hidden />
        <h1 className="text-base font-semibold">Akış</h1>
        <form onSubmit={add} className="ml-2 flex min-w-0 flex-1 gap-2">
          <label htmlFor="url" className="sr-only">İndirme bağlantısı</label>
          <input
            id="url"
            ref={addRef}
            value={url}
            onChange={(e) => setUrl(e.target.value)}
            placeholder="Bağlantı yapıştırın (birden fazlası için boşlukla ayırın)  ⌘L"
            autoFocus
            spellCheck={false}
            className="h-9 min-w-0 flex-1 rounded-md border border-border bg-transparent px-3 text-sm outline-none focus-visible:ring-2 focus-visible:ring-ring"
          />
          <label htmlFor="target" className="sr-only">Ne zaman</label>
          <select id="target" value={target} onChange={(e) => setTarget(e.target.value)} className="h-9 rounded-md border border-border bg-transparent px-2 text-sm outline-none focus-visible:ring-2 focus-visible:ring-ring">
            <option value="now">Hemen başlat</option>
            {queues.map((q) => (
              <option key={q.id} value={q.id}>Sonra: {q.name}</option>
            ))}
          </select>
          <Button type="submit" disabled={!url.trim()}>
            <Plus aria-hidden /> {target === "now" ? "Ekle" : "Sıraya ekle"}
          </Button>
        </form>
        <Button variant="ghost" size="icon" onClick={() => setShowConnections(true)} aria-label="Bağlantılar ve site kuralları" title="Bağlantılar ve site kuralları">
          <SlidersHorizontal />
        </Button>
        <Button variant="ghost" size="icon" onClick={() => setShowGeneral(true)} aria-label="Genel ayarlar" title="Genel: menü çubuğu, bildirimler">
          <Settings2 />
        </Button>
        <Button variant="ghost" size="icon" onClick={() => setShowNetwork(true)} aria-label="Ağ ayarları" title="Ağ ayarları">
          <Network />
        </Button>
      </header>

      {prefill && (
        <p className="mx-4 mt-2 flex items-center gap-2 rounded-md bg-secondary px-3 py-2 text-xs text-secondary-foreground">
          <span className="min-w-0 flex-1 truncate">
            Başka bir programdan geldi{prefill.name ? ` · ad: ${prefill.name}` : ""}{prefill.dir ? ` · klasör: ${prefill.dir}` : ""}. Onaylamak için {target === "now" ? "Ekle" : "Sıraya ekle"}'ye basın.
          </span>
          <Button size="sm" variant="ghost" onClick={() => (setPrefill(null), setUrl(""))}>Vazgeç</Button>
        </p>
      )}
      {error && (
        <p role="alert" className="mx-4 mt-2 flex items-start gap-2 rounded-md bg-destructive/10 px-3 py-2 text-sm text-destructive">
          <span className="flex-1">{error}</span>
          <button type="button" onClick={() => setError(null)} aria-label="Kapat"><X className="size-4" /></button>
        </p>
      )}

      <div className="flex min-h-0 flex-1">
        <Sidebar
          items={items}
          queues={queues}
          categories={categories}
          view={view}
          onView={changeView}
          onStartQueue={(q) => act(engine.startQueue(q.id))}
          onStopQueue={(q) => act(engine.stopQueue(q.id))}
          onEditQueue={setEditQueue}
          onEditCategories={() => setShowCategories(true)}
          onDropToQueue={(q, ids) => act(engine.moveToQueue(ids, q.id))}
        />

        <main className="flex min-w-0 flex-1 flex-col overflow-hidden">
          <div className="@container flex min-w-0 items-center gap-1 border-b border-border px-3 py-1.5" role="toolbar" aria-label="İndirme eylemleri">
            <div className="relative mr-1 w-36 shrink @3xl:w-56">
              <Search className="pointer-events-none absolute top-1/2 left-2 size-4 -translate-y-1/2 text-muted-foreground" aria-hidden />
              <label htmlFor="search" className="sr-only">Ara</label>
              <input
                id="search"
                ref={searchRef}
                value={search}
                onChange={(e) => setSearch(e.target.value)}
                onKeyDown={(e) => e.key === "Escape" && setSearch("")}
                placeholder="Ara  ⌘F"
                spellCheck={false}
                className="h-8 w-full rounded-md border border-border bg-transparent pr-2 pl-8 text-sm outline-none focus-visible:ring-2 focus-visible:ring-ring"
              />
            </div>
            <Button variant="ghost" size="sm" disabled={!resumable.length} onClick={() => resumable.forEach((x) => act(engine.resume(x.id)))} title="Seçilenleri sürdür (Boşluk)" aria-label="Sürdür">
              <Play aria-hidden /> <span className="hidden @3xl:inline">Sürdür</span>
            </Button>
            <Button variant="ghost" size="sm" disabled={!pausable.length} onClick={() => pausable.forEach((x) => act(engine.pause(x.id)))} title="Seçilenleri durdur (Boşluk)" aria-label="Durdur">
              <Pause aria-hidden /> <span className="hidden @3xl:inline">Durdur</span>
            </Button>
            <Button variant="ghost" size="sm" disabled={totals.active === 0} onClick={() => act(engine.pauseAll())} title="Süren her şeyi durdur" aria-label="Tümünü durdur">
              <CircleStop aria-hidden /> <span className="hidden @3xl:inline">Tümünü durdur</span>
            </Button>
            <Button variant="ghost" size="sm" disabled={!selectedItems.length} onClick={() => remove(selectedItems.map((x) => x.id), false)} title="Listeden kaldır (Delete); dosyayla çöpe atmak için ⇧Delete" aria-label="Kaldır">
              <Trash2 aria-hidden /> <span className="hidden @3xl:inline">Kaldır</span>
            </Button>
            <Button
              variant="ghost"
              size="sm"
              disabled={!totals.done}
              onClick={() => remove(items.filter((x) => x.status === "done").map((x) => x.id), false)}
              title="Bitmiş indirmeleri listeden kaldır (dosyalar kalır)" aria-label="Bitenleri kaldır"
            >
              <ListChecks aria-hidden /> <span className="hidden @3xl:inline">Bitenleri kaldır</span>
            </Button>
            {currentQueue && (
              <span className="ml-auto flex shrink-0 items-center gap-1">
                {sort === null && (
                  <>
                    <Button variant="ghost" size="icon" disabled={!selectedItems.length} onClick={() => shift("top")} aria-label="Sıranın başına" title="Sıranın başına"><ChevronsUp /></Button>
                    <Button variant="ghost" size="icon" disabled={!selectedItems.length} onClick={() => shift("up")} aria-label="Bir yukarı" title="Bir yukarı"><ArrowUpNarrowWide /></Button>
                    <Button variant="ghost" size="icon" disabled={!selectedItems.length} onClick={() => shift("down")} aria-label="Bir aşağı" title="Bir aşağı"><ArrowDownWideNarrow /></Button>
                    <Button variant="ghost" size="icon" disabled={!selectedItems.length} onClick={() => shift("bottom")} aria-label="Sıranın sonuna" title="Sıranın sonuna"><ChevronsDown /></Button>
                  </>
                )}
                <Button
                  size="sm"
                  variant={currentQueue.running ? "secondary" : "default"}
                  aria-label={currentQueue.running ? "Kuyruğu durdur" : "Kuyruğu başlat"}
                  title={`Aynı anda en çok ${currentQueue.max_active}`}
                  onClick={() => act(currentQueue.running ? engine.stopQueue(currentQueue.id) : engine.startQueue(currentQueue.id))}>
                  {currentQueue.running ? <Square aria-hidden /> : <Play aria-hidden />}
                  <span className="hidden @xl:inline">{currentQueue.running ? "Kuyruğu durdur" : "Kuyruğu başlat"}</span>
                </Button>
              </span>
            )}
          </div>

          {visible.length === 0 ? (
            <div className="flex flex-1 flex-col items-center justify-center gap-3 text-center text-muted-foreground">
              <ArrowDownToLine className="size-10 opacity-40" aria-hidden />
              {emptyReason === "none" && <p className="text-sm">Henüz indirme yok. Yukarıya bir bağlantı yapıştırın.</p>}
              {emptyReason === "search" && (
                <>
                  <p className="text-sm">"{search.trim()}" aramasına uyan indirme yok.</p>
                  <Button size="sm" variant="secondary" onClick={() => setSearch("")}>Aramayı temizle</Button>
                </>
              )}
              {emptyReason === "view" && (
                <>
                  <p className="text-sm">{currentQueue ? "Bu kuyrukta bekleyen indirme yok. Satırları kenardaki kuyruğa sürükleyebilir veya eklerken \"Sonra\" seçebilirsiniz." : "Bu görünümde indirme yok."}</p>
                  <Button size="sm" variant="secondary" onClick={() => changeView({ kind: "all" })}>Tümünü göster</Button>
                </>
              )}
            </div>
          ) : (
            <DownloadTable
              items={visible}
              queues={queues}
              sort={sort}
              onSort={(k) => setSort((s) => nextSort(s, k))}
              selected={selected}
              focus={focus}
              onSelect={(ids, f) => {
                setSelected(ids);
                setFocus(f);
              }}
              onActivate={activate}
              onDelete={(withFile) => remove(selectedItems.map((x) => x.id), withFile)}
              onTogglePause={togglePause}
              onReorder={currentQueue && sort === null ? reorder : undefined}
            />
          )}

          <footer className="flex items-center gap-3 border-t border-border px-4 py-1.5 text-xs text-muted-foreground tabular-nums" aria-live="polite">
            <span>
              {visible.length} gösteriliyor{selectedItems.length ? ` · ${selectedItems.length} seçili` : ""}
              {!sameView(view, { kind: "all" }) || search.trim() ? ` · toplam ${items.length}` : ""}
            </span>
            {totals.missing > 0 && (
              <button type="button" className="underline-offset-2 hover:underline" onClick={() => act(engine.deleteMissing())}>
                {totals.missing} dosya diskte yok · listeden temizle
              </button>
            )}
            {info && <span className="text-foreground">{info}</span>}
            <span className={cn("ml-auto", totals.active > 0 && "text-foreground")}>{totals.active > 0 ? `${totals.active} etkin · ${formatBytes(totals.bps)}/s` : "Boşta"}</span>
          </footer>
        </main>

        {selectedItems.length > 0 && (
          <Inspector
            items={selectedItems}
            queues={queues}
            categories={categories}
            onSettings={setSettingsFor}
            onCertificate={setCertFor}
            onDelete={(withFile) => remove(selectedItems.map((x) => x.id), withFile)}
            onError={setError}
          />
        )}
      </div>

      <AnimatePresence>{toast && <UndoToast text={toast.text} onUndo={undo} onClose={() => setToast(null)} />}</AnimatePresence>
      <AnimatePresence>{showNetwork && <NetworkSettings onClose={() => setShowNetwork(false)} />}</AnimatePresence>
      <AnimatePresence>{showGeneral && <GeneralDialog onClose={() => setShowGeneral(false)} />}</AnimatePresence>
      <AnimatePresence>{after && <AfterQueueDialog pending={after} />}</AnimatePresence>
      <AnimatePresence>{showConnections && <ConnectionsDialog onClose={() => setShowConnections(false)} />}</AnimatePresence>
      <AnimatePresence>
        {showCategories && (
          <CategoriesDialog
            onClose={() => {
              setShowCategories(false);
              reloadCategories();
            }}
          />
        )}
      </AnimatePresence>
      <AnimatePresence>{editQueue !== undefined && <QueueDialog queue={editQueue} onClose={() => setEditQueue(undefined)} />}</AnimatePresence>
      <AnimatePresence>{duplicates.length > 0 && <DuplicateDialog existing={duplicates[0].existing} onChoose={chooseDuplicate} onClose={() => setDuplicates((d) => d.slice(1))} />}</AnimatePresence>
      <AnimatePresence>{settingsFor && <DownloadSettingsDialog record={settingsFor} onClose={() => setSettingsFor(null)} />}</AnimatePresence>
      <AnimatePresence>
        {certFor && (
          <CertificateDialog
            record={certFor}
            onClose={() => setCertFor(null)}
            onTrusted={() => {
              const id = certFor.id;
              setCertFor(null);
              act(engine.resume(id));
            }}
          />
        )}
      </AnimatePresence>
    </div>
  );
}
