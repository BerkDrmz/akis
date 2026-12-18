import { lazy, Suspense, useEffect, useId, useMemo, useRef, useState, type ComponentType, type RefObject } from "react";
import { Eye, FolderDown, Gauge, Globe, Search, Settings2, ShieldCheck, Wrench } from "lucide-react";
import { Dialog, DialogEmbed } from "@/components/ui/dialog";
import { t } from "@/lib/i18n";
import { fold, matchesQuery, queryTerms } from "@/lib/search";
import { cn } from "@/lib/utils";
import type { Item } from "@/lib/view";
import { showAdvanced } from "@/lib/advanced";

// Sayfalar tembel yüklenir: pencere açılınca yalnızca seçilen sayfanın kodu gelir (docs/PERF.md).
const AccountsDialog = lazy(() => import("@/components/AccountsDialog").then((m) => ({ default: m.AccountsDialog })));
const AutomationDialog = lazy(() => import("@/components/AutomationDialog").then((m) => ({ default: m.AutomationDialog })));
const BrowsersDialog = lazy(() => import("@/components/BrowsersDialog").then((m) => ({ default: m.BrowsersDialog })));
const CategoriesDialog = lazy(() => import("@/components/CategoriesDialog").then((m) => ({ default: m.CategoriesDialog })));
const ConnectionsDialog = lazy(() => import("@/components/ConnectionsDialog").then((m) => ({ default: m.ConnectionsDialog })));
const GeneralDialog = lazy(() => import("@/components/ListDialogs").then((m) => ({ default: m.GeneralDialog })));
const NetworkSettings = lazy(() => import("@/components/NetworkSettings").then((m) => ({ default: m.NetworkSettings })));
const PipelineDialog = lazy(() => import("@/components/PipelineDialog").then((m) => ({ default: m.PipelineDialog })));
const PluginsDialog = lazy(() => import("@/components/PluginsDialog").then((m) => ({ default: m.PluginsDialog })));
const RemoteDialog = lazy(() => import("@/components/RemoteDialog").then((m) => ({ default: m.RemoteDialog })));
const StatsDialog = lazy(() => import("@/components/StatsDialog").then((m) => ({ default: m.StatsDialog })));
const SyncDialog = lazy(() => import("@/components/SyncDialog").then((m) => ({ default: m.SyncDialog })));
const ThrottleQuotaDialog = lazy(() => import("@/components/ThrottleQuotaDialog").then((m) => ({ default: m.ThrottleQuotaDialog })));
const VideoDialog = lazy(() => import("@/components/VideoDialog").then((m) => ({ default: m.VideoDialog })));
const LazyServerMap = lazy(() => import("@/components/ServerMapDialog"));

export type SettingsPage =
  | "general"
  | "categories"
  | "throttle"
  | "browsers"
  | "tools"
  | "network"
  | "connections"
  | "accounts"
  | "automation"
  | "remote"
  | "pipeline"
  | "plugins"
  | "sync"
  | "stats"
  | "servermap";

type Page = { id: SettingsPage; label: string; /** Aramada sayfayı bulduran sözcükler (TR + EN). */ keywords: string };
type Section = { label: string; icon: ComponentType<{ className?: string }>; pages: Page[] };

const sections = (): Section[] => [
  {
    label: t("Genel", "General"),
    icon: Settings2,
    pages: [
      {
        id: "general",
        label: t("Dil, görünüm, başlangıç", "Language, look, startup"),
        keywords:
          "dil language türkçe english görünüm appearance tema theme renk color koyu açık dark light yazı tipi font boyut size başlangıç startup oturum açılışta login item menü çubuğu menu bar tepsi tray dock bildirim notification güncelleme update çift tıklama double click kısayol shortcut hotkey pano clipboard dosya bilgisi file info tamamlandı done ilerleme penceresi progress window taşınabilir portable ayarları taşı move settings export import ses sound user agent kimlik",
      },
    ],
  },
  {
    label: t("İndirmeler", "Downloads"),
    icon: FolderDown,
    pages: [{ id: "categories", label: t("Kategoriler ve klasörler", "Categories & folders"), keywords: "kategori category klasör folder dizin directory uzantı extension kaydet save yer location" }],
  },
  {
    label: t("Hız ve zamanlama", "Speed & scheduling"),
    icon: Gauge,
    pages: [{ id: "throttle", label: t("Hız sınırı ve kota", "Speed limit & quota"), keywords: "hız speed sınır limit kota quota bant genişliği bandwidth saat time pencere window gece night mesai work zamanlama schedule mb/sn mb/s" }],
  },
  {
    label: t("Tarayıcı ve video", "Browser & video"),
    icon: Globe,
    pages: [
      { id: "browsers", label: t("Tarayıcı uzantısı", "Browser extension"), keywords: "tarayıcı browser uzantı extension eklenti chrome firefox edge brave safari vivaldi köprü bridge çerez cookie gizli sekme incognito private yakala capture entegrasyon integration" },
      { id: "tools", label: t("Video araçları (yt-dlp)", "Video tools (yt-dlp)"), keywords: "video ses audio yt-dlp ffmpeg ffprobe gallery-dl youtube araç tool yardımcı helper güncelle update deno node javascript" },
    ],
  },
  {
    label: t("Ağ ve güvenlik", "Network & security"),
    icon: ShieldCheck,
    pages: [
      { id: "network", label: t("Proxy ve DNS", "Proxy & DNS"), keywords: "ağ network proxy vekil pac socks dns doh dot bağdaştırıcı adapter interface vpn http/3 quic protokol protocol test" },
      {
        id: "connections",
        label: t("Bağlantılar ve site kuralları", "Connections & site rules"),
        keywords: "bağlantı connection sayısı count aynı anda concurrent site kural rule sertifika certificate http şifresiz insecure yeniden dene retry zaman aşımı timeout referer başlık header sürdür resume yinelenen duplicate",
      },
      { id: "accounts", label: t("Hesaplar ve site girişleri", "Accounts & site logins"), keywords: "hesap account giriş login oturum sign in parola password debrid site anahtar zinciri keychain kimlik credential" },
    ],
  },
  {
    label: t("Gelişmiş", "Advanced"),
    icon: Wrench,
    pages: [
      { id: "automation", label: t("Otomasyon, aria2 ve MCP", "Automation, aria2 & MCP"), keywords: "otomasyon automation api aria2 json-rpc rpc mcp websocket openapi jeton token" },
      { id: "remote", label: t("Uzaktan kontrol", "Remote control"), keywords: "uzaktan remote kontrol control telefon phone cihaza gönder send to device qr web arayüz interface" },
      { id: "pipeline", label: t("Kural motoru ve bildirimler", "Rules & notifications"), keywords: "kural rule motor pipeline bildirim notification antivirüs antivirus clamav defender ntfy telegram discord webhook e-posta email taşı move" },
      { id: "plugins", label: t("WASM eklentileri", "WASM plugins"), keywords: "eklenti plugin wasm katalog catalog" },
      { id: "sync", label: t("Şifreli ayar eşitlemesi", "Encrypted settings sync"), keywords: "eşitleme sync şifreli encrypted yedek backup icloud syncthing nextcloud" },
      { id: "stats", label: t("İstatistikler", "Statistics"), keywords: "istatistik statistics grafik chart ortalama average hız speed günlük daily" },
      { id: "servermap", label: t("Sunucu haritası (3D)", "Server map (3D)"), keywords: "sunucu server harita map 3d konum location" },
    ],
  },
];

const HIGHLIGHT = "akis-ayar-arama";
const ROW = "data-ayar-eslesme";

/**
 * Açık sayfada arama terimlerini vurgular: eşleşen yazının satırı (etiket ya da üst öğe)
 * `data-ayar-eslesme` ile işaretlenir, yazının kendisi destek varsa CSS Custom Highlight API ile
 * boyanır; ilk eşleşme görünür alana kaydırılır. Sayfa geç yüklenip değiştikçe yeniden çalışır.
 * React'in yönettiği içeriğe dokunulmaz, yalnızca bir öznitelik eklenip kaldırılır.
 */
function useHighlight(root: RefObject<HTMLElement | null>, query: string, page: SettingsPage) {
  useEffect(() => {
    const el = root.current;
    const registry = typeof CSS !== "undefined" && "highlights" in CSS ? CSS.highlights : null;
    const clear = () => {
      registry?.delete(HIGHLIGHT);
      el?.querySelectorAll(`[${ROW}]`).forEach((n) => n.removeAttribute(ROW));
    };
    const terms = queryTerms(query).filter((x) => x.length >= 2);
    if (!el || terms.length === 0) {
      clear();
      return;
    }
    let scrolled = false;
    let timer = 0;
    const run = () => {
      clear();
      const ranges: Range[] = [];
      const walker = document.createTreeWalker(el, NodeFilter.SHOW_TEXT);
      for (let n = walker.nextNode(); n; n = walker.nextNode()) {
        const text = n.textContent ?? "";
        if (!text.trim() || n.parentElement?.closest("[hidden], script, style")) continue;
        const folded = fold(text);
        for (const term of terms) {
          for (let i = folded.indexOf(term); i >= 0; i = folded.indexOf(term, i + term.length)) {
            const r = document.createRange();
            r.setStart(n, i);
            r.setEnd(n, i + term.length);
            ranges.push(r);
          }
        }
      }
      for (const r of ranges) {
        const parent = r.startContainer.parentElement;
        (parent?.closest("label") ?? parent)?.setAttribute(ROW, "");
      }
      if (registry && ranges.length > 0) registry.set(HIGHLIGHT, new Highlight(...ranges));
      if (!scrolled && ranges.length > 0) {
        scrolled = true;
        ranges[0].startContainer.parentElement?.scrollIntoView({ block: "center" });
      }
    };
    run();
    const obs = new MutationObserver(() => {
      window.clearTimeout(timer);
      timer = window.setTimeout(run, 120);
    });
    obs.observe(el, { childList: true, subtree: true, characterData: true });
    return () => {
      obs.disconnect();
      window.clearTimeout(timer);
      clear();
    };
  }, [root, query, page]);
}

/**
 * Tek Ayarlar penceresi (Sadeleştirme 2): soldaki bölümlerden seçilen sayfa sağda açılır.
 * Sayfalar eski ayrı pencerelerin kendisidir; `DialogEmbed` ile katmansız çizilirler. Bir sayfadaki
 * Kapat/Vazgeç düğmesi bütün pencereyi kapatır. Üstteki arama kutusu sayfaları süzer ve açık
 * sayfadaki eşleşen yazıları vurgular (⌘K ile aynı eşleştirme: `lib/search.ts`).
 */
export function SettingsDialog({
  page: initial,
  items,
  onClose,
  onDiagnose,
  onImported,
  pageShown = () => true,
}: {
  page: SettingsPage;
  items: Item[];
  /** Sayfa kenar listesinde görünsün mü (Aşama 5: gizli gelişmiş özellikler). Açılan sayfa hep görünür. */
  pageShown?: (p: SettingsPage) => boolean;
  onClose: () => void;
  onDiagnose: () => void;
  onImported: () => void;
}) {
  const [page, setPage] = useState<SettingsPage>(initial);
  const [query, setQuery] = useState("");
  const contentRef = useRef<HTMLDivElement>(null);
  const searchId = useId();
  const all = useMemo(sections, []);

  // Sayfa adı, bölüm adı ya da anahtar sözcüklerle eşleşen sayfalar; gizli gelişmiş sayfalar ayrıca sayılır.
  const { visible, hidden } = useMemo(() => {
    const open = (p: Page) => pageShown(p.id) || p.id === initial;
    const matching = all.map((s) => ({ ...s, pages: s.pages.filter((p) => matchesQuery(`${p.label} ${s.label} ${p.keywords}`, query)) }));
    return {
      visible: matching.map((s) => ({ ...s, pages: s.pages.filter(open) })).filter((s) => s.pages.length > 0),
      hidden: matching.reduce((n, s) => n + s.pages.filter((p) => !open(p)).length, 0),
    };
  }, [all, query, pageShown, initial]);
  const first = visible[0]?.pages[0]?.id;
  const shown = visible.some((s) => s.pages.some((p) => p.id === page));

  // Açık sayfa sonuçlarda yoksa ilk eşleşen sayfaya geç.
  useEffect(() => {
    if (!shown && first) setPage(first);
  }, [shown, first]);

  useHighlight(contentRef, query, page);

  const body = () => {
    switch (page) {
      case "general":
        return <GeneralDialog onClose={onClose} />;
      case "categories":
        return <CategoriesDialog onClose={onClose} />;
      case "throttle":
        return <ThrottleQuotaDialog onClose={onClose} />;
      case "browsers":
        return <BrowsersDialog onClose={onClose} />;
      case "tools":
        return <VideoDialog initialTab="tools" onClose={onClose} />;
      case "network":
        return <NetworkSettings onClose={onClose} onDiagnose={onDiagnose} />;
      case "connections":
        return <ConnectionsDialog onClose={onClose} />;
      case "accounts":
        return <AccountsDialog onClose={onClose} />;
      case "automation":
        return <AutomationDialog onClose={onClose} />;
      case "remote":
        return <RemoteDialog onClose={onClose} />;
      case "pipeline":
        return <PipelineDialog onClose={onClose} />;
      case "plugins":
        return <PluginsDialog onClose={onClose} />;
      case "sync":
        return <SyncDialog onClose={onClose} onImported={onImported} />;
      case "stats":
        return <StatsDialog onClose={onClose} />;
      case "servermap":
        return <LazyServerMap items={items} onClose={onClose} />;
    }
  };

  return (
    <Dialog title={t("Ayarlar", "Settings")} onClose={onClose} bare className="flex h-[min(760px,calc(100dvh-3rem))] max-w-5xl overflow-hidden p-0">
      <nav aria-label={t("Ayar bölümleri", "Settings sections")} className="flex w-60 shrink-0 flex-col gap-3 overflow-y-auto border-r border-border bg-muted/30 p-3">
        <p className="px-2 pt-1 text-base font-semibold">{t("Ayarlar", "Settings")}</p>
        <div className="relative">
          <label htmlFor={searchId} className="sr-only">{t("Ayarlarda ara", "Search settings")}</label>
          <Search className="pointer-events-none absolute top-1/2 left-2.5 size-3.5 -translate-y-1/2 text-muted-foreground" aria-hidden />
          <input
            id={searchId}
            type="search"
            value={query}
            onChange={(e) => setQuery(e.target.value)}
            placeholder={t("Ayarlarda ara (ör. hız)", "Search (e.g. speed)")}
            autoComplete="off"
            spellCheck={false}
            className="h-8 w-full rounded-md border border-border bg-background pr-2 pl-8 text-sm outline-none focus-visible:ring-2 focus-visible:ring-ring"
          />
        </div>
        {visible.length === 0 && hidden === 0 && (
          <p role="status" className="px-2 text-xs text-muted-foreground">
            {t("Eşleşen ayar yok. Başka bir sözcük deneyin.", "No matching settings. Try another word.")}
          </p>
        )}
        {visible.map((s) => (
          <div key={s.label} className="grid gap-0.5">
            <p className="flex items-center gap-1.5 px-2 pb-0.5 text-11 font-medium text-muted-foreground">
              <s.icon className="size-3.5" aria-hidden />
              {s.label}
            </p>
            {s.pages.map((p) => (
              <button
                key={p.id}
                type="button"
                aria-current={p.id === page ? "page" : undefined}
                onClick={() => setPage(p.id)}
                className={cn(
                  "rounded-md px-2 py-1.5 pl-7 text-left text-sm outline-none transition-colors hover:bg-muted focus-visible:ring-2 focus-visible:ring-ring",
                  p.id === page && "bg-primary/10 font-medium text-primary hover:bg-primary/15",
                )}
              >
                {p.label}
              </button>
            ))}
          </div>
        ))}
        {hidden > 0 && (
          <div className="mt-auto grid gap-1.5 rounded-lg border border-dashed border-border px-2.5 py-2 text-xs text-muted-foreground">
            <p>
              {query
                ? t(`${hidden} gizli gelişmiş sayfa da eşleşiyor.`, `${hidden} hidden advanced ${hidden === 1 ? "page also matches" : "pages also match"}.`)
                : t(`${hidden} gelişmiş sayfa gizli.`, `${hidden} advanced ${hidden === 1 ? "page is" : "pages are"} hidden.`)}
            </p>
            <button
              type="button"
              onClick={() => void showAdvanced()}
              className="inline-flex items-center gap-1.5 justify-self-start rounded-md font-medium text-foreground outline-none hover:text-primary focus-visible:ring-2 focus-visible:ring-ring"
            >
              <Eye className="size-3.5" aria-hidden />
              {t("Gelişmiş özellikleri göster", "Show advanced features")}
            </button>
          </div>
        )}
      </nav>
      <div ref={contentRef} className="min-w-0 flex-1 overflow-y-auto overscroll-contain p-5 pr-14">
        <DialogEmbed.Provider value={true}>
          <Suspense key={page} fallback={<p className="text-sm text-muted-foreground">{t("Yükleniyor…", "Loading…")}</p>}>
            {body()}
          </Suspense>
        </DialogEmbed.Provider>
      </div>
    </Dialog>
  );
}
