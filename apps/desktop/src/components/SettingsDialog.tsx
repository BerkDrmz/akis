import { lazy, Suspense, useState, type ComponentType } from "react";
import { FolderDown, Gauge, Globe, Settings2, ShieldCheck, Wrench } from "lucide-react";
import { Dialog, DialogEmbed } from "@/components/ui/dialog";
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
import { t } from "@/lib/i18n";
import { cn } from "@/lib/utils";
import type { Item } from "@/lib/view";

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

type Section = { label: string; icon: ComponentType<{ className?: string }>; pages: { id: SettingsPage; label: string }[] };

const sections = (): Section[] => [
  { label: t("Genel", "General"), icon: Settings2, pages: [{ id: "general", label: t("Dil, görünüm, başlangıç", "Language, look, startup") }] },
  { label: t("İndirmeler", "Downloads"), icon: FolderDown, pages: [{ id: "categories", label: t("Kategoriler ve klasörler", "Categories & folders") }] },
  { label: t("Hız ve zamanlama", "Speed & scheduling"), icon: Gauge, pages: [{ id: "throttle", label: t("Hız sınırı ve kota", "Speed limit & quota") }] },
  {
    label: t("Tarayıcı ve video", "Browser & video"),
    icon: Globe,
    pages: [
      { id: "browsers", label: t("Tarayıcı uzantısı", "Browser extension") },
      { id: "tools", label: t("Video araçları (yt-dlp)", "Video tools (yt-dlp)") },
    ],
  },
  {
    label: t("Ağ ve güvenlik", "Network & security"),
    icon: ShieldCheck,
    pages: [
      { id: "network", label: t("Proxy ve DNS", "Proxy & DNS") },
      { id: "connections", label: t("Bağlantılar ve site kuralları", "Connections & site rules") },
      { id: "accounts", label: t("Hesaplar ve site girişleri", "Accounts & site logins") },
    ],
  },
  {
    label: t("Gelişmiş", "Advanced"),
    icon: Wrench,
    pages: [
      { id: "automation", label: t("Otomasyon, aria2 ve MCP", "Automation, aria2 & MCP") },
      { id: "remote", label: t("Uzaktan kontrol", "Remote control") },
      { id: "pipeline", label: t("Kural motoru ve bildirimler", "Rules & notifications") },
      { id: "plugins", label: t("WASM eklentileri", "WASM plugins") },
      { id: "sync", label: t("Şifreli ayar eşitlemesi", "Encrypted settings sync") },
      { id: "stats", label: t("İstatistikler", "Statistics") },
      { id: "servermap", label: t("Sunucu haritası (3D)", "Server map (3D)") },
    ],
  },
];

/**
 * Tek Ayarlar penceresi (Sadeleştirme 2): soldaki bölümlerden seçilen sayfa sağda açılır.
 * Sayfalar eski ayrı pencerelerin kendisidir; `DialogEmbed` ile katmansız çizilirler. Bir sayfadaki
 * Kapat/Vazgeç düğmesi bütün pencereyi kapatır.
 */
export function SettingsDialog({
  page: initial,
  items,
  onClose,
  onDiagnose,
  onImported,
}: {
  page: SettingsPage;
  items: Item[];
  onClose: () => void;
  onDiagnose: () => void;
  onImported: () => void;
}) {
  const [page, setPage] = useState<SettingsPage>(initial);
  const list = sections();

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
        {list.map((s) => (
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
      </nav>
      <div className="min-w-0 flex-1 overflow-y-auto overscroll-contain p-5 pr-14">
        <DialogEmbed.Provider value={true}>
          <Suspense key={page} fallback={<p className="text-sm text-muted-foreground">{t("Yükleniyor…", "Loading…")}</p>}>
            {body()}
          </Suspense>
        </DialogEmbed.Provider>
      </div>
    </Dialog>
  );
}
