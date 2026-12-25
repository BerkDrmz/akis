import { Suspense, lazy, useCallback, useEffect, useMemo, useRef, useState } from "react";
import { AnimatePresence, motion } from "motion/react";
import { Activity, AppWindow, Moon, LifeBuoy, CircleHelp, Clock, ChevronDown, Film, Wrench, Keyboard, BookOpen, Magnet, MessageSquareWarning, Package, RefreshCw, Send, Stethoscope, ArrowDownToLine, CheckCircle2, Columns3, Filter as FilterIcon, FilterX, Folder, ArrowUpDown, ArrowDownWideNarrow, ArrowUpNarrowWide, ChevronsDown, ChevronsUp, CircleStop, ClipboardPaste, Save, FileArchive, Copy, Eye, ExternalLink, FileUp, FolderInput, FolderOpen, Info, Link2, ListChecks, ListOrdered, ListPlus, PanelLeftClose, PanelLeftOpen, Pause, PenLine, Play, Plus, RotateCcw, Search, SearchX, Settings2, ShieldCheck, Square, Tags, Target, Trash2, X } from "lucide-react";
import { AppIcon } from "@/components/AppIcon";
import type { AddTab } from "@/components/add/AddDialog";
import type { SettingsPage } from "@/components/SettingsDialog";
import type { PaletteCommand } from "@/components/CommandPalette";
import type { MediaDialogTab } from "@/components/VideoDialog";
import { isPlaylistUrl } from "@/lib/video";
import { ContextMenu, type MenuEntry } from "@/components/ContextMenu";
import type { PropTab } from "@/components/PropertiesDialog";
import { DownloadTable, fitWidth } from "@/components/DownloadTable";
import { SimpleList } from "@/components/SimpleList";
import { Welcome } from "@/components/Welcome";
import { afterFirstList } from "@/lib/perf";
// Ayrı satırda: ana lucide satırı başka değişikliklerle sık çakışıyor (kuyruk menüsünde "Aynı anda").
import { Layers, PictureInPicture2 } from "lucide-react";
import { useUiBusy } from "@/lib/busy";
import { Sidebar, WhenDoneMark, whenDoneText } from "@/components/Sidebar";
import { RECIPES, RECIPE_TOPIC, recipeTitle } from "@/lib/recipes";
import { advancedInUse, COMMAND_FEATURE, onShowAdvanced, PAGE_FEATURE, showAdvanced, type AdvancedFeature } from "@/lib/advanced";
// Ayrı satırda: ana lucide satırı başka değişikliklerle sık çakışıyor.
import { Globe, Menu, SlidersHorizontal, Sparkles } from "lucide-react";
import { UpdateBanner } from "@/components/UpdateControls";
import type { HelpAction } from "@/components/HelpDialog";
import { onOpenHelp, type HelpOpen } from "@/lib/help";
import { zoomStep } from "@/lib/appearance";
import type { AboutTab } from "@/components/AboutDialog";
import type { MenuAction } from "@/lib/engine";
import { onOpenSetup } from "@/lib/setup";
import { DEFAULT_UI, SIDEBAR, clampSidebar, loadUi, saveUi } from "@/lib/uistate";

// Tüm diyaloglar ve isteğe bağlı paneller ilk açılış paketinden ayrılır (docs/PERF.md):
// soğuk başlangıçta yalnızca liste, kenar çubuğu ve üst çubuk ayrıştırılır.
const AddDialog = lazy(() => import("@/components/add/AddDialog").then((m) => ({ default: m.AddDialog })));
const FileInfoDialog = lazy(() => import("@/components/add/FileInfoDialog").then((m) => ({ default: m.FileInfoDialog })));
const SettingsDialog = lazy(() => import("@/components/SettingsDialog").then((m) => ({ default: m.SettingsDialog })));
const CommandPalette = lazy(() => import("@/components/CommandPalette").then((m) => ({ default: m.CommandPalette })));
const CnlApprovalDialog = lazy(() => import("@/components/LinkGrabberDialog").then((m) => ({ default: m.CnlApprovalDialog })));
const LinkGrabberDialog = lazy(() => import("@/components/LinkGrabberDialog").then((m) => ({ default: m.LinkGrabberDialog })));
const RemoteDialog = lazy(() => import("@/components/RemoteDialog").then((m) => ({ default: m.RemoteDialog })));
const StatsDialog = lazy(() => import("@/components/StatsDialog").then((m) => ({ default: m.StatsDialog })));
import { SpeedLimitButton } from "@/components/SpeedLimitButton";
const TorrentDialog = lazy(() => import("@/components/TorrentDialog").then((m) => ({ default: m.TorrentDialog })));
const VideoDialog = lazy(() => import("@/components/VideoDialog").then((m) => ({ default: m.VideoDialog })));
const CategoriesDialog = lazy(() => import("@/components/CategoriesDialog").then((m) => ({ default: m.CategoriesDialog })));
const CertificateDialog = lazy(() => import("@/components/DownloadDialogs").then((m) => ({ default: m.CertificateDialog })));
const DownloadSettingsDialog = lazy(() => import("@/components/DownloadDialogs").then((m) => ({ default: m.DownloadSettingsDialog })));
const PropertiesDialog = lazy(() => import("@/components/PropertiesDialog").then((m) => ({ default: m.PropertiesDialog })));
const Inspector = lazy(() => import("@/components/Inspector").then((m) => ({ default: m.Inspector })));
const AfterQueueDialog = lazy(() => import("@/components/ListDialogs").then((m) => ({ default: m.AfterQueueDialog })));
const DeleteDialog = lazy(() => import("@/components/ListDialogs").then((m) => ({ default: m.DeleteDialog })));
const DuplicateDialog = lazy(() => import("@/components/ListDialogs").then((m) => ({ default: m.DuplicateDialog })));
const UndoToast = lazy(() => import("@/components/ListDialogs").then((m) => ({ default: m.UndoToast })));
const QueueDialog = lazy(() => import("@/components/QueueDialog").then((m) => ({ default: m.QueueDialog })));
const DiagnoseDialog = lazy(() => import("@/components/DiagnoseDialog").then((m) => ({ default: m.DiagnoseDialog })));
const ZipDialog = lazy(() => import("@/components/ZipDialog").then((m) => ({ default: m.ZipDialog })));
const SignInDialog = lazy(() => import("@/components/SignInDialog").then((m) => ({ default: m.SignInDialog })));
const CrashReportsDialog = lazy(() => import("@/components/CrashReports").then((m) => ({ default: m.CrashReportsDialog })));
const HelpDialog = lazy(() => import("@/components/HelpDialog").then((m) => ({ default: m.HelpDialog })));
const ShortcutsDialog = lazy(() => import("@/components/ShortcutsDialog").then((m) => ({ default: m.ShortcutsDialog })));
const ReportDialog = lazy(() => import("@/components/ReportDialog").then((m) => ({ default: m.ReportDialog })));
const AboutDialog = lazy(() => import("@/components/AboutDialog").then((m) => ({ default: m.AboutDialog })));
const AppMenuBar = lazy(() => import("@/components/AppMenuBar").then((m) => ({ default: m.AppMenuBar })));
const SetupDialog = lazy(() => import("@/components/SetupDialog").then((m) => ({ default: m.SetupDialog })));
const ColumnsDialog = lazy(() => import("@/components/ColumnsDialog").then((m) => ({ default: m.ColumnsDialog })));
const FilterPopover = lazy(() => import("@/components/FilterPopover").then((m) => ({ default: m.FilterPopover })));
const LazyServerMapDialog = lazy(() => import("@/components/ServerMapDialog"));

const mac = navigator.platform.includes("Mac");
import { Button } from "@/components/ui/button";
import { Glow, LiveHero, useLive } from "@/components/LiveHero";
import { progressBatch } from "@/lib/progress";
import { useFullscreen } from "@/lib/fullscreen";
import { IconSelect } from "@/components/ui/icon-select";
import { ICONS, Segmented } from "@/components/add/parts";
import { engine, errorText, isAddError, isFtp, isZip, MAIN_QUEUE, MIN_PREVIEW, type AddRequest, type AddSummary, type AfterPending, type Category, type CnlSubmission, type DropPayload, type DuplicatePolicy, type EngineEvent, type FixKind, type GallerySpec, type ImportedList, type Preferences, type Prefill, type Queue, type Record } from "@/lib/engine";
import { canKeep, canPause, canResume, displayName, inView, matchesSearch, nextSort, sameView, sortItems, toItem, unfinishedFirst, type Item, type Sort, type View } from "@/lib/view";
import { cn, formatSpeed } from "@/lib/utils";
import { draggingOut, dragOutEnded } from "@/lib/drag";
import { t, plural } from "@/lib/i18n";
import { categoryName, queueName } from "@/lib/names";
import { DEF, resolveLayout, toPrefs, type Col, type ColumnId } from "@/lib/columns";
import { activeCount, describe, isActive, matchesFilters, type Filter, type Filters } from "@/lib/filters";

type Pending = { existing: Record; req: AddRequest };
type Toast = { ids: number[]; text: string; until: number };
type AddOpen = { text?: string; list?: ImportedList; tab?: AddTab; when?: string };
type InfoOpen = { url: string; name?: string | null; dir?: string | null; when: string };
type MenuOpen = { x: number; y: number; ids: number[] };
type PropsOpen = { id: number; tab?: PropTab; focusName?: boolean; focusLink?: boolean };

const isMac = typeof navigator !== "undefined" && /Mac/.test(navigator.platform);
const modKey = isMac ? "⌘" : "Ctrl+";

/** Bırakma olayının konumunu sayfa koordinatına çevirir. macOS mantıksal piksel verir ama başlık
 *  çubuğunu da sayar (Tauri bunun yüksekliğini bildirmez, pencereden okunur); diğerleri sayfaya
 *  göre fiziksel piksel verir. */
async function dropPoint(pos: { x: number; y: number }): Promise<[number, number]> {
  if (!isMac) {
    const r = window.devicePixelRatio || 1;
    return [pos.x / r, pos.y / r];
  }
  const bar = await engine.titleBarHeight().catch(() => 0);
  return [pos.x, pos.y - bar];
}

const ARCHIVE_FILE = /\.(zip|tar|tar\.gz|tgz|tar\.xz|txz|gz|xz|7z|rar|r\d{2}|001)$/i;

export default function App() {
  const [items, setItems] = useState<Item[]>([]);
  const [listLoaded, setListLoaded] = useState(false);
  const [queues, setQueues] = useState<Queue[]>([]);
  const [categories, setCategories] = useState<Category[]>([]);
  const [view, setView] = useState<View>({ kind: "all" });
  const [search, setSearch] = useState("");
  const [sort, setSort] = useState<Sort>(null);
  const [filters, setFilters] = useState<Filters>({});
  const [filterOpen, setFilterOpen] = useState<{ id: ColumnId; x: number; y: number } | null>(null);
  const [headerMenu, setHeaderMenu] = useState<{ id: ColumnId; x: number; y: number } | null>(null);
  const [showColumns, setShowColumns] = useState(false);
  const [selected, setSelected] = useState<Set<number>>(new Set());
  const [focus, setFocus] = useState<number | null>(null);

  const [url, setUrl] = useState("");
  // Yazılmış bağlantı varken gizli pencere park edilmez.
  useUiBusy(url.trim() !== "");
  const [target, setTarget] = useState<string>("now");
  const [error, setError] = useState<string | null>(null);
  const [info, setInfo] = useState<string | null>(null);
  const [prefill, setPrefill] = useState<Prefill | null>(null);
  const [duplicates, setDuplicates] = useState<Pending[]>([]);
  const [toast, setToast] = useState<Toast | null>(null);
  /** Onay bekleyen silme (P02). */
  const [confirmDelete, setConfirmDelete] = useState<{ ids: number[]; withFile: boolean; names: string[] } | null>(null);

  const [torrentDialog, setTorrentDialog] = useState<{ magnet?: string; file?: string } | null>(null);
  const [videoDialog, setVideoDialog] = useState<{ url?: string; tab?: MediaDialogTab; queueId?: number | null; gallery?: GallerySpec } | null>(null);
  const [remoteDialog, setRemoteDialog] = useState<{ target?: string } | null>(null);
  const [showStats, setShowStats] = useState(false);
  // Tek Ayarlar penceresi (Sadeleştirme 2): açıksa hangi sayfada.
  const [settings, setSettings] = useState<SettingsPage | null>(null);
  const [showServerMap, setShowServerMap] = useState(false);
  const [showPalette, setShowPalette] = useState(false);
  const [grabber, setGrabber] = useState<{ initial?: string; cnl?: CnlSubmission } | null>(null);
  const [cnlQueue, setCnlQueue] = useState<CnlSubmission[]>([]);
  const [crashNew, setCrashNew] = useState(false);
  const dismissCrash = useCallback(() => setCrashNew(false), []);
  const [after, setAfter] = useState<AfterPending | null>(null);
  const [showCategories, setShowCategories] = useState(false);
  const [editQueue, setEditQueue] = useState<Queue | null | undefined>(undefined);
  const [settingsFor, setSettingsFor] = useState<Record | null>(null);
  const [certFor, setCertFor] = useState<Record | null>(null);
  const [signInFor, setSignInFor] = useState<Record | null>(null);
  /** "Neden indiremiyorum?": sınanacak adres ve (varsa) ilgili indirme. */
  const [diagnose, setDiagnose] = useState<{ url: string; id: number | null } | null>(null);
  /** ZIP önizleme (A06): arşivin adresi ve adı. */
  const [zipFor, setZipFor] = useState<{ url: string; name?: string } | null>(null);
  /** Sorun giderme rehberi (P09): açık konu; `undefined` kapalı. */
  const [help, setHelp] = useState<HelpOpen | undefined>(undefined);
  useEffect(() => onOpenHelp(setHelp), []);
  // Yardım menüsü (P12): macOS menü çubuğu ve araç çubuğundaki düğme.
  const [showShortcuts, setShowShortcuts] = useState(false);
  const [showReport, setShowReport] = useState(false);
  const [showCrash, setShowCrash] = useState(false);
  const [about, setAbout] = useState<AboutTab | null>(null);
  const [helpMenu, setHelpMenu] = useState<{ x: number; y: number } | null>(null);
  /** Sade görünümün tek menüsü. */
  const [mainMenu, setMainMenu] = useState<{ x: number; y: number } | null>(null);
  const [settingsMenu, setSettingsMenu] = useState<{ x: number; y: number } | null>(null);
  const [toolsMenu, setToolsMenu] = useState<{ x: number; y: number } | null>(null);
  // Dar araç çubuğunda dört sıra düğmesi yerine açılan menü.
  const [orderMenu, setOrderMenu] = useState<{ x: number; y: number } | null>(null);
  /** Kuyruk menüsü; `q` varsa kenar çubuğunda sağ tıklanan kuyruk, yoksa araç çubuğunun kuyruğu. */
  const [queueMenu, setQueueMenu] = useState<{ x: number; y: number; q?: Queue } | null>(null);
  /** "Bitince: Hazırda beklet" bu sistemde var mı (kuyruk penceresindeki listeyle aynı). */
  const [canHibernate, setCanHibernate] = useState(false);
  useEffect(() => {
    engine.canHibernate().then(setCanHibernate).catch(() => {});
  }, []);
  const [dropTargetOpen, setDropTargetOpen] = useState(false);
  const [miniOpen, setMiniOpen] = useState(false);
  /** Kenar çubuğu gelişmiş görünümündür; sade görünümde istenirse o görünüme geçilir. */
  const toggleSidebar = useCallback(() => {
    if (prefsRef.current?.show_advanced) return setSidebar((s) => ({ ...s, hidden: !s.hidden }));
    setSidebar((s) => ({ ...s, hidden: false }));
    void showAdvanced();
  }, []);
  const onMenu = useCallback((a: MenuAction) => {
    switch (a) {
      case "about":
        return setAbout("akis");
      case "general":
        return setSettings("general");
      case "sidebar":
        return toggleSidebar();
      case "drop_target":
        void engine.dropTargetToggle();
        return;
      case "mini":
        void engine.miniToggle();
        return;
      case "guide":
        return setHelp({ doc: "kilavuz", topic: null });
      case "recipes":
        return setHelp({ doc: "kilavuz", topic: RECIPE_TOPIC });
      case "troubleshoot":
        return setHelp({ doc: "sorun", topic: null });
      case "shortcuts":
        return setShowShortcuts(true);
      case "report":
        return setShowReport(true);
      case "updates":
        setAbout("akis");
        engine.checkUpdate().catch(() => {});
        return;
    }
  }, []);
  useEffect(() => {
    const off = engine.onMenu(onMenu);
    return () => {
      off.then((f) => f());
    };
  }, [onMenu]);
  // Pencere içi durum (P11): kayıt yüklenmeden varsayılanlar yazılmasın.
  const [sidebar, setSidebar] = useState(DEFAULT_UI.sidebar);
  const [uiLoaded, setUiLoaded] = useState(false);
  useEffect(() => {
    loadUi().then((u) => {
      setView(u.view);
      setSort(u.sort);
      setSidebar(u.sidebar);
      setUiLoaded(true);
    });
  }, []);
  useEffect(() => {
    if (uiLoaded) saveUi({ sidebar, view, sort });
  }, [uiLoaded, sidebar, view, sort]);
  // Kayıtlı (ya da açıkken silinen) kuyruk veya kategori artık yoksa Tümü'ne dönülür.
  useEffect(() => {
    if (view.kind === "queue" && queues.length > 0 && !queues.some((q) => q.id === view.id)) setView({ kind: "all" });
    if (view.kind === "category" && categories.length > 0 && !categories.some((c) => c.id === view.id)) setView({ kind: "all" });
  }, [view, queues, categories]);
  // İlk açılış penceresi (P10): yalnızca ilk açılışta kendiliğinden; Genel ayarlardan yeniden.
  const [setup, setSetup] = useState(false);
  useEffect(() => onOpenSetup(() => setSetup(true)), []);
  const [prefs, setPrefs] = useState<Preferences | null>(null);
  // Aşama 5: gelişmiş özellikler tercih açıkken ya da o özellik kullanılıyorsa görünür.
  const [advancedUsed, setAdvancedUsed] = useState<Set<AdvancedFeature>>(() => new Set());
  const refreshAdvanced = useCallback(() => void advancedInUse().then(setAdvancedUsed), []);
  /** Sade görünüm (varsayılan): bağlantı kutusu, tek menü ve okunaklı liste. Kenar çubuğu,
   *  kuyruklar, sütunlu tablo ve ayrıntı paneli gelişmiş görünümde. */
  const simple = !prefs?.show_advanced;
  const advanced = (f: AdvancedFeature) => !!prefs?.show_advanced || advancedUsed.has(f);
  useEffect(() => {
    refreshAdvanced();
    window.addEventListener("focus", refreshAdvanced);
    const off = onShowAdvanced((on) => setPrefs((p) => (p ? { ...p, show_advanced: on } : p)));
    return () => (window.removeEventListener("focus", refreshAdvanced), off());
  }, [refreshAdvanced]);
  // Sade görünümde kuyruk ve kategori düğümü yok; orada kalmış bir görünüm listeyi boş göstermesin.
  useEffect(() => {
    if (prefs && simple && (view.kind === "queue" || view.kind === "category")) setView({ kind: "all" });
  }, [prefs, simple, view]);
  const [adding, setAdding] = useState<AddOpen | null>(null);
  const [fileInfo, setFileInfo] = useState<InfoOpen | null>(null);
  const [clipboard, setClipboard] = useState<string[] | null>(null);
  const [dropping, setDropping] = useState(false);
  const [menu, setMenu] = useState<MenuOpen | null>(null);
  const [propsOpen, setPropsOpen] = useState<PropsOpen | null>(null);
  const prefsRef = useRef<Preferences | null>(null);
  prefsRef.current = prefs;

  // "Ne zaman" seçimi sade görünümde görünmez: başka programdan gelen "sonra" işi eklenince yeniden "hemen".
  useEffect(() => {
    if (simple && !prefill && target !== "now") setTarget("now");
  }, [simple, prefill, target]);

  const addRef = useRef<HTMLInputElement>(null);
  const searchRef = useRef<HTMLInputElement>(null);
  const undoMs = useRef(10_000);

  const applyPrefill = (p: Prefill) => {
    // Dosya bilgisi penceresi açıksa dış programdan gelen bağlantı orada onaylanır (A05).
    if (prefsRef.current?.file_info) {
      setFileInfo({ url: p.url, name: p.name, dir: p.dir, when: p.queue ? String(MAIN_QUEUE) : "now" });
      return;
    }
    setPrefill(p);
    setUrl(p.url);
    setTarget(p.queue ? String(MAIN_QUEUE) : "now");
    addRef.current?.focus();
  };

  const focusedOnce = useRef(false);
  const reloadCategories = useCallback(() => engine.categories().then(setCategories), []);

  useEffect(() => {
    const reload = () =>
      engine
        .list()
        .then((list) => {
          setItems((cur) => {
            // Kimliğe göre eşle: 10.000 kayıtta her satır için listeyi taramak saniyelere varır.
            const prev = new Map(cur.map((x) => [x.id, x]));
            return list.map((r) => toItem(r, prev.get(r.id)));
          });
          afterFirstList(list.length);
          setListLoaded(true);
          if (!focusedOnce.current) {
            // İlk açılışta: liste boşsa bağlantı alanı, doluysa liste. Odaktaki metin alanının
            // yanıp sönen imleci pencere öndeyken WebKit'i her yarım saniyede çizdirir (docs/PERF.md).
            focusedOnce.current = true;
            requestAnimationFrame(() => (list.length ? document.querySelector<HTMLElement>('[role="grid"]') : addRef.current)?.focus());
          }
        })
        .catch((e) => setError(String(e)));
    reload();
    engine.queues().then(setQueues);
    reloadCategories();
    engine.getPreferences().then((p) => {
      prefsRef.current = p;
      setPrefs(p);
    });
    const handleDropPayload = (p: DropPayload) => {
      // Bırakılan .torrent dosyası BitTorrent penceresinde onaya sunulur (gelişmiş özellikler gizliyken de).
      if (p.file && /\.torrent$/i.test(p.file)) {
        setTorrentDialog({ file: p.file });
      } else if (p.file) {
        engine
          .readListFile(p.file)
          .then((list) => setAdding({ list, tab: "file" }))
          .catch((e) => setError(errorText(e)));
      } else if (p.text && p.text.trim()) {
        setAdding({ text: p.text });
      }
    };
    const offDrop = engine.onDropPayload((p) => {
      void engine.dropTargetTake();
      handleDropPayload(p);
    });
    const offDropState = engine.onDropTargetState(setDropTargetOpen);
    const offMiniState = engine.onMiniState(setMiniOpen);
    // Uzantı Akış kapalıyken de iş gönderebilir: pencere açılırken bekleyenler alınır.
    const takeBrowserInbox = () =>
      void engine.browserInboxTake().then((items) => {
        for (const it of items) {
          if (it.kind === "video") setVideoDialog({ url: it.url, tab: "video" });
          else if (it.urls.length > 0) setGrabber({ initial: it.urls.join("\n") });
        }
      });
    const offBrowserInbox = engine.onBrowserInbox(takeBrowserInbox);
    takeBrowserInbox();
    const offCnlReq = engine.onCnlRequest((sub) => setCnlQueue((q) => (q.some((x) => x.id === sub.id) ? q : [...q, sub])));
    const offCnlOpen = engine.onCnlOpen((sub) => setGrabber({ cnl: sub }));
    // İlerleme olayları indirme başına saniyede iki kez gelir. Hepsi toplanıp saniyede bir kez ve
    // yalnızca pencere görünürken çizilir (docs/PERF.md).
    const progress = progressBatch((batch) =>
      setItems((l) =>
        l.map((x) => {
          const e = batch.get(x.id);
          // Sonuçtan sonra gelen gecikmiş ilerleme durumu geri almasın.
          if (!e || x.status !== "running") return x;
          return { ...x, downloaded: e.downloaded, size: e.total ?? x.size, bps: e.bps, live: e.connections, name: e.name ?? x.name, stage: e.detail?.stage, items: e.detail?.items };
        }),
      ),
    );
    const off = engine.onEvent((e: EngineEvent) => {
      switch (e.kind) {
        case "prefill":
          engine.takePending();
          applyPrefill(e.request);
          return;
        case "notice":
          setError(e.text);
          return;
        case "clipboard":
          setClipboard(e.links);
          return;
        case "dragout":
          dragOutEnded();
          return;
        case "resync":
          reload();
          engine.queues().then(setQueues);
          return;
        case "queues":
          setQueues(e.queues);
          return;
        case "queuedone":
          engine.queues().then((qs) => {
            const q = qs.find((x) => x.id === e.id);
            const name = q ? queueName(q) : e.name;
            setInfo(t(`"${name}" kuyruğu bitti.`, `Queue "${name}" finished.`));
          });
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
          progress.push(e);
      }
    });
    return () => {
      progress.stop();
      off.then((f) => f());
      offDrop.then((f) => f());
      offDropState.then((f) => f());
      offMiniState.then((f) => f());
      offBrowserInbox.then((f) => f());
      offCnlReq.then((f) => f());
      offCnlOpen.then((f) => f());
    };
  }, [reloadCategories]);

  // İkincil açılış kontrolleri ilk liste boyandıktan sonra çalışır (docs/PERF.md).
  useEffect(() => {
    if (!listLoaded) return;
    const timer = window.setTimeout(() => {
      void import("@/lib/explain").then((m) => m.loadExplanations()).catch(() => {});
      engine.undoWindowMs().then((ms) => (undoMs.current = ms)).catch(() => {});
      engine.takePending().then((p) => p && applyPrefill(p)).catch(() => {});
      engine.afterQueuePending().then(setAfter).catch(() => {});
      engine.dropTargetIsOpen().then(setDropTargetOpen, () => {});
      engine.miniIsOpen().then(setMiniOpen, () => {});
      engine.dropTargetTake().then((p) => {
        if (!p) return;
        if (p.file) {
          engine
            .readListFile(p.file)
            .then((list) => setAdding({ list, tab: "file" }))
            .catch((e) => setError(errorText(e)));
        } else if (p.text && p.text.trim()) {
          setAdding({ text: p.text });
        }
      }, () => {});
      engine.cnlPending().then((list) => list.length && setCnlQueue(list), () => {});
      engine.setupInfo().then((i) => i.first_run && setSetup(true), () => {});
      engine.crashReports().then((r) => setCrashNew(r.reports.some((x) => x.new)), () => {});
    }, 150);
    return () => window.clearTimeout(timer);
  }, [listLoaded]);

  // Kısayollar (O03): ⌘F / F3 arama, ⌘L / ⌘N ekle, ⌘B panodan toplu ekle, ⌥⌘S kenar çubuğu, F1 kılavuz, F10 araç çubuğu.
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (e.key === "F1" && !e.metaKey && !e.ctrlKey && !e.altKey && !e.shiftKey) {
        e.preventDefault();
        setHelp({ doc: "kilavuz", topic: null });
        return;
      }
      if (e.key === "F3" && !e.metaKey && !e.ctrlKey && !e.altKey) {
        e.preventDefault();
        if (document.activeElement === searchRef.current) {
          document.querySelector<HTMLElement>('[role="grid"]')?.focus();
        } else {
          searchRef.current?.focus();
          searchRef.current?.select();
        }
        return;
      }
      if (e.key === "F10" && !e.shiftKey && !e.metaKey && !e.ctrlKey && !e.altKey) {
        e.preventDefault();
        document.querySelector<HTMLElement>('[role="toolbar"] button:not([disabled])')?.focus();
        return;
      }
      if (!(e.metaKey || e.ctrlKey)) return;
      const k = e.key.toLowerCase();
      if (e.altKey && e.code === "KeyS") {
        e.preventDefault();
        toggleSidebar();
      } else if (e.altKey && e.code === "KeyD") {
        e.preventDefault();
        void engine.dropTargetToggle();
      } else if (e.altKey && e.code === "KeyM") {
        e.preventDefault();
        void engine.miniToggle();
      } else if (e.key === "+" || e.key === "=" || e.code === "NumpadAdd") {
        // Arayüz boyutu (O01). macOS'ta menü de aynı kısayola sahip; olay burada tüketilince
        // menü ikinci kez çalışmaz.
        e.preventDefault();
        zoomStep(1);
      } else if (e.key === "-" || e.code === "NumpadSubtract") {
        e.preventDefault();
        zoomStep(-1);
      } else if (e.key === "0" || e.code === "Numpad0") {
        e.preventDefault();
        zoomStep(0);
      } else if (e.key === "/") {
        e.preventDefault();
        setShowShortcuts(true);
      } else if (e.key === ",") {
        e.preventDefault();
        setSettings("general");
      } else if (k === "f") {
        e.preventDefault();
        searchRef.current?.focus();
        searchRef.current?.select();
      } else if (k === "l") {
        e.preventDefault();
        addRef.current?.focus();
      } else if (k === "n") {
        e.preventDefault();
        setAdding({});
      } else if (k === "b" && !e.altKey) {
        e.preventDefault();
        setAdding({ tab: "links" });
      } else if (k === "k" && !e.altKey) {
        e.preventDefault();
        setShowPalette((o) => !o);
      } else if (k === "g" && e.shiftKey && !e.altKey) {
        e.preventDefault();
        setGrabber({});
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
    const raw = url.trim();
    if (!raw) return;
    // A02 / K01: Magnet bağlantısı doğrudan BitTorrent penceresinde açılır.
    if (raw.toLowerCase().startsWith("magnet:?")) {
      setUrl("");
      setTorrentDialog({ magnet: raw });
      return;
    }
    const found = await engine.extractLinks(raw);
    const links = found.links.length ? found.links : raw.split(/\s+/).filter(Boolean);
    // Birden çok bağlantı ya da eklenemeyen bağlantı: ekleme penceresinde gözden geçirilir.
    if (links.length > 1 || found.unsupported.length) {
      setUrl("");
      setAdding({ text: raw, when: target });
      return;
    }
    // A03: Tekil bağlantıyı türüne göre otomatik yönlendir (Galeri / Video / Web sayfası → Bağlantı Toplayıcı).
    if (links.length === 1 && !prefill) {
      const kind = await engine.classifyUrl(links[0]).catch(() => "direct_file" as const);
      if (kind === "gallery") {
        setUrl("");
        setVideoDialog({ url: links[0], tab: "gallery", queueId: target === "now" ? null : Number(target) });
        return;
      }
      if (kind === "video") {
        setUrl("");
        setVideoDialog({ url: links[0], tab: isPlaylistUrl(links[0]) ? "playlist" : "video", queueId: target === "now" ? null : Number(target) });
        return;
      }
      if (kind === "web_page") {
        setUrl("");
        setGrabber({ initial: links[0] });
        return;
      }
    }
    if (prefs?.file_info && found.links.length === 1) {
      setUrl("");
      const p = prefill?.url === links[0] ? prefill : null;
      setPrefill(null);
      setFileInfo({ url: links[0], name: p?.name, dir: p?.dir, when: target });
      return;
    }
    setUrl("");
    setError(null);
    const p = prefill?.url === links[0] ? prefill : null;
    setPrefill(null);
    const queue = target !== "now";
    const queue_id = queue ? Number(target) : null;
    for (const l of links) {
      const base: AddRequest = p && l === p.url ? { url: l, dir: p.dir, name: p.name } : { url: l };
      if (await addOne({ ...base, queue, queue_id })) engine.rememberRecent(l, null);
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

  function bulkDone(s: AddSummary) {
    setAdding(null);
    const parts = [t(`${s.added.length} indirme eklendi`, `${s.added.length} ${plural(s.added.length, "", "download", "downloads")} added`)];
    if (s.skipped.length) parts.push(t(`${s.skipped.length} tanesi listede zaten vardı`, `${s.skipped.length} already in the list`));
    if (s.failed.length) parts.push(t(`${s.failed.length} tanesi eklenemedi`, `${s.failed.length} could not be added`));
    setInfo(parts.join(" · "));
    if (s.failed.length) {
      // Aynı nedenle düşenler tek satırda toplanır; uzun ileti her bağlantı için yinelenmez.
      const byReason = new Map<string, string[]>();
      for (const f of s.failed) byReason.set(f.reason, [...(byReason.get(f.reason) ?? []), f.link]);
      const lines = [...byReason].map(([reason, links]) => (links.length === 1 ? `${links[0]}: ${reason}` : t(`${links.length} bağlantı: ${reason}`, `${links.length} links: ${reason}`)));
      setError(lines.slice(0, 3).join("\n"));
    }
  }

  /** Pencereye bırakılan bağlantılar ve liste dosyaları (A10). */
  useEffect(() => {
    let off: (() => void) | undefined;
    import("@tauri-apps/api/webview").then(({ getCurrentWebview }) =>
      getCurrentWebview()
        .onDragDropEvent((ev) => {
          const p = ev.payload;
          // Listeden dışarı sürüklenen kendi dosyalarımız: bir kuyruğun üstüne bırakılırsa oraya taşınır.
          const own = draggingOut();
          if (own) {
            if (p.type === "drop")
              dropPoint(p.position).then(([x, y]) => {
                const hit = document.elementFromPoint(x, y)?.closest<HTMLElement>("[data-queue]");
                if (hit) engine.moveToQueue(own, Number(hit.dataset.queue)).catch((e) => setError(errorText(e)));
              });
            return;
          }
          if (p.type === "enter" || p.type === "over") setDropping(true);
          else if (p.type === "leave") setDropping(false);
          else if (p.type === "drop") {
            setDropping(false);
            engine
              .findListFile(p.paths)
              .then(async (file) => {
                if (file) setAdding({ list: await engine.readListFile(file), tab: "file" });
              })
              .catch((e) => setError(errorText(e)));
          }
        })
        .then((f) => (off = f)),
    );
    return () => off?.();
  }, []);

  function dropText(e: React.DragEvent) {
    // Listedeki satırların kendi sürüklemesi (kuyruğa taşıma) burada işlenmez.
    if (e.dataTransfer.types.includes("application/x-akis-ids")) return;
    const text = e.dataTransfer.getData("text/uri-list") || e.dataTransfer.getData("text/plain");
    setDropping(false);
    if (!text.trim()) return;
    e.preventDefault();
    setAdding({ text: text.split(/\r?\n/).filter((l) => !l.startsWith("#")).join("\n") });
  }

  async function exportSelected() {
    const ids = selectedItems.map((x) => x.id);
    if (!ids.length) return;
    try {
      const path = await engine.exportList(ids, true, false);
      if (path) setInfo(t(`${ids.length} indirme dışa aktarıldı: ${path.split(/[\\/]/).pop()}`, `${ids.length} ${plural(ids.length, "", "download", "downloads")} exported: ${path.split(/[\\/]/).pop()}`));
    } catch (e) {
      setError(errorText(e));
    }
  }

  const ctx = useMemo(() => ({ queues, categories }), [queues, categories]);
  const columns = useMemo(() => resolveLayout(prefs?.columns), [prefs?.columns]);
  /** Görünümdeki indirmeler (süzgeçten önce): süzgeç seçenekleri bunlardan sayılır. */
  const inScope = useMemo(() => items.filter((it) => inView(it, view, queues) && matchesSearch(it, search.trim())), [items, view, queues, search]);
  // Sütun sıralaması ve süzgeçleri yalnızca tabloda görünür; sade listede uygulanmaz.
  const visible = useMemo(
    () => (simple ? unfinishedFirst(sortItems(inScope, null, view, ctx)) : sortItems(inScope.filter((it) => matchesFilters(it, filters, ctx)), sort, view, ctx)),
    [simple, inScope, filters, sort, view, ctx],
  );
  const filterCount = simple ? 0 : activeCount(filters);
  const selectedItems = useMemo(() => visible.filter((x) => selected.has(x.id)), [visible, selected]);
  const totals = useMemo(() => {
    const active = items.filter((i) => i.status === "running");
    return { active: active.length, bps: active.reduce((s, i) => s + i.bps, 0), missing: items.filter((i) => i.missing).length, done: items.filter((i) => i.status === "done").length };
  }, [items]);

  const live = useLive(totals.active);
  const fullscreen = useFullscreen();

  /** Sütun düzeni (B02); `persist` ile tercihe yazılır. Gizlenen sütunun süzgeci kalkar. */
  function setColumns(cols: Col[], persist = true) {
    const next = toPrefs(cols);
    setPrefs((p) => (p ? { ...p, columns: next } : p));
    const hidden = cols.filter((c) => !c.visible).map((c) => c.id);
    if (hidden.some((id) => filters[id])) setFilters((f) => Object.fromEntries(Object.entries(f).filter(([k]) => !hidden.includes(k as ColumnId))));
    if (persist && prefsRef.current) act(engine.setPreferences({ ...prefsRef.current, columns: next }));
  }

  const fitAll = () => {
    const grid = document.querySelector<HTMLElement>("[role=grid]");
    setColumns(columns.map((c) => (c.visible ? { ...c, w: fitWidth(grid, c.id, c.min) } : c)));
  };

  function setFilter(id: ColumnId, f: Filter | undefined) {
    setFilters((cur) => {
      const next = { ...cur };
      if (f) next[id] = f;
      else delete next[id];
      return next;
    });
  }

  function headerEntries(id: ColumnId): MenuEntry[] {
    const grid = document.querySelector<HTMLElement>("[role=grid]");
    const col = columns.find((c) => c.id === id)!;
    return [
      ...columns.map((c): MenuEntry => ({ label: c.long ?? c.label, toggle: true, checked: c.visible, disabled: c.fixed, onSelect: () => setColumns(columns.map((x) => (x.id === c.id ? { ...x, visible: !x.visible } : x))) })),
      "sep",
      { label: t(`"${col.label}" sütununu sığdır`, `Fit "${col.label}" column`), onSelect: () => setColumns(columns.map((c) => (c.id === id ? { ...c, w: fitWidth(grid, id, c.min) } : c))) },
      { label: t("Tüm sütunları sığdır", "Fit all columns"), onSelect: fitAll },
      { label: t("Sütunlar…", "Columns…"), icon: Columns3, onSelect: () => setShowColumns(true) },
      ...(DEF[id].filter || filterCount
        ? (["sep"] as MenuEntry[]).concat(
            DEF[id].filter
              ? [{ label: t(`"${col.label}" süz…`, `Filter "${col.label}"…`), icon: FilterIcon, onSelect: () => {
                  const cell = document.querySelector(`[role=columnheader][data-col="${id}"]`)?.getBoundingClientRect();
                  if (cell) setFilterOpen({ id, x: cell.left, y: cell.bottom + 4 });
                } }]
              : [],
            filterCount ? [{ label: t("Tüm süzgeçleri temizle", "Clear all filters"), icon: FilterX, onSelect: () => setFilters({}) }] : [],
          )
        : []),
    ];
  }

  function changeView(v: View) {
    setView(v);
    setSelected(new Set());
    setFocus(null);
  }

  /** Silme; tercihe göre önce sorulur (P02). */
  async function remove(ids: number[], withFile: boolean) {
    if (ids.length === 0) return;
    // Genel penceresindeki değişiklik hemen geçerli olsun diye tercih taze okunur.
    const mode = (await engine.getPreferences().catch(() => prefsRef.current))?.confirm_delete ?? "files";
    if (mode === "always" || (mode === "files" && withFile)) {
      const set = new Set(ids);
      setConfirmDelete({ ids, withFile, names: items.filter((x) => set.has(x.id)).map(displayName) });
      return;
    }
    await removeNow(ids, withFile);
  }

  async function confirmRemove(remember: boolean) {
    const c = confirmDelete;
    setConfirmDelete(null);
    if (!c) return;
    if (remember) {
      const p = await engine.getPreferences();
      const next = { ...p, confirm_delete: "never" as const };
      await act(engine.setPreferences(next));
      prefsRef.current = next;
      setPrefs(next);
    }
    await removeNow(c.ids, c.withFile);
  }

  async function removeNow(ids: number[], withFile: boolean) {
    setError(null);
    try {
      const n = await engine.deleteDownloads(ids, withFile);
      setSelected(new Set());
      setToast({ ids, text: withFile ? t(`${n} indirme kaldırıldı, dosyaları çöpe gidiyor`, `${n} ${plural(n, "", "download", "downloads")} removed, files moved to the Trash`) : t(`${n} indirme listeden kaldırıldı`, `${n} ${plural(n, "", "download", "downloads")} removed from the list`), until: Date.now() + undoMs.current });
    } catch (e) {
      setError(errorText(e));
    }
  }

  async function undo() {
    if (!toast) return;
    const last = toast;
    setToast(null);
    try {
      const back = await engine.undoDelete(last.ids);
      if (back.length < last.ids.length) setError(t("Geri alma süresi geçtiği için bazıları geri getirilemedi.", "Some downloads could not be restored because the undo time ran out."));
      setSelected(new Set(back.map((r) => r.id)));
    } catch (e) {
      setError(errorText(e));
    }
  }

  function activate(it: Item) {
    if (it.status === "done" && it.path && !it.missing) act(engine.openFile(it.path));
    else if (canResume(it)) act(engine.resume(it.id));
  }

  /** Çift tıklama: tercihe göre aç, klasörde göster ya da özellikler (B06). */
  function doubleClick(it: Item) {
    const usable = it.status === "done" && it.path && !it.missing;
    const mode = prefs?.double_click ?? "open";
    if (mode === "properties" || !usable) {
      if (mode !== "properties" && canResume(it)) return act(engine.resume(it.id));
      return setPropsOpen({ id: it.id });
    }
    act(mode === "folder" ? engine.reveal(it.path!) : engine.openFile(it.path!));
  }

  /** Seçilenleri klasör seçerek taşır (yarım kalanlar dahil; sürenler atlanır). */
  async function moveTo(targets: Item[]) {
    const d = await engine.pickFolder(targets[0]?.dir ?? null);
    if (!d) return;
    setError(null);
    let moved = 0;
    for (const it of targets) {
      if (it.status === "running" || it.dir === d) continue;
      try {
        await engine.relocate(it.id, d, null);
        moved++;
      } catch (e) {
        setError(`${it.name ?? it.url}: ${errorText(e)}`);
      }
    }
    if (moved) act(engine.rememberRecent(null, d));
  }

  /**
   * Kuyruk menüsünün başı (Sadeleştirme Aşama 3): seçili kuyruğu başlat/durdur ve "Bitince" seçimi.
   * Dosya açma ayrıntı istediği için kuyruk penceresinde kalır; seçiliyse burada işaretli görünür.
   */
  function whenDoneEntries(q: Queue | undefined): MenuEntry[] {
    if (!q) return [];
    const cur = q.schedule.when_done.kind;
    const pick = (kind: "nothing" | "quit" | "sleep" | "hibernate" | "shutdown") => () =>
      act(engine.setQueueSchedule(q.id, { ...q.schedule, when_done: { kind } }).then(() => engine.queues().then(setQueues)));
    const opt = (kind: "nothing" | "quit" | "sleep" | "hibernate" | "shutdown", label: string): MenuEntry => ({ label, checked: cur === kind, onSelect: pick(kind) });
    const other: MenuEntry | null = cur === "open" ? { label: t("Bir dosya aç (kuyruk penceresinde)", "Open a file (set in queue window)"), checked: true, disabled: true } : null;
    const now: { [kind: string]: string } = {
      nothing: t("hiçbir şey", "nothing"),
      open: t("dosya aç", "open a file"),
      quit: t("Akış'tan çık", "quit Akış"),
      sleep: t("uyut", "sleep"),
      hibernate: t("hazırda beklet", "hibernate"),
      shutdown: t("kapat", "shut down"),
    };
    // Aynı anda kaç indirme (Sadeleştirme tarifi "Aynı anda kaç dosya insin": menüden 2 adım).
    const sizes = [...new Set([1, 2, 3, 4, 6, 8, q.max_active])].sort((a, b) => a - b);
    const atOnce: MenuEntry = {
      label: t(`Aynı anda: ${q.max_active}`, `At a time: ${q.max_active}`),
      icon: Layers,
      submenu: sizes.map((n) => ({
        label: String(n),
        checked: q.max_active === n,
        onSelect: () => act(engine.updateQueue(q.id, q.name, n).then(() => engine.queues().then(setQueues))),
      })),
    };
    return [
      atOnce,
      {
        label: t(`${queueName(q)} bitince: ${now[cur]}`, `When ${queueName(q)} finishes: ${now[cur]}`),
        icon: Moon,
        submenu: [
          opt("nothing", t("Hiçbir şey yapma", "Do nothing")),
          opt("quit", t("Akış'tan çık", "Quit Akış")),
          opt("sleep", t("Bilgisayarı uyut", "Put the computer to sleep")),
          ...(canHibernate || cur === "hibernate" ? [opt("hibernate", t("Hazırda beklet", "Hibernate"))] : []),
          opt("shutdown", t("Bilgisayarı kapat", "Shut down the computer")),
          ...(other ? ["sep" as const, other] : []),
        ],
      },
      "sep",
    ];
  }

  /** Hata açıklayıcının önerisi (§13 madde 10). */
  function applyFix(it: Record, kind: FixKind) {
    switch (kind) {
      case "retry":
        return act(engine.resume(it.id));
      case "new_link":
        return setPropsOpen({ id: it.id, focusLink: true });
      case "sign_in":
        return setSignInFor(it);
      case "connection_settings":
        return setSettingsFor(it);
      case "certificate":
        return setCertFor(it);
      case "clock":
        return act(engine.openClockSettings());
      case "network_settings":
        return setSettings("network");
      case "restart":
        return act(engine.restart(it.id));
      case "relocate":
        return setPropsOpen({ id: it.id });
      case "reveal_folder":
        return act(engine.reveal(it.dir));
      case "diagnose":
        return setDiagnose({ url: it.url, id: it.id });
      case "allow_site": {
        // Yalnızca bu sitede şifresiz HTTP (site kuralı), sonra yeniden dene.
        let host = "";
        try {
          host = new URL(it.url).hostname;
        } catch {
          /* geçersiz adres: çekirdek "Site adı boş" der */
        }
        return act(engine.allowHttpSite(host).then(() => engine.resume(it.id)));
      }
      case "video_tools":
        return setVideoDialog({ tab: "tools" });
      case "video_options":
        return setVideoDialog({ url: it.url, tab: "video" });
      case "gallery_options":
        return setVideoDialog({ url: it.url, tab: "gallery", gallery: it.settings.gallery });
    }
  }

  function menuEntries(targets: Item[]): MenuEntry[] {
    const one = targets.length === 1 ? targets[0] : null;
    const file = one && one.status === "done" && one.path && !one.missing ? one : null;
    // Galeri bir klasördür; tek dosyaya özgü işler gösterilmez.
    const gallery = !!one?.settings.gallery;
    const plain = gallery ? null : file;
    const pausable = targets.filter(canPause);
    const resumable = targets.filter(canResume);
    const ids = targets.map((x) => x.id);
    const count = targets.length > 1 ? ` (${targets.length})` : "";
    const queueOf = targets.every((x) => x.queue_id === targets[0].queue_id) ? targets[0].queue_id : undefined;
    const del = isMac ? "⌫" : "Del";
    const entries: (MenuEntry | false | null)[] = [
      file && { label: t("Aç", "Open"), icon: ExternalLink, hint: "↵", onSelect: () => act(engine.openFile(file.path!)) },
      plain && { label: t("Birlikte aç…", "Open with…"), icon: AppWindow, onSelect: () => act(engine.openWith(plain.id)) },
      plain && { label: t("Önizle", "Preview"), icon: Eye, onSelect: () => act(engine.quickLook(plain.id)) },
      file && { label: t("Klasörde göster", isMac ? "Show in Finder" : "Show in folder"), icon: FolderOpen, onSelect: () => act(engine.reveal(file.path!)) },
      file && ARCHIVE_FILE.test(displayName(file)) && {
        label: t("Arşivi çıkar", "Extract archive"),
        icon: FileArchive,
        onSelect: () =>
          act(
            engine.extractDownload(file.id).then((out) =>
              setInfo(t(`${out.extracted_files} dosya çıkarıldı.`, `Extracted ${out.extracted_files} files.`)),
            ),
          ),
      },
      file && ARCHIVE_FILE.test(displayName(file)) && {
        label: t("Arşivi test et", "Test archive"),
        icon: ShieldCheck,
        onSelect: () =>
          act(
            engine.testDownloadArchive(file.id).then((rep) => {
              if (rep.ok) setInfo(rep.message);
              else setError(rep.message);
            }),
          ),
      },
      file && isZip(displayName(file)) && {
        label: t("Hasarlı ZIP'i onar", "Repair damaged ZIP"),
        icon: RefreshCw,
        onSelect: () =>
          act(
            engine.repairDamagedZip(file.id).then((rep) =>
              setInfo(
                rep.total_damaged === 0
                  ? t("ZIP sağlam, hasarlı giriş bulunamadı.", "ZIP is healthy, no damaged entries found.")
                  : t(
                      `${rep.repaired}/${rep.total_damaged} hasarlı ZIP girişi onarıldı.`,
                      `Repaired ${rep.repaired}/${rep.total_damaged} damaged ZIP entries.`,
                    ),
              ),
            ),
          ),
      },
      file && "sep",
      one && one.status !== "done" && { label: t("İlerleme penceresi", "Progress window"), icon: Activity, onSelect: () => act(engine.progressOpen(one.id)) },
      one && !gallery && one.status !== "done" && { label: t("İndirilirken önizle", "Preview while downloading"), icon: Eye, disabled: one.downloaded < MIN_PREVIEW, onSelect: () => act(engine.preview(one.id)) },
      one && !gallery && one.status !== "done" && { label: t("Sırayla indir", "Download in order"), icon: ArrowDownWideNarrow, toggle: true, checked: !!one.settings.sequential, onSelect: () => act(engine.setSequential(one.id, !one.settings.sequential)) },
      one && one.status !== "done" && {
        label: t("Öncelik (DRR)", "Priority (DRR)"),
        icon: ChevronsUp,
        submenu: [
          { label: t("Yüksek (4×)", "High (4×)"), onSelect: () => act(import("@/lib/engineExtra").then((m) => m.priorityApi.set(one.id, "high")).then(() => setInfo(t("Öncelik: Yüksek (4×).", "Priority: High (4×).")))) },
          { label: t("Normal (2×)", "Normal (2×)"), onSelect: () => act(import("@/lib/engineExtra").then((m) => m.priorityApi.set(one.id, "normal")).then(() => setInfo(t("Öncelik: Normal (2×).", "Priority: Normal (2×).")))) },
          { label: t("Arka plan (1×)", "Background (1×)"), onSelect: () => act(import("@/lib/engineExtra").then((m) => m.priorityApi.set(one.id, "background")).then(() => setInfo(t("Öncelik: Arka plan (1×).", "Priority: Background (1×).")))) },
        ],
      },
      one && one.status !== "done" && "sep",
      resumable.length > 0 && { label: `${resumable.length === 1 && resumable[0].status === "queued" ? t("Başlat", "Start") : t("Sürdür", "Resume")}${resumable.length > 1 ? ` (${resumable.length})` : ""}`, icon: Play, hint: t("Boşluk", "Space"), onSelect: () => resumable.forEach((x) => act(engine.resume(x.id))) },
      pausable.length > 0 && { label: `${t("Durdur", "Pause")}${pausable.length > 1 ? ` (${pausable.length})` : ""}`, icon: Pause, hint: t("Boşluk", "Space"), onSelect: () => pausable.forEach((x) => act(engine.pause(x.id))) },
      one && canKeep(one) && { label: t("Durdur ve sakla", "Stop and keep"), icon: Save, onSelect: () => act(engine.stopAndKeep(one.id)) },
      one && one.status !== "running" && { label: one.status === "done" ? t("Yeniden indir", "Download again") : t("Baştan indir", "Restart download"), icon: RotateCcw, onSelect: () => act(engine.redownload(one.id)) },
      one && !gallery && one.status !== "done" && one.status !== "running" && { label: t("İndirme adresini yenile…", "Refresh download address…"), icon: Link2, onSelect: () => setPropsOpen({ id: one.id, focusLink: true }) },
      one && one.status !== "done" && { label: t("Bağlantıyı sına…", "Test link…"), icon: Stethoscope, onSelect: () => setDiagnose({ url: one.url, id: one.id }) },
      one && isZip(displayName(one)) && !isFtp(one.url) && { label: t("Arşivin içine bak…", "Look inside archive…"), icon: FileArchive, onSelect: () => setZipFor({ url: one.url, name: displayName(one) }) },
      "sep",
      one && { label: one.status === "running" ? t("Bitince yeniden adlandır…", "Rename when finished…") : t("Yeniden adlandır…", "Rename…"), icon: PenLine, hint: "F2", onSelect: () => setPropsOpen({ id: one.id, focusName: true }) },
      targets.some((x) => x.status !== "running") && { label: `${t("Taşı…", "Move…")}${count}`, icon: FolderInput, hint: isMac ? "⇧⌘M" : "Ctrl+M", onSelect: () => moveTo(targets) },
      plain && { label: t("Sağlamayı doğrula…", "Verify checksum…"), icon: ShieldCheck, onSelect: () => setPropsOpen({ id: plain.id, tab: "checksum" }) },
      file && {
        label: t("Antivirüs ile tara", "Scan with antivirus"),
        icon: ShieldCheck,
        onSelect: () =>
          act(
            engine.pipelineScanDownload(file.id).then((rep) => {
              if (rep.verdict === "clean") setInfo(`${rep.scanner}: ${rep.detail}`);
              else setError(`[${rep.verdict}] ${rep.scanner}: ${rep.detail}`);
            }),
          ),
      },
      plain && {
        label: t("Yan dosya özeti / imza bul", "Discover sidecar checksum / signature"),
        icon: ShieldCheck,
        onSelect: () =>
          act(
            engine.integrityVerifySidecar(plain.id).then((rep) => {
              if (rep.checksum_matched === false) setError(rep.detail);
              else setInfo(rep.signature_url ? `${rep.detail} · ${t("İmza bulundu", "Signature found")}` : rep.detail);
            }),
          ),
      },
      plain && {
        label: t("İçerik kopyalarını kontrol et (SHA-256)", "Check content duplicates (SHA-256)"),
        icon: Copy,
        onSelect: () =>
          act(
            engine.integrityFindDuplicates(plain.id).then((dups) => {
              if (dups.length === 0) {
                setInfo(t("Aynı SHA-256 içeriğine sahip başka dosya bulunamadı.", "No content-identical duplicates found."));
              } else {
                const names = dups.map((d) => `${d.other_name} (${d.same_url ? t("aynı adres", "same URL") : t("farklı adres", "different URL")})`).join(", ");
                setInfo(t(`Aynı içerik bulundu: ${names}`, `Identical content found: ${names}`));
              }
            }),
          ),
      },
      {
        label: t("Kuyruğa ekle", "Add to queue"),
        icon: ListOrdered,
        submenu: [
          { label: t("Kuyruk yok", "No queue"), checked: queueOf === null, onSelect: () => act(engine.moveToQueue(ids, null)) },
          "sep",
          ...queues.map((q): MenuEntry => ({ label: queueName(q), checked: queueOf === q.id, onSelect: () => act(engine.moveToQueue(ids, q.id)) })),
        ],
      },
      { label: targets.length > 1 ? t("Adresleri kopyala", "Copy addresses") : t("Adresi kopyala", "Copy address"), icon: Copy, onSelect: () => act(navigator.clipboard.writeText(targets.map((x) => x.url).join("\n"))) },
      one && advanced("remote") && {
        label: t("Cihaza gönder…", "Send to device…"),
        icon: Send,
        onSelect: () => setRemoteDialog({ target: one.status === "done" && one.path && !one.missing ? one.path : one.url }),
      },
      "sep",
      one && { label: t("Özellikler", "Properties"), icon: Info, hint: isMac ? "⌥↵" : "Alt+↵", onSelect: () => setPropsOpen({ id: one.id }) },
      { label: `${t("Listeden kaldır", "Remove from list")}${count}`, icon: Trash2, hint: del, onSelect: () => remove(ids, false) },
      targets.some((x) => x.status === "done" && !x.missing) && { label: `${t("Dosyayla çöpe at", "Move to Trash with files")}${count}`, icon: Trash2, hint: isMac ? "⇧⌫" : "⇧Del", danger: true, onSelect: () => remove(ids, true) },
    ];
    // Boşları ve art arda / uçtaki ayırıcıları at.
    const out: MenuEntry[] = [];
    for (const e of entries) {
      if (!e) continue;
      if (e === "sep" && (out.length === 0 || out[out.length - 1] === "sep")) continue;
      out.push(e);
    }
    while (out[out.length - 1] === "sep") out.pop();
    return out;
  }

  function onToolbarKey(e: React.KeyboardEvent<HTMLElement>) {
    const target = e.target as HTMLElement;
    if (target.tagName !== "BUTTON") return;
    if (target.getAttribute("aria-haspopup") === "menu" && (e.key === "F4" || (e.altKey && e.key === "ArrowDown"))) {
      e.preventDefault();
      target.click();
      return;
    }
    if (!["ArrowLeft", "ArrowRight", "Home", "End"].includes(e.key)) return;
    const buttons = [...e.currentTarget.querySelectorAll<HTMLButtonElement>("button:not([disabled])")];
    const idx = buttons.indexOf(target as HTMLButtonElement);
    if (idx < 0 || buttons.length === 0) return;
    e.preventDefault();
    const next =
      e.key === "ArrowRight"
        ? (idx + 1) % buttons.length
        : e.key === "ArrowLeft"
          ? (idx - 1 + buttons.length) % buttons.length
          : e.key === "Home"
            ? 0
            : buttons.length - 1;
    buttons[next].focus();
  }

  function closeMenu() {
    setMenu(null);
    requestAnimationFrame(() => document.querySelector<HTMLElement>('[role="grid"]')?.focus());
  }

  function togglePause() {
    const pausable = selectedItems.filter(canPause);
    if (pausable.length) pausable.forEach((x) => act(engine.pause(x.id)));
    else selectedItems.filter(canResume).forEach((x) => act(engine.resume(x.id)));
  }

  const currentQueue = view.kind === "queue" ? queues.find((q) => q.id === view.id) : undefined;
  const toolbarQueue = currentQueue ?? queues.find((q) => q.id === MAIN_QUEUE) ?? queues[0];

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
  /** Çalışmayan bir kuyrukta bekleyenler: sade görünümde tek düğmeyle başlatılır. */
  const waiting = simple ? items.filter((it) => it.status === "queued" && it.queue_id !== null && !queues.find((q) => q.id === it.queue_id)?.running) : [];
  const unfinished = items.length - totals.done;

  /** Karşılama ekranı: panodaki bağlantıyı kutuya koyar; indirmeyi kullanıcı başlatır. */
  async function pasteLink() {
    const text = (await engine.clipboardRead().catch(() => null))?.trim() ?? "";
    const found = text ? await engine.extractLinks(text).catch(() => null) : null;
    if (found?.links.length || text.toLowerCase().startsWith("magnet:?")) setUrl(found?.links.length ? found.links.join(" ") : text);
    else setInfo(t("Panoda bağlantı yok. Önce indirmek istediğiniz bağlantıyı kopyalayın.", "There is no link on the clipboard. Copy the link you want to download first."));
    addRef.current?.focus();
  }

  const helpEntries: MenuEntry[] = [
    { label: t("Ne yapmak istiyorsunuz?", "What do you want to do?"), icon: Sparkles, onSelect: () => onMenu("recipes") },
    "sep",
    { label: t("Kullanım kılavuzu", "User guide"), icon: BookOpen, hint: "F1", onSelect: () => onMenu("guide") },
    { label: t("Klavye kısayolları", "Keyboard shortcuts"), icon: Keyboard, hint: mac ? "⌘/" : "Ctrl+/", onSelect: () => onMenu("shortcuts") },
    { label: t("Sorun giderme", "Troubleshooting"), icon: LifeBuoy, onSelect: () => onMenu("troubleshoot") },
    "sep",
    { label: t("Sorun bildir…", "Report a problem…"), icon: MessageSquareWarning, onSelect: () => onMenu("report") },
    { label: t("Güncellemeleri denetle…", "Check for updates…"), icon: RefreshCw, onSelect: () => onMenu("updates") },
    "sep",
    { label: t("Akış hakkında", "About Akış"), icon: Info, onSelect: () => onMenu("about") },
  ];

  const emptyReason = items.length === 0 ? "none" : filterCount && inScope.length ? "filter" : search.trim() ? "search" : "view";
  const srWindowSummary = listLoaded
    ? visible.length === 0
      ? t("Akış: gösterilecek indirme yok.", "Akış: no downloads to show.")
      : t(
          `Akış: ${visible.length} indirme${totals.active > 0 ? `, ${totals.active} etkin` : ""}.`,
          `Akış: ${visible.length} ${plural(visible.length, "", "download", "downloads")}${totals.active > 0 ? `, ${totals.active} active` : ""}.`,
        )
    : "";

  return (
    <div
      className="relative isolate flex h-full flex-col bg-zemin"
      onDragOver={(e) => {
        // Satır sürükleme (kuyruğa taşıma) dışındaki metin/bağlantı bırakmaları.
        const t = e.dataTransfer.types;
        if (!t.includes("application/x-akis-ids") && (t.includes("text/uri-list") || t.includes("text/plain"))) {
          e.preventDefault();
          setDropping(true);
        }
      }}
      onDragLeave={(e) => e.currentTarget === e.target && setDropping(false)}
      onDrop={dropText}
    >
      <a
        href="#download-list"
        onClick={(e) => {
          e.preventDefault();
          (document.querySelector<HTMLElement>('[role="grid"]') ?? document.getElementById("download-list"))?.focus();
        }}
        className="sr-only focus:not-sr-only focus:fixed focus:top-2 focus:left-2 focus:z-[70] focus:rounded-md focus:bg-primary focus:px-3 focus:py-1.5 focus:text-xs focus:font-medium focus:text-primary-foreground"
      >
        {t("İndirme listesine atla", "Skip to download list")}
      </a>
      <span className="sr-only" role="status" aria-live="polite" aria-atomic="true">
        {srWindowSummary}
      </span>
      {!isMac && (
        <Suspense fallback={null}>
          <AppMenuBar
            onMenu={onMenu}
            onOpenSettings={() => setSettings("general")}
            onOpenPalette={() => setShowPalette(true)}
            onOpenAdd={() => setAdding({})}
            onPauseAll={() => act(engine.pauseAll())}
            onStartMainQueue={() => act(engine.startQueue(MAIN_QUEUE))}
          />
        </Suspense>
      )}
      <Glow items={items} live={live} />
      {/* macOS'ta pencere düğmeleri bu çubuğun solunda durur (tauri.conf.json: titleBarStyle). */}
      <header aria-label={t("Bağlantı ekleme ve araçlar", "Add link and tools")} className={cn("flex items-center gap-2.5 px-4 py-2.5", mac && !fullscreen && "pl-[88px]")} data-tauri-drag-region>
        {mac ? (
          <h1 className="sr-only">Akış</h1>
        ) : (
          <>
            <AppIcon className="size-6 shrink-0" />
            <h1 className="mr-1 text-base font-semibold">Akış</h1>
          </>
        )}
        <form onSubmit={add} className="flex min-w-0 flex-1 gap-2">
          <label htmlFor="url" className="sr-only">{t("İndirme bağlantısı", "Download link")}</label>
          <input
            id="url"
            ref={addRef}
            value={url}
            onChange={(e) => setUrl(e.target.value)}
            placeholder={t("İndirmek istediğiniz dosyanın ya da videonun bağlantısını yapıştırın", "Paste the link of the file or video you want")}
            title={t(`Birden fazla bağlantıyı boşlukla ayırın (${modKey}L)`, `Separate several links with spaces (${modKey}L)`)}
            spellCheck={false}
            className="cam h-9 min-w-0 flex-1 rounded-full px-4 text-sm outline-none placeholder:text-foreground/55 focus-visible:ring-2 focus-visible:ring-ring"
          />
          {!simple && (
            <>
              <label htmlFor="target" className="sr-only">{t("Ne zaman", "When")}</label>
              <IconSelect
                id="target"
                value={target}
                onChange={setTarget}
                label={t("Ne zaman", "When")}
                options={[
                  { value: "now", label: t("Hemen başlat", "Start now"), icon: Play },
                  ...queues.map((q) => ({
                    value: String(q.id),
                    label: `${t("Sonra: ", "Later: ")}${queueName(q)}`,
                    icon: q.kind === "sync" ? RefreshCw : ListOrdered,
                  })),
                ]}
              />
            </>
          )}
          <Button type="submit" disabled={!url.trim()}>
            <ArrowDownToLine aria-hidden /> {target === "now" ? t("İndir", "Download") : t("Sıraya ekle", "Add to queue")}
          </Button>
        </form>
        {simple ? (
          <>
            <Button variant="ghost" className="cam shrink-0" onClick={() => setVideoDialog({ tab: "video" })}>
              <Film aria-hidden /> {t("Video indir", "Download video")}
            </Button>
            <Button
              variant="ghost"
              className="cam shrink-0 gap-1.5 px-3.5"
              aria-haspopup="menu"
              aria-expanded={!!mainMenu}
              onClick={(e) => {
                const r = e.currentTarget.getBoundingClientRect();
                setMainMenu(mainMenu ? null : { x: r.right - 288, y: r.bottom + 4 });
              }}
            >
              <Menu aria-hidden /> {t("Menü", "Menu")}
            </Button>
          </>
        ) : (
          <>
            {/* Sadeleştirme (Aşama 1): yazısız simgeler yerine iki yazılı menü. Seyrek kullanılan
                araçlar "Araçlar"da; bağlantı ve ağ ayarları "Ayarlar" menüsünde. */}
            <Button
              variant="ghost"
              className="gap-1.5 px-2.5"
              aria-haspopup="menu"
              aria-expanded={!!toolsMenu}
              title={t("Toplu ekleme, bağlantı toplayıcı, video, BitTorrent", "Bulk add, link grabber, video, BitTorrent")}
              onKeyDown={(e) => {
                if (e.key === "F4" || (e.altKey && e.key === "ArrowDown")) {
                  e.preventDefault();
                  const r = e.currentTarget.getBoundingClientRect();
                  setToolsMenu({ x: r.right - 260, y: r.bottom + 4 });
                }
              }}
              onClick={(e) => {
                const r = e.currentTarget.getBoundingClientRect();
                setToolsMenu(toolsMenu ? null : { x: r.right - 260, y: r.bottom + 4 });
              }}
            >
              <Wrench aria-hidden /> {t("Araçlar", "Tools")} <ChevronDown className="size-3.5 opacity-60" aria-hidden />
            </Button>
            <Button
              variant="ghost"
              className="gap-1.5 px-2.5"
              aria-haspopup="menu"
              aria-expanded={!!settingsMenu}
              title={t(`Ayarlar (${modKey},)`, `Settings (${modKey},)`)}
              onKeyDown={(e) => {
                if (e.key === "F4" || (e.altKey && e.key === "ArrowDown")) {
                  e.preventDefault();
                  const r = e.currentTarget.getBoundingClientRect();
                  setSettingsMenu({ x: r.right - 236, y: r.bottom + 4 });
                }
              }}
              onClick={(e) => {
                const r = e.currentTarget.getBoundingClientRect();
                setSettingsMenu(settingsMenu ? null : { x: r.right - 236, y: r.bottom + 4 });
              }}
            >
              <Settings2 aria-hidden /> {t("Ayarlar", "Settings")} <ChevronDown className="size-3.5 opacity-60" aria-hidden />
            </Button>
            <Button
              variant="ghost"
              size="icon"
              aria-label={t("Yardım", "Help")}
              aria-haspopup="menu"
              aria-expanded={!!helpMenu}
              title={t("Yardım: kılavuz (F1), kısayollar, sorun giderme", "Help: guide (F1), shortcuts, troubleshooting")}
              onKeyDown={(e) => {
                if (e.key === "F4" || (e.altKey && e.key === "ArrowDown")) {
                  e.preventDefault();
                  const r = e.currentTarget.getBoundingClientRect();
                  setHelpMenu({ x: r.right - 224, y: r.bottom + 4 });
                }
              }}
              onClick={(e) => {
                const r = e.currentTarget.getBoundingClientRect();
                setHelpMenu(helpMenu ? null : { x: r.right - 224, y: r.bottom + 4 });
              }}
            >
              <CircleHelp />
            </Button>
          </>
        )}
      </header>

      {prefill && (
        <p className="mx-4 mt-2 flex items-center gap-2 rounded-2xl bg-kart px-3.5 py-2 shadow-[0_0_0_0.5px_var(--cizgi)] text-xs text-secondary-foreground">
          <span className="min-w-0 flex-1 truncate">
            {t("Başka bir programdan geldi", "Came from another app")}{prefill.name ? t(` · ad: ${prefill.name}`, ` · name: ${prefill.name}`) : ""}{prefill.dir ? t(` · klasör: ${prefill.dir}`, ` · folder: ${prefill.dir}`) : ""}. {target === "now" ? t("Onaylamak için İndir'e basın.", "Press Download to confirm.") : t("Onaylamak için Sıraya ekle'ye basın.", "Press Add to queue to confirm.")}
          </span>
          <Button size="sm" variant="ghost" onClick={() => (setPrefill(null), setUrl(""))}>{t("Vazgeç", "Cancel")}</Button>
        </p>
      )}
      <AnimatePresence>
        {clipboard && (
          <motion.p
            initial={{ opacity: 0, y: -6 }}
            animate={{ opacity: 1, y: 0 }}
            exit={{ opacity: 0, y: -6 }}
            className="mx-4 mt-2 flex items-center gap-2 rounded-2xl bg-primary/10 px-3.5 py-2 text-xs ring-1 ring-primary/15 ring-inset"
          >
            <ClipboardPaste className="size-4 shrink-0 text-primary" aria-hidden />
            <span className="min-w-0 flex-1 truncate">
              {t("Panoda ", "Clipboard has ")}{clipboard.length > 1 ? t(`${clipboard.length} dosya bağlantısı`, `${clipboard.length} file links`) : <span className="font-medium">{decodeURIComponent(clipboard[0].split(/[?#]/)[0].split("/").pop() || clipboard[0])}</span>}{t(" var.", ".")}
            </span>
            <Button
              size="sm"
              className="h-7"
              onClick={() => {
                const links = clipboard;
                setClipboard(null);
                if (links.length === 1 && prefs?.file_info) setFileInfo({ url: links[0], when: "now" });
                else setAdding({ text: links.join("\n") });
              }}
            >
              {t("Ekle", "Add")}
            </Button>
            <Button size="sm" variant="ghost" className="h-7" onClick={() => setClipboard(null)}>{t("Yok say", "Dismiss")}</Button>
          </motion.p>
        )}
      </AnimatePresence>
      <UpdateBanner />
      {error && (
        <p role="alert" className="mx-4 mt-2 flex items-start gap-2 rounded-2xl bg-destructive/12 px-3.5 py-2 text-sm text-destructive">
          <span className="flex-1">{error}</span>
          <button type="button" onClick={() => setError(null)} aria-label={t("Kapat", "Close")}><X className="size-4" /></button>
        </p>
      )}

      {simple && <LiveHero items={items} live={live} bps={totals.bps} />}

      <div className="flex min-h-0 flex-1">
        {!simple && !sidebar.hidden && (
          <>
            <Sidebar
              width={sidebar.width}
              items={items}
              queues={queues}
              categories={categories}
              view={view}
              onView={changeView}
              onStartQueue={(q) => act(engine.startQueue(q.id))}
              onStopQueue={(q) => act(engine.stopQueue(q.id))}
              onEditQueue={setEditQueue}
              onQueueMenu={(q, x, y) => setQueueMenu({ x, y, q })}
              onEditCategories={() => setShowCategories(true)}
              onDropToQueue={(q, ids) => act(engine.moveToQueue(ids, q.id))}
            />
            <SidebarResizer width={sidebar.width} onWidth={(width) => setSidebar((s) => ({ ...s, width }))} />
          </>
        )}

        <main aria-label={t("İndirme listesi", "Download list")} className={cn("flex min-w-0 flex-1 flex-col overflow-hidden", !simple && "bg-kart shadow-[0_0_0_0.5px_var(--cizgi)]", !simple && !sidebar.hidden && "rounded-tl-[18px]")}>
          {simple ? (
            items.length > 0 && (
              <div className="flex min-h-12 min-w-0 items-center gap-2 px-4 py-1.5" role="toolbar" aria-label={t("İndirme eylemleri", "Download actions")} onKeyDown={onToolbarKey}>
                {selectedItems.length > 1 ? (
                  <>
                    <p className="mr-auto text-sm font-medium tabular-nums">{t(`${selectedItems.length} indirme seçili`, `${selectedItems.length} downloads selected`)}</p>
                    {resumable.length > 0 && (
                      <Button size="sm" variant="secondary" onClick={() => resumable.forEach((x) => act(engine.resume(x.id)))}>
                        <Play aria-hidden /> {t("Devam et", "Resume")}
                      </Button>
                    )}
                    {pausable.length > 0 && (
                      <Button size="sm" variant="secondary" onClick={() => pausable.forEach((x) => act(engine.pause(x.id)))}>
                        <Pause aria-hidden /> {t("Durdur", "Pause")}
                      </Button>
                    )}
                    <Button size="sm" variant="secondary" onClick={() => remove(selectedItems.map((x) => x.id), false)}>
                      <Trash2 aria-hidden /> {t("Listeden kaldır", "Remove from list")}
                    </Button>
                    <Button size="icon" variant="ghost" onClick={() => setSelected(new Set())} aria-label={t("Seçimi bırak", "Clear selection")} title={t("Seçimi bırak", "Clear selection")}>
                      <X />
                    </Button>
                  </>
                ) : (
                  <>
                    <Segmented
                      label={t("Gösterilenler", "Show")}
                      value={view.kind === "unfinished" || view.kind === "finished" ? view.kind : "all"}
                      onChange={(kind) => changeView({ kind })}
                      options={[
                        { value: "all", label: t("Hepsi", "All") },
                        { value: "unfinished", label: `${t("Bitmeyenler", "Unfinished")}${unfinished ? ` ${unfinished}` : ""}` },
                        { value: "finished", label: `${t("Bitenler", "Finished")}${totals.done ? ` ${totals.done}` : ""}` },
                      ]}
                    />
                    <span className="ml-auto" />
                    {waiting.length > 0 && (
                      <Button size="sm" onClick={() => new Set(waiting.map((x) => x.queue_id!)).forEach((id) => act(engine.startQueue(id)))}>
                        <Play aria-hidden /> {t(`Bekleyenleri başlat (${waiting.length})`, `Start waiting (${waiting.length})`)}
                      </Button>
                    )}
                    {totals.done > 0 && view.kind === "finished" && (
                      <Button
                        size="sm"
                        variant="ghost"
                        title={t("Yalnızca listeden silinir, dosyalar bilgisayarda kalır", "Only clears the list; the files stay on your computer")}
                        onClick={() => remove(items.filter((x) => x.status === "done").map((x) => x.id), false)}
                      >
                        <ListChecks aria-hidden /> {t("Listeyi temizle", "Clear list")}
                      </Button>
                    )}
                    <div className="relative w-44 min-w-24 shrink">
                      <Search className="pointer-events-none absolute top-1/2 left-2.5 size-4 -translate-y-1/2 text-muted-foreground" aria-hidden />
                      <label htmlFor="search" className="sr-only">{t("Ara", "Search")}</label>
                      <input
                        id="search"
                        ref={searchRef}
                        value={search}
                        onChange={(e) => setSearch(e.target.value)}
                        onKeyDown={(e) => e.key === "Escape" && setSearch("")}
                        placeholder={t("Ara", "Search")}
                        title={`${modKey}F`}
                        spellCheck={false}
                        className="h-8 w-full rounded-full bg-dolgu pr-3 pl-8 text-sm outline-none focus-visible:ring-2 focus-visible:ring-ring"
                      />
                    </div>
                  </>
                )}
              </div>
            )
          ) : (
            <div className="@container flex min-w-0 items-center gap-1 border-b border-border px-3 py-1.5" role="toolbar" aria-label={t("İndirme eylemleri", "Download actions")} onKeyDown={onToolbarKey}>
              <Button
                variant="ghost"
                size="icon"
                className="-ml-1 shrink-0 text-muted-foreground"
                aria-label={sidebar.hidden ? t("Kenar çubuğunu göster", "Show sidebar") : t("Kenar çubuğunu gizle", "Hide sidebar")}
                aria-keyshortcuts={mac ? "Alt+Meta+S" : "Control+Alt+S"}
                title={`${sidebar.hidden ? t("Kenar çubuğunu göster", "Show sidebar") : t("Kenar çubuğunu gizle", "Hide sidebar")}  ${mac ? "⌥⌘S" : "Ctrl+Alt+S"}`}
                onClick={toggleSidebar}
              >
                {sidebar.hidden ? <PanelLeftOpen /> : <PanelLeftClose />}
              </Button>
              <div className="relative mr-1 w-36 min-w-24 shrink @5xl:w-56">
                <Search className="pointer-events-none absolute top-1/2 left-2 size-4 -translate-y-1/2 text-muted-foreground" aria-hidden />
                <label htmlFor="search" className="sr-only">{t("Ara", "Search")}</label>
                <input
                  id="search"
                  ref={searchRef}
                  value={search}
                  onChange={(e) => setSearch(e.target.value)}
                  onKeyDown={(e) => e.key === "Escape" && setSearch("")}
                  placeholder={t(`Ara  ${modKey}F`, `Search  ${modKey}F`)}
                  spellCheck={false}
                  className="h-8 w-full rounded-full bg-dolgu pr-3 pl-8 text-sm outline-none focus-visible:ring-2 focus-visible:ring-ring"
                />
              </div>
              <Button variant="ghost" size="sm" className="px-2 @5xl:px-3" disabled={!resumable.length} onClick={() => resumable.forEach((x) => act(engine.resume(x.id)))} title={t("Seçilenleri sürdür (Boşluk)", "Resume selected (Space)")} aria-label={t("Sürdür", "Resume")}>
                <Play aria-hidden /> <span className="hidden @5xl:inline">{t("Sürdür", "Resume")}</span>
              </Button>
              <Button variant="ghost" size="sm" className="px-2 @5xl:px-3" disabled={!pausable.length} onClick={() => pausable.forEach((x) => act(engine.pause(x.id)))} title={t("Seçilenleri durdur (Boşluk)", "Pause selected (Space)")} aria-label={t("Durdur", "Pause")}>
                <Pause aria-hidden /> <span className="hidden @5xl:inline">{t("Durdur", "Pause")}</span>
              </Button>
              <Button variant="ghost" size="sm" className="px-2 @5xl:px-3" disabled={totals.active === 0} onClick={() => act(engine.pauseAll())} title={t("Süren her şeyi durdur", "Pause everything in progress")} aria-label={t("Tümünü durdur", "Pause all")}>
                <CircleStop aria-hidden /> <span className="hidden @5xl:inline">{t("Tümünü durdur", "Pause all")}</span>
              </Button>
              <Button variant="ghost" size="sm" className="px-2 @5xl:px-3" disabled={!selectedItems.length} onClick={() => remove(selectedItems.map((x) => x.id), false)} title={t("Listeden kaldır (Delete); dosyayla çöpe atmak için ⇧Delete", "Remove from list (Delete); move to Trash with files: ⇧Delete")} aria-label={t("Kaldır", "Remove")}>
                <Trash2 aria-hidden /> <span className="hidden @5xl:inline">{t("Kaldır", "Remove")}</span>
              </Button>
              <Button variant="ghost" size="sm" className="px-2 @5xl:px-3" disabled={!selectedItems.length} onClick={exportSelected} title={t("Seçilenleri .ef2 listesi olarak kaydet (çerezler yazılmaz)", "Save selected as an .ef2 list (cookies are not written)")} aria-label={t("Dışa aktar", "Export")}>
                <FileUp aria-hidden />
              </Button>
              <Button
                variant="ghost"
                size="sm"
                className="px-2 @5xl:px-3"
                disabled={!totals.done}
                onClick={() => remove(items.filter((x) => x.status === "done").map((x) => x.id), false)}
                title={t("Bitmiş indirmeleri listeden kaldır (dosyalar kalır)", "Remove finished downloads from the list (files are kept)")} aria-label={t("Bitenleri kaldır", "Remove finished")}
              >
                <ListChecks aria-hidden /> <span className="hidden @5xl:inline">{t("Bitenleri kaldır", "Remove finished")}</span>
              </Button>
              <span className="ml-auto flex shrink-0 items-center gap-1">
                {currentQueue && sort === null && (
                  <>
                    <Button
                      variant="ghost"
                      size="icon"
                      className="@6xl:hidden"
                      disabled={!selectedItems.length}
                      aria-label={t("Sırada taşı", "Move in queue")}
                      title={t("Seçilenleri kuyrukta taşı", "Move selected in the queue")}
                      aria-haspopup="menu"
                      aria-expanded={!!orderMenu}
                      onClick={(e) => {
                        const r = e.currentTarget.getBoundingClientRect();
                        setOrderMenu(orderMenu ? null : { x: r.right - 200, y: r.bottom + 4 });
                      }}
                    >
                      <ArrowUpDown />
                    </Button>
                    <span className="hidden items-center gap-1 @6xl:flex">
                    <Button variant="ghost" size="icon" disabled={!selectedItems.length} onClick={() => shift("top")} aria-label={t("Sıranın başına", "Move to top of queue")} title={t("Sıranın başına", "Move to top of queue")}><ChevronsUp /></Button>
                    <Button variant="ghost" size="icon" disabled={!selectedItems.length} onClick={() => shift("up")} aria-label={t("Bir yukarı", "Move up")} title={t("Bir yukarı", "Move up")}><ArrowUpNarrowWide /></Button>
                    <Button variant="ghost" size="icon" disabled={!selectedItems.length} onClick={() => shift("down")} aria-label={t("Bir aşağı", "Move down")} title={t("Bir aşağı", "Move down")}><ArrowDownWideNarrow /></Button>
                    <Button variant="ghost" size="icon" disabled={!selectedItems.length} onClick={() => shift("bottom")} aria-label={t("Sıranın sonuna", "Move to bottom of queue")} title={t("Sıranın sonuna", "Move to bottom of queue")}><ChevronsDown /></Button>
                    </span>
                  </>
                )}
                {toolbarQueue && (
                  <div className="inline-flex items-center">
                    <Button
                      size="sm"
                      variant={toolbarQueue.running ? "secondary" : "default"}
                      className="rounded-r-none"
                      aria-label={toolbarQueue.running ? t(`${queueName(toolbarQueue)} kuyruğunu durdur`, `Pause ${queueName(toolbarQueue)}`) : t(`${queueName(toolbarQueue)} kuyruğunu başlat`, `Start ${queueName(toolbarQueue)}`)}
                      title={
                        t(`${queueName(toolbarQueue)} — aynı anda en çok ${toolbarQueue.max_active}`, `${queueName(toolbarQueue)} — up to ${toolbarQueue.max_active} at a time`) +
                        (whenDoneText(toolbarQueue) ? t(` · Bitince: ${whenDoneText(toolbarQueue)}`, ` · When done: ${whenDoneText(toolbarQueue)}`) : "")
                      }
                      onClick={() => act(toolbarQueue.running ? engine.stopQueue(toolbarQueue.id) : engine.startQueue(toolbarQueue.id))}
                    >
                      {toolbarQueue.running ? <Square aria-hidden /> : <Play aria-hidden />}
                      <span className="hidden @3xl:inline">{toolbarQueue.running ? t("Kuyruğu durdur", "Pause queue") : t("Kuyruğu başlat", "Start queue")}</span>
                      <WhenDoneMark q={toolbarQueue} className="opacity-80" />
                    </Button>
                    <Button
                      size="icon"
                      variant={toolbarQueue.running ? "secondary" : "default"}
                      className="h-8 w-7 rounded-l-none border-l border-current/15 px-0"
                      aria-label={t("Tüm kuyruklar menüsü", "All queues menu")}
                      aria-haspopup="menu"
                      aria-expanded={!!queueMenu}
                      title={t("Tüm kuyrukları başlat / durdur ve zamanlayıcı", "Start / stop any queue and scheduler")}
                      onClick={(e) => {
                        const r = e.currentTarget.getBoundingClientRect();
                        setQueueMenu(queueMenu ? null : { x: r.right - 240, y: r.bottom + 4 });
                      }}
                    >
                      <ChevronDown className="size-3.5" aria-hidden />
                    </Button>
                  </div>
                )}
              </span>
            </div>
          )}

          <AnimatePresence initial={false}>
            {filterCount > 0 && (
              <motion.div
                key="filters"
                initial={{ height: 0, opacity: 0 }}
                animate={{ height: "auto", opacity: 1 }}
                exit={{ height: 0, opacity: 0 }}
                transition={{ duration: 0.18, ease: [0.2, 0.9, 0.3, 1] }}
                className="shrink-0 overflow-hidden border-b border-border"
              >
                <div className="flex flex-wrap items-center gap-1.5 px-3 py-1.5" role="group" aria-label={t("Etkin süzgeçler", "Active filters")}>
                  <FilterIcon className="size-3.5 text-primary" aria-hidden />
                  {(Object.entries(filters) as [ColumnId, Filter | undefined][]).filter((e): e is [ColumnId, Filter] => isActive(e[1])).map(([id, f]) => (
                    <span key={id} className="flex h-6 items-center gap-0.5 rounded-full bg-primary/10 pr-0.5 pl-2.5 text-xs text-primary ring-1 ring-primary/20 ring-inset">
                      <button
                        type="button"
                        className="max-w-56 truncate outline-none focus-visible:underline"
                        title={t("Süzgeci düzenle", "Edit filter")}
                        onClick={(e) => {
                          const r = e.currentTarget.getBoundingClientRect();
                          setFilterOpen({ id, x: r.left, y: r.bottom + 4 });
                        }}
                      >
                        {describe(id, f, ctx)}
                      </button>
                      <button type="button" className="grid size-5 place-items-center rounded-full outline-none hover:bg-primary/15 focus-visible:ring-2 focus-visible:ring-ring" aria-label={t(`${DEF[id].label} süzgecini kaldır`, `Remove ${DEF[id].label} filter`)} onClick={() => setFilter(id, undefined)}>
                        <X className="size-3" aria-hidden />
                      </button>
                    </span>
                  ))}
                  <button type="button" className="ml-1 rounded-md px-1.5 py-0.5 text-xs text-muted-foreground outline-none hover:bg-accent hover:text-foreground focus-visible:ring-2 focus-visible:ring-ring" onClick={() => setFilters({})}>
                    {t("Tümünü temizle", "Clear all")}
                  </button>
                  <span className="ml-auto text-xs tabular-nums text-muted-foreground">{visible.length} / {inScope.length}</span>
                </div>
              </motion.div>
            )}
          </AnimatePresence>

          {!listLoaded || !prefs ? (
            <div className="flex-1" />
          ) : emptyReason === "none" ? (
            <Welcome onPaste={() => void pasteLink()} onVideo={() => setVideoDialog({ tab: "video" })} onBrowser={() => setSettings("browsers")} />
          ) : visible.length === 0 ? (
            <div id="download-list" tabIndex={-1} className="flex flex-1 flex-col items-center justify-center gap-2.5 px-6 text-center text-muted-foreground outline-none">
              {(() => {
                const activeCat = view.kind === "category" ? categories.find((c) => c.id === view.id) : undefined;
                const EmptyIcon =
                  emptyReason === "filter"
                    ? FilterX
                    : emptyReason === "search"
                      ? SearchX
                      : view.kind === "unfinished"
                          ? CheckCircle2
                          : view.kind === "finished"
                            ? FolderOpen
                            : view.kind === "queue"
                              ? currentQueue?.kind === "sync"
                                ? RefreshCw
                                : ListOrdered
                              : activeCat
                                ? (ICONS[activeCat.id] ?? Folder)
                                : ArrowDownToLine;
                return (
                  <span className="grid size-12 place-items-center rounded-2xl bg-muted/70 text-muted-foreground" aria-hidden>
                    <EmptyIcon className="size-6 opacity-75" />
                  </span>
                );
              })()}
              {emptyReason === "filter" && (
                <>
                  <p className="text-sm font-medium text-foreground/85">{t("Süzgeçlere uyan indirme yok", "No downloads match the filters")}</p>
                  <p className="max-w-sm text-xs">{t("Etkin sütun süzgeçleri tüm indirmeleri gizliyor.", "Active column filters are hiding all downloads.")}</p>
                  <Button size="sm" variant="secondary" onClick={() => setFilters({})}>{t("Süzgeçleri temizle", "Clear filters")}</Button>
                </>
              )}
              {emptyReason === "search" && (
                <>
                  <p className="text-sm font-medium text-foreground/85">{t(`"${search.trim()}" aramasına uyan indirme yok`, `No downloads match "${search.trim()}"`)}</p>
                  <p className="max-w-sm text-xs">{t("Dosya adı, site, açıklama ve bağlantılar içinde arandı.", "Searched file names, hosts, notes, and links.")}</p>
                  <Button size="sm" variant="secondary" onClick={() => setSearch("")}>{t("Aramayı temizle", "Clear search")}</Button>
                </>
              )}
              {emptyReason === "view" && (
                <>
                  <p className="text-sm font-medium text-foreground/85">
                    {view.kind === "unfinished"
                      ? t("Bekleyen ya da süren indirme yok", "No active or pending downloads")
                      : view.kind === "finished"
                        ? t("Henüz tamamlanan indirme yok", "No completed downloads yet")
                        : view.kind === "queue" && currentQueue
                          ? t(`"${queueName(currentQueue)}" kuyruğunda indirme yok`, `No downloads in "${queueName(currentQueue)}"`)
                          : view.kind === "category"
                            ? (() => {
                                const c = categories.find((x) => x.id === view.id);
                                return c ? t(`"${categoryName(c)}" kategorisinde indirme yok`, `No downloads in "${categoryName(c)}"`) : t("Bu kategoride indirme yok", "No downloads in this category");
                              })()
                            : t("Bu görünümde indirme yok", "No downloads in this view")}
                  </p>
                  <p className="max-w-sm text-xs">
                    {view.kind === "queue"
                      ? t("Satırları kenardaki kuyruğa sürükleyebilir veya eklerken \"Sonra\" seçebilirsiniz.", "Drag rows onto the queue in the sidebar, or choose \"Later\" when adding.")
                      : view.kind === "unfinished"
                        ? t("Tüm indirmeleriniz tamamlanmış durumda.", "All of your downloads are finished.")
                        : t("Tüm indirmeleri görmek için görünümü değiştirebilirsiniz.", "Switch to All to see every download.")}
                  </p>
                  <Button size="sm" variant="secondary" onClick={() => changeView({ kind: "all" })}>{t("Tümünü göster", "Show all")}</Button>
                </>
              )}
            </div>
          ) : simple ? (
            <SimpleList
              items={visible}
              selected={selected}
              focus={focus}
              onSelect={(ids, f) => {
                setSelected(ids);
                setFocus(f);
              }}
              onPause={(it) => act(engine.pause(it.id))}
              onResume={(it) => act(engine.resume(it.id))}
              onOpen={(it) => act(engine.openFile(it.path!))}
              onReveal={(it) => act(engine.reveal(it.path!))}
              onAgain={(it) => act(engine.redownload(it.id))}
              onNewLink={(it) => setPropsOpen({ id: it.id, focusLink: true })}
              onFix={applyFix}
              onDoubleClick={doubleClick}
              onProperties={(it) => setPropsOpen({ id: it.id })}
              onRename={(it) => setPropsOpen({ id: it.id, focusName: true })}
              onMenu={(it, x, y) => setMenu({ x, y, ids: selected.has(it.id) ? [...selected] : [it.id] })}
              onDelete={(withFile) => remove(selectedItems.map((x) => x.id), withFile)}
              onTogglePause={togglePause}
            />
          ) : (
            <DownloadTable
              items={visible}
              ctx={ctx}
              columns={columns}
              onColumns={setColumns}
              onHeaderMenu={(id, x, y) => setHeaderMenu({ id, x, y })}
              onColumnsDialog={() => setShowColumns(true)}
              filters={filters}
              onFilter={(id, x, y) => setFilterOpen({ id, x, y })}
              sort={sort}
              onSort={(k) => setSort((s) => nextSort(s, k))}
              selected={selected}
              focus={focus}
              onSelect={(ids, f) => {
                setSelected(ids);
                setFocus(f);
              }}
              onActivate={activate}
              onDoubleClick={doubleClick}
              onProperties={(it) => setPropsOpen({ id: it.id })}
              onRename={(it) => setPropsOpen({ id: it.id, focusName: true })}
              onMove={(it) => moveTo(selected.has(it.id) ? selectedItems : [it])}
              onMenu={(it, x, y) => setMenu({ x, y, ids: selected.has(it.id) ? [...selected] : [it.id] })}
              onDelete={(withFile) => remove(selectedItems.map((x) => x.id), withFile)}
              onTogglePause={togglePause}
              onReorder={currentQueue && sort === null ? reorder : undefined}
            />
          )}

          <footer role="status" className="flex items-center gap-3 px-5 py-1.5 text-xs text-muted-foreground tabular-nums" aria-live="polite">
            {!simple && <span className="shrink-0 whitespace-nowrap">
              {t(`${visible.length} gösteriliyor`, `${visible.length} shown`)}{selectedItems.length ? t(` · ${selectedItems.length} seçili`, ` · ${selectedItems.length} selected`) : ""}
              {!sameView(view, { kind: "all" }) || search.trim() ? t(` · toplam ${items.length}`, ` · ${items.length} total`) : ""}
            </span>}
            {totals.missing > 0 && (
              <button type="button" className="shrink-0 whitespace-nowrap underline-offset-2 hover:underline" onClick={() => act(engine.deleteMissing())}>
                {t(`${totals.missing} dosya diskte yok · listeden temizle`, `${totals.missing} ${plural(totals.missing, "", "file", "files")} missing from disk · remove from list`)}
              </button>
            )}
            {info && <span className="min-w-0 truncate text-foreground" title={info}>{info}</span>}
            <span className={cn("ml-auto shrink-0 whitespace-nowrap", totals.active > 0 && "text-foreground")}>{totals.active > 0 ? (simple ? "" : t(`${totals.active} indirme sürüyor · ${formatSpeed(totals.bps)}`, `${totals.active} downloading · ${formatSpeed(totals.bps)}`)) : t("Boşta", "Idle")}</span>
            <SpeedLimitButton refreshKey={settings} onMore={() => setSettings("throttle")} />
          </footer>
        </main>

        {!simple && selectedItems.length > 0 && (
          <Suspense fallback={null}>
            <Inspector
              items={selectedItems}
              queues={queues}
              categories={categories}
              onSettings={setSettingsFor}
              onFix={applyFix}
              onProperties={(it) => setPropsOpen({ id: it.id })}
              onDelete={(withFile) => remove(selectedItems.map((x) => x.id), withFile)}
              onError={setError}
            />
          </Suspense>
        )}
      </div>

      <Suspense fallback={null}>
      <AnimatePresence>
        {confirmDelete && <DeleteDialog names={confirmDelete.names} withFile={confirmDelete.withFile} onConfirm={confirmRemove} onClose={() => setConfirmDelete(null)} />}
      </AnimatePresence>
      <AnimatePresence>{toast && <UndoToast text={toast.text} onUndo={undo} onClose={() => setToast(null)} />}</AnimatePresence>
      <AnimatePresence>
        {torrentDialog && <TorrentDialog initialMagnet={torrentDialog.magnet} initialFile={torrentDialog.file} onClose={() => (setTorrentDialog(null), refreshAdvanced())} />}
      </AnimatePresence>
      <AnimatePresence>
        {videoDialog && <VideoDialog
            key={`${videoDialog.tab ?? ""}${videoDialog.url ?? ""}`}
            initialUrl={videoDialog.url}
            initialTab={videoDialog.tab}
            queueId={videoDialog.queueId}
            gallery={videoDialog.gallery}
            onAdded={(text, id) => {
              setVideoDialog(null);
              setError(null);
              setInfo(text);
              if (id === undefined) return;
              setSelected(new Set([id]));
              setFocus(id);
            }}
            onClose={() => setVideoDialog(null)}
          />}
      </AnimatePresence>
      <AnimatePresence>
        {remoteDialog && <RemoteDialog initialTarget={remoteDialog.target} onClose={() => (setRemoteDialog(null), refreshAdvanced())} />}
      </AnimatePresence>
      <AnimatePresence>{showStats && <StatsDialog onClose={() => setShowStats(false)} />}</AnimatePresence>
      <AnimatePresence>
        {showServerMap && (
          <Suspense fallback={null}>
            <LazyServerMapDialog items={items} onClose={() => setShowServerMap(false)} />
          </Suspense>
        )}
      </AnimatePresence>
      <AnimatePresence>
        {settings && (
          <SettingsDialog
            page={settings}
            items={items}
            pageShown={(p) => !PAGE_FEATURE[p] || advanced(PAGE_FEATURE[p])}
            onClose={() => {
              setSettings(null);
              engine.getPreferences().then(setPrefs);
              reloadCategories();
              refreshAdvanced();
            }}
            onDiagnose={() => setDiagnose({ url: "", id: null })}
            onImported={() => {
              engine.getPreferences().then(setPrefs);
              reloadCategories();
            }}
          />
        )}
      </AnimatePresence>
      <AnimatePresence>
        {showPalette && (
          <CommandPalette
            onClose={() => setShowPalette(false)}
            commands={([
              { id: "add", label: t("Yeni indirme / Toplu ekle", "New download / Bulk add"), group: t("Ekle", "Add"), hint: `${modKey}N`, run: () => setAdding({}) },
              { id: "grab", label: t("Bağlantı toplayıcı", "Link grabber"), group: t("Araçlar", "Tools"), hint: isMac ? "⇧⌘G" : "Ctrl+Shift+G", run: () => setGrabber({}) },
              { id: "video", label: t("Video indir", "Download video"), group: t("Medya", "Media"), keywords: "yt-dlp hls dash youtube ses canlı audio live", run: () => setVideoDialog({ tab: "video" }) },
              { id: "gallery", label: t("Resim galerisi indir", "Download image gallery"), group: t("Medya", "Media"), keywords: "gallery-dl flickr imgur pixiv resim fotoğraf albüm image photo album", run: () => setVideoDialog({ tab: "gallery" }) },
              { id: "torrent", label: t("BitTorrent, Magnet ve RSS", "BitTorrent, Magnet & RSS"), group: t("Araçlar", "Tools"), keywords: "magnet torrent rss", run: () => setTorrentDialog({}) },
              { id: "stats", label: t("İstatistikler (Gün/Hafta/Ay)", "Statistics dashboard"), group: t("Görünüm", "View"), keywords: "speed hosts success rate", run: () => setShowStats(true) },
              { id: "pipeline", label: t("Kural motoru, bildirimler ve antivirüs", "Rule pipeline, notifications & AV"), group: t("Otomasyon", "Automation"), keywords: "ntfy telegram discord webhook clamav", run: () => setSettings("pipeline") },
              { id: "remote", label: t("Uzaktan kontrol ve Cihaza Gönder", "Remote control & Send to device"), group: t("Ağ", "Network"), keywords: "lan qr pair docker", run: () => setRemoteDialog({}) },
              { id: "automation", label: t("Otomasyon API, aria2 ve MCP", "Automation API, aria2 & MCP"), group: t("Otomasyon", "Automation"), keywords: "rpc token mcp", run: () => setSettings("automation") },
              { id: "accounts", label: t("Hesaplar, Debrid ve site girişleri", "Accounts, Debrid & site logins"), group: t("Ayarlar", "Settings"), run: () => setSettings("accounts") },
              { id: "browsers", label: t("Tarayıcı uzantısı", "Browser extension"), group: t("Ayarlar", "Settings"), run: () => setSettings("browsers") },
              { id: "connections", label: t("Bağlantılar ve site kuralları", "Connections & site rules"), group: t("Ayarlar", "Settings"), run: () => setSettings("connections") },
              { id: "network", label: t("Ağ, proxy ve DNS ayarları", "Network, proxy & DNS"), group: t("Ayarlar", "Settings"), run: () => setSettings("network") },
              { id: "general", label: t("Genel ayarlar ve temalar", "General settings & themes"), group: t("Ayarlar", "Settings"), hint: `${modKey},`, run: () => setSettings("general") },
              { id: "mini", label: t("Mini pencereyi aç / kapat", "Show / hide mini window"), group: t("Görünüm", "View"), keywords: "küçük yüzen small floating always on top", hint: isMac ? "⌥⌘M" : "Ctrl+Alt+M", run: () => void engine.miniToggle() },
              { id: "pause-all", label: t("Tüm indirmeleri duraklat", "Pause all downloads"), group: t("Denetim", "Control"), run: () => act(engine.pauseAll()) },
              { id: "diagnose", label: t("Neden indiremiyorum? (Ağ teşhisi)", "Network diagnostics"), group: t("Yardım", "Help"), run: () => setDiagnose({ url: "", id: null }) },
              {
                id: "import-manager",
                label: t("Başka yöneticiden içe aktar (aria2 / JD / Motrix / Tarayıcı)", "Import from aria2 / JDownloader / Motrix / Browser"),
                group: t("İçe Aktar", "Import"),
                keywords: "aria2 jdownloader crawljob motrix history",
                run: () =>
                  act(
                    engine.importManagerFile(true).then((b) => {
                      if (!b) return;
                      const r = b;
                      const added = r.added;
                      const skipped = r.skipped + r.failed;
                      const parts = [t(`${added} görev eklendi, ${skipped} atlandı (${r.source}).`, `Added ${added} tasks, skipped ${skipped} (${r.source}).`)];
                      if (r.dir_fallbacks) {
                        parts.push(
                          t(
                            `${r.dir_fallbacks} görevin klasörü güvenli değildi, varsayılan klasöre yazılacak: ${r.default_dir}`,
                            `${r.dir_fallbacks} tasks had an unsafe folder and will use the default folder: ${r.default_dir}`,
                          ),
                        );
                      }
                      if (r.problems.length) parts.push(`${t("Nedenler", "Reasons")}: ${r.problems.slice(0, 5).join(" · ")}`);
                      setInfo(parts.join(" "));
                    }),
                  ),
              },
              {
                id: "metered-check",
                label: t("Ölçülü bağlantı (Hotspot) durumunu denetle", "Check metered connection (Hotspot) status"),
                group: t("Ağ", "Network"),
                keywords: "metered hotspot low data",
                run: () =>
                  act(
                    engine.meteredStatus().then((ms) => setInfo(`${ms.is_metered ? t("Ölçülü bağlantı", "Metered") : t("Normal ağ", "Unmetered")}: ${ms.reason}`)),
                  ),
              },
              {
                id: "encrypted-sync",
                label: t("Şifreli ayar eşitlemesi…", "Encrypted settings sync…"),
                group: t("Ayarlar", "Settings"),
                keywords: "sync icloud syncthing nextcloud encrypted backup",
                run: () => setSettings("sync"),
              },
              {
                id: "server-map-3d",
                label: t("Sunucu haritası (3D)…", "Server map (3D)…"),
                group: t("Araçlar", "Tools"),
                keywords: "map globe 3d geo server location world",
                run: () => setShowServerMap(true),
              },
              {
                id: "throttle-quota",
                label: t("Hız sınırlayıcı ve veri kotası…", "Speed limiter & data quota…"),
                group: t("Ağ", "Network"),
                keywords: "speed limit throttle quota bandwidth c11 c12",
                run: () => setSettings("throttle"),
              },
              {
                id: "wasm-plugins",
                label: t("WASM eklentileri ve katalog…", "WASM plugins & catalog…"),
                group: t("Araçlar", "Tools"),
                keywords: "wasm plugin extension catalog sandbox",
                run: () => setSettings("plugins"),
              },
              ...queues.map((q): PaletteCommand => ({
                id: `q-${q.id}`,
                label: q.running
                  ? t(`Kuyruğu durdur: ${queueName(q)}`, `Stop queue: ${queueName(q)}`)
                  : t(`Kuyruğu başlat: ${queueName(q)}`, `Start queue: ${queueName(q)}`),
                group: t("Kuyruklar", "Queues"),
                run: () => act(q.running ? engine.stopQueue(q.id) : engine.startQueue(q.id)),
              })),
              // Kılavuzun "Ne yapmak istiyorsunuz?" tarifleri: "gece", "yavaş" yazınca çıkar; seçilince yardım o tarife kayar.
              ...RECIPES.map((r): PaletteCommand => ({
                id: `recipe-${r.id}`,
                label: recipeTitle(r),
                group: t("Nasıl yapılır", "How to"),
                keywords: r.keywords,
                run: () => setHelp({ doc: "kilavuz", topic: RECIPE_TOPIC, heading: recipeTitle(r) }),
              })),
              {
                id: "show-advanced",
                label: simple ? t("Gelişmiş görünüme geç", "Switch to the advanced view") : t("Sade görünüme dön", "Back to the simple view"),
                group: t("Görünüm", "View"),
                keywords: "gelişmiş sade basit advanced simple torrent rss otomasyon automation uzaktan remote eklenti plugin istatistik statistics harita map kuyruk queue sütun column",
                run: () => void showAdvanced(simple),
              },
            ].filter((c): c is PaletteCommand => !!c && (!COMMAND_FEATURE[c.id] || advanced(COMMAND_FEATURE[c.id]))) as PaletteCommand[])}
          />
        )}
      </AnimatePresence>
      <AnimatePresence>
        {grabber && (
          <LinkGrabberDialog
            key={grabber.cnl ? `cnl-${grabber.cnl.id}` : "grab"}
            initialInput={grabber.initial}
            initialCnl={grabber.cnl}
            defaultDir=""
            queues={queues}
            onClose={() => setGrabber(null)}
            onAdded={({ added, skipped }) => {
              setInfo(
                skipped > 0
                  ? t(`${added} indirme eklendi, ${skipped} yinelenen atlandı.`, `Added ${added} downloads, skipped ${skipped} duplicates.`)
                  : t(`${added} indirme eklendi.`, `Added ${added} downloads.`),
              );
            }}
          />
        )}
      </AnimatePresence>
      <AnimatePresence>
        {cnlQueue[0] && (
          <CnlApprovalDialog
            submission={cnlQueue[0]}
            onDecision={(decision) => {
              const cur = cnlQueue[0];
              setCnlQueue((q) => q.filter((x) => x.id !== cur.id));
              void engine.cnlDecide(cur.id, decision);
            }}
          />
        )}
      </AnimatePresence>
      <AnimatePresence>
        {adding && (
          <AddDialog
            queues={queues}
            initialText={adding.text}
            initialList={adding.list}
            initialTab={adding.tab}
            initialWhen={adding.when}
            fileInfo={!!prefs?.file_info}
            onSingle={(u, when) => {
              setAdding(null);
              setFileInfo({ url: u, when });
            }}
            onDone={bulkDone}
            onClose={() => setAdding(null)}
          />
        )}
      </AnimatePresence>
      <AnimatePresence>
        {fileInfo && (
          <FileInfoDialog
            key={fileInfo.url}
            url={fileInfo.url}
            name={fileInfo.name}
            dir={fileInfo.dir}
            simple={simple}
            queues={queues}
            categories={categories}
            queueId={fileInfo.when === "now" ? null : Number(fileInfo.when)}
            onClose={() => setFileInfo(null)}
            onCategoriesChanged={reloadCategories}
            onPeek={(name) => {
              setZipFor({ url: fileInfo.url, name });
              setFileInfo(null);
            }}
            onAdded={(r, dup) => {
              setFileInfo(null);
              if (dup) setDuplicates((d) => [...d, dup]);
              else if (r && r.status === "queued") setInfo(simple ? t("Listeye eklendi. Bekleyenleri başlat ya da satırdaki Şimdi indir ile başlar.", "Added to the list. Start it with Start waiting, or Download now on its row.") : t("Kuyruğa eklendi.", "Added to the queue."));
              engine.getPreferences().then(setPrefs);
            }}
          />
        )}
      </AnimatePresence>
      <AnimatePresence>
        {dropping && (
          <motion.div
            initial={{ opacity: 0 }}
            animate={{ opacity: 1 }}
            exit={{ opacity: 0 }}
            className="pointer-events-none absolute inset-2 z-40 grid place-items-center rounded-2xl border-2 border-dashed border-primary/60 bg-background/92"
          >
            <div className="grid place-items-center gap-2 text-center">
              <span className="grid size-14 place-items-center rounded-2xl bg-primary/10 text-primary"><ArrowDownToLine className="size-7" aria-hidden /></span>
              <p className="text-sm font-medium">{t("Bağlantıları ya da liste dosyasını bırak", "Drop links or a list file")}</p>
              <p className="text-xs text-muted-foreground">{t(".ef2 · .txt · adresler", ".ef2 · .txt · addresses")}</p>
            </div>
          </motion.div>
        )}
      </AnimatePresence>
      <AnimatePresence>{after && <AfterQueueDialog pending={after} />}</AnimatePresence>
      <AnimatePresence>{(crashNew || showCrash) && <CrashReportsDialog onClose={() => (dismissCrash(), setShowCrash(false))} />}</AnimatePresence>
      <AnimatePresence>{showShortcuts && <ShortcutsDialog onClose={() => setShowShortcuts(false)} />}</AnimatePresence>
      <AnimatePresence>{showReport && <ReportDialog onClose={() => setShowReport(false)} onCrashReports={() => (setShowReport(false), setShowCrash(true))} />}</AnimatePresence>
      <AnimatePresence>{about && <AboutDialog tab={about} onClose={() => setAbout(null)} />}</AnimatePresence>
      {mainMenu && (
        <ContextMenu
          x={mainMenu.x}
          y={mainMenu.y}
          label={t("Menü", "Menu")}
          onClose={() => setMainMenu(null)}
          entries={[
            { label: t("Birden çok bağlantı ekle…", "Add several links…"), icon: ListPlus, hint: `${modKey}N`, onSelect: () => setAdding({}) },
            { label: t("Bir sayfadaki dosyaları bul…", "Find the files on a page…"), icon: Package, hint: isMac ? "⇧⌘G" : "Ctrl+Shift+G", onSelect: () => setGrabber({}) },
            ...(advanced("torrent") ? [{ label: t("BitTorrent, Magnet ve RSS…", "BitTorrent, Magnet & RSS…"), icon: Magnet, onSelect: () => setTorrentDialog({}) }] : []),
            { label: t("Tarayıcıyı bağla…", "Connect browser…"), icon: Globe, onSelect: () => setSettings("browsers") },
            "sep",
            { label: t("İndirme klasörünü aç", "Open the download folder"), icon: FolderOpen, onSelect: () => act(engine.defaultDir().then(engine.reveal)) },
            { label: t("Mini pencere", "Mini window"), icon: PictureInPicture2, toggle: true, checked: miniOpen, hint: isMac ? "⌥⌘M" : "Ctrl+Alt+M", onSelect: () => void engine.miniToggle() },
            "sep",
            { label: t("Ayarlar…", "Settings…"), icon: Settings2, hint: `${modKey},`, onSelect: () => setSettings("general") },
            { label: t("Yardım", "Help"), icon: CircleHelp, submenu: helpEntries },
            "sep",
            { label: t("Gelişmiş görünüm", "Advanced view"), icon: SlidersHorizontal, toggle: true, checked: false, onSelect: () => void showAdvanced() },
          ]}
        />
      )}
      {settingsMenu && (
        <ContextMenu
          x={settingsMenu.x}
          y={settingsMenu.y}
          label={t("Ayarlar", "Settings")}
          onClose={() => setSettingsMenu(null)}
          entries={[
            { label: t("Ayarlar…", "Settings…"), icon: Settings2, hint: `${modKey},`, onSelect: () => setSettings("general") },
            { label: t("Kategoriler…", "Categories…"), icon: Tags, onSelect: () => setShowCategories(true) },
            { label: t("Sütunlar…", "Columns…"), icon: Columns3, onSelect: () => setShowColumns(true) },
            "sep",
            { label: t("Bırakma hedefi penceresi", "Floating drop target"), icon: Target, toggle: true, checked: dropTargetOpen, hint: isMac ? "⌥⌘D" : "Ctrl+Alt+D", onSelect: () => void engine.dropTargetToggle() },
            { label: t("Mini pencere", "Mini window"), icon: PictureInPicture2, toggle: true, checked: miniOpen, hint: isMac ? "⌥⌘M" : "Ctrl+Alt+M", onSelect: () => void engine.miniToggle() },
            "sep",
            { label: t("Gelişmiş görünüm", "Advanced view"), icon: SlidersHorizontal, toggle: true, checked: true, onSelect: () => void showAdvanced(false) },
          ]}
        />
      )}
      {toolsMenu && (
        <ContextMenu
          x={toolsMenu.x}
          y={toolsMenu.y}
          label={t("Araçlar", "Tools")}
          onClose={() => setToolsMenu(null)}
          entries={[
            { label: t("Toplu ekle, şablon, liste dosyası…", "Bulk add, pattern, list file…"), icon: ListPlus, hint: `${modKey}N`, onSelect: () => setAdding({}) },
            { label: t("Bağlantı toplayıcı…", "Link grabber…"), icon: Package, hint: isMac ? "⇧⌘G" : "Ctrl+Shift+G", onSelect: () => setGrabber({}) },
            { label: t("Video indir…", "Download video…"), icon: Film, onSelect: () => setVideoDialog({}) },
            ...(advanced("torrent") ? [{ label: t("BitTorrent, Magnet ve RSS…", "BitTorrent, Magnet & RSS…"), icon: Magnet, onSelect: () => setTorrentDialog({}) }] : []),
            "sep",
            { label: t("Bırakma hedefi penceresi", "Floating drop target"), icon: Target, toggle: true, checked: dropTargetOpen, hint: isMac ? "⌥⌘D" : "Ctrl+Alt+D", onSelect: () => void engine.dropTargetToggle() },
            { label: t("Mini pencere", "Mini window"), icon: PictureInPicture2, toggle: true, checked: miniOpen, hint: isMac ? "⌥⌘M" : "Ctrl+Alt+M", onSelect: () => void engine.miniToggle() },
          ]}
        />
      )}
      {orderMenu && (
        <ContextMenu
          x={orderMenu.x}
          y={orderMenu.y}
          label={t("Sırada taşı", "Move in queue")}
          onClose={() => setOrderMenu(null)}
          entries={[
            { label: t("Sıranın başına", "Move to top of queue"), icon: ChevronsUp, onSelect: () => shift("top") },
            { label: t("Bir yukarı", "Move up"), icon: ArrowUpNarrowWide, onSelect: () => shift("up") },
            { label: t("Bir aşağı", "Move down"), icon: ArrowDownWideNarrow, onSelect: () => shift("down") },
            { label: t("Sıranın sonuna", "Move to bottom of queue"), icon: ChevronsDown, onSelect: () => shift("bottom") },
          ]}
        />
      )}
      {queueMenu && (
        <ContextMenu
          x={queueMenu.x}
          y={queueMenu.y}
          label={t("Kuyruklar", "Queues")}
          onClose={() => setQueueMenu(null)}
          entries={[
            ...whenDoneEntries(queueMenu.q ?? toolbarQueue),
            ...queues.map((q): MenuEntry => ({
              label: q.running ? t(`Durdur: ${queueName(q)}`, `Stop: ${queueName(q)}`) : t(`Başlat: ${queueName(q)}`, `Start: ${queueName(q)}`),
              icon: q.running ? Square : Play,
              onSelect: () => act(q.running ? engine.stopQueue(q.id) : engine.startQueue(q.id)),
            })),
            "sep",
            {
              label: t("Zamanlayıcı / Düzenle", "Scheduler / Edit"),
              icon: Clock,
              submenu: [
                ...queues.map((q): MenuEntry => ({
                  label: queueName(q),
                  icon: q.kind === "sync" ? RefreshCw : ListOrdered,
                  onSelect: () => setEditQueue(q),
                })),
                "sep",
                { label: t("Yeni kuyruk…", "New queue…"), icon: Plus, onSelect: () => setEditQueue(null) },
              ],
            },
            { label: t("Tümünü durdur", "Stop all"), icon: CircleStop, disabled: totals.active === 0 && !queues.some((q) => q.running), onSelect: () => { queues.filter((q) => q.running).forEach((q) => act(engine.stopQueue(q.id))); act(engine.pauseAll()); } },
          ]}
        />
      )}
      {helpMenu && (
        <ContextMenu
          x={helpMenu.x}
          y={helpMenu.y}
          label={t("Yardım", "Help")}
          onClose={() => setHelpMenu(null)}
          entries={helpEntries}
        />
      )}
      <AnimatePresence>{setup && <SetupDialog onClose={(connect) => (setSetup(false), connect && setSettings("browsers"))} />}</AnimatePresence>
      <AnimatePresence>
        {help !== undefined && (
          <HelpDialog
            key={help.doc}
            doc={help.doc}
            topic={help.topic}
            heading={help.heading}
            onClose={() => setHelp(undefined)}
            onAction={(a: HelpAction) => {
              // Saat ve günlük sistemde açılır; rehber açık kalır.
              if (a === "clock") return act(engine.openClockSettings());
              if (a === "logs") return act(engine.revealLogs());
              if (a.startsWith("help-")) return setHelp({ doc: "sorun", topic: a.slice(5) });
              setHelp(undefined);
              if (a === "diagnose") setDiagnose({ url: "", id: null });
              else if (a === "add") setAdding({});
              else if (a === "categories") setShowCategories(true);
              else if (a === "network") setSettings("network");
              else if (a === "general") setSettings("general");
              else if (a === "connections") setSettings("connections");
              else if (a === "throttle") setSettings("throttle");
              else if (a === "tools") setVideoDialog({ tab: "tools" });
              else if (a === "queue") setEditQueue(queues.find((q) => q.id === MAIN_QUEUE) ?? queues[0] ?? null);
            }}
          />
        )}
      </AnimatePresence>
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
      <AnimatePresence>
        {headerMenu && <ContextMenu key={`h:${headerMenu.x}:${headerMenu.y}`} x={headerMenu.x} y={headerMenu.y} label={t("Sütunlar", "Columns")} entries={headerEntries(headerMenu.id)} onClose={() => setHeaderMenu(null)} />}
      </AnimatePresence>
      <AnimatePresence>
        {filterOpen && (
          <FilterPopover
            key={filterOpen.id}
            id={filterOpen.id}
            x={filterOpen.x}
            y={filterOpen.y}
            value={filters[filterOpen.id]}
            items={inScope}
            ctx={ctx}
            onChange={(f) => setFilter(filterOpen.id, f)}
            onClose={() => setFilterOpen(null)}
          />
        )}
      </AnimatePresence>
      <AnimatePresence>{showColumns && <ColumnsDialog columns={columns} onChange={(c) => setColumns(c)} onFitAll={fitAll} onClose={() => setShowColumns(false)} />}</AnimatePresence>
      <AnimatePresence>
        {menu && (() => {
          const targets = items.filter((x) => menu.ids.includes(x.id));
          return targets.length > 0 && <ContextMenu key={`${menu.x}:${menu.y}`} x={menu.x} y={menu.y} label={t("İndirme eylemleri", "Download actions")} entries={menuEntries(targets)} onClose={closeMenu} />;
        })()}
      </AnimatePresence>
      <AnimatePresence>
        {propsOpen && (() => {
          const it = items.find((x) => x.id === propsOpen.id);
          return it && <PropertiesDialog key={it.id} item={it} tab={propsOpen.tab} focusName={propsOpen.focusName} focusLink={propsOpen.focusLink} onClose={() => setPropsOpen(null)} />;
        })()}
      </AnimatePresence>
      <AnimatePresence>{signInFor && <SignInDialog record={signInFor} onClose={() => setSignInFor(null)} />}</AnimatePresence>
      <AnimatePresence>{zipFor && <ZipDialog key={zipFor.url} url={zipFor.url} name={zipFor.name} onClose={() => setZipFor(null)} />}</AnimatePresence>
      <AnimatePresence>
        {diagnose && (
          <DiagnoseDialog
            key={diagnose.url}
            url={diagnose.url}
            onClose={() => setDiagnose(null)}
            onFix={(kind) => {
              const it = diagnose.id !== null ? items.find((x) => x.id === diagnose.id) : undefined;
              if (kind === "network_settings") {
                setDiagnose(null);
                return setSettings("network");
              }
              if (kind === "clock") return act(engine.openClockSettings());
              if (it) {
                setDiagnose(null);
                return applyFix(it, kind);
              }
              if (kind === "retry") return;
              setError(t("Bu öneri bir indirmeye bağlı; indirmeyi seçip panelden uygulayın.", "This suggestion is tied to a download; select the download and apply it from the panel."));
            }}
          />
        )}
      </AnimatePresence>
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
      </Suspense>
    </div>
  );
}

/** Kenar çubuğunun sağ kenarı: sürükle, ok tuşları, çift tıkla varsayılana dön (P11). */
function SidebarResizer({ width, onWidth }: { width: number; onWidth: (w: number) => void }) {
  const drag = useRef<{ x: number; w: number } | null>(null);
  return (
    <div
      role="separator"
      aria-orientation="vertical"
      aria-label={t("Kenar çubuğu genişliği", "Sidebar width")}
      aria-valuemin={SIDEBAR.min}
      aria-valuemax={SIDEBAR.max}
      aria-valuenow={width}
      tabIndex={0}
      title={t("Sürükleyin; çift tıklayınca varsayılan genişlik", "Drag; double-click for the default width")}
      className="relative z-10 -ml-[3px] w-[5px] shrink-0 cursor-col-resize outline-none transition-colors hover:bg-primary/25 focus-visible:bg-primary/40 active:bg-primary/40"
      onPointerDown={(e) => {
        if (e.button !== 0) return;
        e.preventDefault();
        e.currentTarget.setPointerCapture(e.pointerId);
        drag.current = { x: e.clientX, w: width };
      }}
      onPointerMove={(e) => drag.current && onWidth(clampSidebar(drag.current.w + e.clientX - drag.current.x))}
      onPointerUp={() => (drag.current = null)}
      onPointerCancel={() => (drag.current = null)}
      onDoubleClick={() => onWidth(SIDEBAR.initial)}
      onKeyDown={(e) => {
        const step = e.shiftKey ? 48 : 16;
        if (e.key === "ArrowLeft") onWidth(clampSidebar(width - step));
        else if (e.key === "ArrowRight") onWidth(clampSidebar(width + step));
        else if (e.key === "Home") onWidth(SIDEBAR.min);
        else if (e.key === "End") onWidth(SIDEBAR.max);
        else return;
        e.preventDefault();
      }}
    />
  );
}
