import { useCallback, useEffect, useId, useState } from "react";
import { Check, CheckCircle2, ChevronDown, ChevronRight, Copy, Globe, Loader2, RefreshCw, Sliders, Stethoscope, TriangleAlert, Wrench } from "lucide-react";
import { BrowserLogo } from "@/components/BrowserLogo";
import { Button } from "@/components/ui/button";
import { area, Dialog, field } from "@/components/ui/dialog";
import {
  engine,
  errorText,
  type BrowserConfig,
  type BrowserDiagnostic,
  type BrowserStatus,
  type CnlStatus,
  type VideoBtnSize,
} from "@/lib/engine";
import { t } from "@/lib/i18n";
import { cn } from "@/lib/utils";

type Tab = "browsers" | "capture" | "diagnose";

const BTN_SIZES: { id: VideoBtnSize; label: string }[] = [
  { id: "small", label: "%80" },
  { id: "medium", label: "%100" },
  { id: "large", label: "%120" },
  { id: "auto", label: t("Otomatik", "Auto") },
];

/** Tarayıcıda yapılacak üç adım; uzantı ilk kez ses verince satır kendiliğinden "Bağlı" olur. */
function ExtensionSteps({ b, run }: { b: BrowserStatus; run: (job: Promise<void>) => void }) {
  const firefox = b.family === "firefox";
  const page = b.extensions_page ?? "";
  const dir = b.extension_dir ?? "";
  const safari = b.family === "safari";
  type Step = { text: string; hint?: string; copy?: string; action?: { label: string; go: () => void } };
  const safariSteps: Step[] = [
    {
      text: t("Safari'nin uzantı ayarlarını aç", "Open Safari's extension settings"),
      action: { label: t("Ayarları aç", "Open settings"), go: () => run(engine.browserOpenExtensions(b.id)) },
    },
    { text: t("Listede Akış'ın kutusunu işaretle", "Tick the box next to Akış in the list") },
    {
      text: t("Aynı yerde Akış'a bütün web siteleri için izin ver", "In the same place, allow Akış on all websites"),
      hint: t("Bu izin olmazsa Akış dosya bağlantılarını yakalayamaz.", "Without it Akış can't catch file links."),
    },
  ];
  const steps: Step[] = safari ? safariSteps : [
    {
      text: t(`${b.name} içinde uzantılar sayfasını aç`, `Open the extensions page in ${b.name}`),
      hint: t("Sayfa açılmazsa bu adresi adres çubuğuna yapıştır:", "If the page doesn't open, paste this into the address bar:"),
      copy: page,
      action: { label: t("Sayfayı aç", "Open page"), go: () => run(engine.browserOpenExtensions(b.id)) },
    },
    firefox
      ? { text: t("“Geçici Eklenti Yükle…” düğmesine bas", "Press “Load Temporary Add-on…”") }
      : { text: t("Sayfadaki “Geliştirici modu” anahtarını aç", "Turn on “Developer mode” on that page") },
    {
      text: firefox
        ? t("Klasördeki manifest.json dosyasını seç", "Choose manifest.json in the folder")
        : t("Klasörü o sayfanın üstüne sürükleyip bırak", "Drag the folder onto that page"),
      copy: dir,
      action: { label: t("Klasörü göster", "Show folder"), go: () => run(engine.browserRevealExtension(b.id)) },
    },
  ];
  return (
    <div className="flex flex-col gap-3 rounded-lg bg-muted/50 p-3">
      <ol className="flex flex-col gap-3">
        {steps.map((s, i) => (
          <li key={i} className="flex items-start gap-2.5">
            <span className="mt-px grid size-5 shrink-0 place-items-center rounded-full bg-background text-11 font-semibold tabular-nums" aria-hidden>
              {i + 1}
            </span>
            <div className="min-w-0 flex-1">
              <p className="text-sm">{s.text}</p>
              {s.hint && <p className="text-xs text-muted-foreground">{s.hint}</p>}
              {s.copy && <CopyLine text={s.copy} run={run} />}
            </div>
            {s.action && (
              <Button size="sm" variant="secondary" onClick={s.action.go}>
                {s.action.label}
              </Button>
            )}
          </li>
        ))}
      </ol>
      {firefox && (
        <p className="text-xs text-muted-foreground">
          {t(
            "Firefox imzasız eklentileri yalnızca geçici yükler: Firefox kapanınca eklenti gider ve son iki adımı yinelemen gerekir.",
            "Firefox only loads unsigned add-ons temporarily: it is removed when Firefox closes, and you repeat the last two steps.",
          )}
        </p>
      )}
    </div>
  );
}

function CopyLine({ text, run }: { text: string; run: (job: Promise<void>) => void }) {
  const [copied, setCopied] = useState(false);
  useEffect(() => {
    if (!copied) return;
    const id = setTimeout(() => setCopied(false), 1600);
    return () => clearTimeout(id);
  }, [copied]);
  return (
    <button
      type="button"
      title={text}
      onClick={() => run(engine.clipboardWrite(text).then(() => setCopied(true)))}
      className="mt-0.5 flex max-w-full items-center gap-1.5 rounded text-left text-xs text-muted-foreground outline-none hover:text-foreground focus-visible:ring-2 focus-visible:ring-ring"
    >
      {copied ? <Check className="size-3 shrink-0 text-success" aria-hidden /> : <Copy className="size-3 shrink-0" aria-hidden />}
      <span className="truncate font-mono">{copied ? t("Kopyalandı", "Copied") : text}</span>
    </button>
  );
}

/**
 * Ayarlar → Tarayıcılar (M3: L01, L02, L04, L09, L12, L13, D02, §2.18).
 * - Hiçbir tarayıcıya kendiliğinden manifest yazılmaz; her kurulum/kaldırma kullanıcı onayıyladır.
 */
export function BrowsersDialog({ onClose }: { onClose: () => void }) {
  const [tab, setTab] = useState<Tab>("browsers");
  const [list, setList] = useState<BrowserStatus[]>([]);
  const [cfg, setCfg] = useState<BrowserConfig | null>(null);
  const [cnl, setCnl] = useState<CnlStatus | null>(null);
  const [showOther, setShowOther] = useState(false);
  const [busyId, setBusyId] = useState<string | null>(null);
  const [diag, setDiag] = useState<BrowserDiagnostic | null>(null);
  const [testing, setTesting] = useState(false);
  const [repairing, setRepairing] = useState(false);
  const [notice, setNotice] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);
  const ids = {
    enabled: useId(),
    inline: useId(),
    proxy: useId(),
    minSize: useId(),
    exts: useId(),
    excl: useId(),
    hideFs: useId(),
    vidRules: useId(),
    extIds: useId(),
  };

  const [extsText, setExtsText] = useState("");
  const [exclText, setExclText] = useState("");
  const [vidRulesText, setVidRulesText] = useState("");
  const [extIdsText, setExtIdsText] = useState("");

  const load = useCallback(async () => {
    try {
      const [bs, c, cnlSt] = await Promise.all([engine.browserList(), engine.browserConfig(), engine.cnlStatus()]);
      setList(bs);
      setCfg(c);
      setCnl(cnlSt);
      setExtsText(c.extensions.join(" "));
      setExclText(c.excluded_sites.join("\n"));
      setVidRulesText(c.video_site_rules.join("\n"));
      setExtIdsText(c.extra_chromium_ids.join("\n"));
    } catch (e) {
      setError(errorText(e));
    }
  }, []);

  useEffect(() => {
    void load();
    // Uzantı bağlanınca açık pencere yenilenir; yazılmakta olan ayarlar ezilmesin diye yalnızca liste.
    const off = engine.onBrowsersChanged(() => void engine.browserList().then(setList));
    return () => void off.then((f) => f());
  }, [load]);

  const saveCfg = async (next: BrowserConfig) => {
    setError(null);
    setNotice(null);
    try {
      const saved = await engine.setBrowserConfig(next);
      setCfg(saved);
      setExtsText(saved.extensions.join(" "));
      setExclText(saved.excluded_sites.join("\n"));
      setVidRulesText(saved.video_site_rules.join("\n"));
      setExtIdsText(saved.extra_chromium_ids.join("\n"));
      setNotice(t("Tarayıcı ayarları kaydedildi.", "Browser settings saved."));
    } catch (e) {
      setError(errorText(e));
    }
  };

  const toggleInstall = async (b: BrowserStatus) => {
    setBusyId(b.id);
    setError(null);
    setNotice(null);
    try {
      const updated = b.installed ? await engine.browserUninstall(b.id) : await engine.browserInstall(b.id);
      setList((cur) => cur.map((x) => (x.id === updated.id ? updated : x)));
      setNotice(
        updated.installed
          ? null
          : b.family === "safari"
            ? t("Safari bağlantısı kesildi. Uzantıyı durdurmak için Safari → Ayarlar → Uzantılar'dan Akış'ın işaretini kaldır.", "Disconnected Safari. To stop the extension, untick Akış in Safari → Settings → Extensions.")
          : t(`${updated.name} bağlantısı kesildi. Uzantıyı tarayıcıdan da kaldırabilirsiniz.`, `Disconnected ${updated.name}. You can remove the extension from the browser too.`),
      );
    } catch (e) {
      setError(errorText(e));
    } finally {
      setBusyId(null);
    }
  };

  const runDiagnose = async () => {
    setTesting(true);
    setError(null);
    try {
      setDiag(await engine.browserDiagnose());
    } catch (e) {
      setError(errorText(e));
    } finally {
      setTesting(false);
    }
  };

  const runRepair = async () => {
    setRepairing(true);
    setError(null);
    setNotice(null);
    try {
      const n = await engine.browserRepair();
      await load();
      setDiag(await engine.browserDiagnose());
      setNotice(
        n > 0
          ? t(`${n} tarayıcı manifesti onarıldı.`, `Repaired ${n} browser manifest(s).`)
          : t("Native host başlatıcısı yenilendi.", "Refreshed native host launcher."),
      );
    } catch (e) {
      setError(errorText(e));
    } finally {
      setRepairing(false);
    }
  };

  useEffect(() => {
    if (tab === "diagnose" && !diag && !testing) {
      void runDiagnose();
    }
  }, [tab, diag, testing]);

  const detected = list.filter((b) => b.detected || b.installed);
  const others = list.filter((b) => !b.detected && !b.installed);

  const run = (job: Promise<void>) => {
    setError(null);
    job.catch((e) => setError(errorText(e)));
  };

  const renderBrowserRow = (b: BrowserStatus) => {
    const linked = b.installed && b.linked !== null;
    const state = linked
      ? t("Bağlı", "Connected")
      : b.installed
        ? t("Uzantı bekleniyor", "Waiting for the extension")
        : (b.sandbox_note ?? t("Bağlı değil", "Not connected"));
    return (
      <li key={b.id} className="flex flex-col gap-3 px-3 py-3">
        <div className="flex items-center gap-3">
          <BrowserLogo id={b.id} className="size-6" />
          <div className="min-w-0 flex-1">
            <p className="truncate text-sm font-medium">{b.name}</p>
            <p className={cn("flex items-center gap-1 text-xs", linked ? "text-success" : "text-muted-foreground")} role="status">
              {linked && <CheckCircle2 className="size-3.5 shrink-0" aria-hidden />}
              {state}
            </p>
          </div>
          {(b.installed || b.sandbox_note === null || b.family !== "safari") && (
            <Button size="sm" variant={b.installed ? "ghost" : "default"} disabled={busyId === b.id} onClick={() => void toggleInstall(b)}>
              {busyId === b.id && <Loader2 className="size-3.5 animate-spin" aria-hidden />}
              {b.installed ? t("Bağlantıyı kes", "Disconnect") : t("Bağla", "Connect")}
            </Button>
          )}
        </div>
        {b.installed && !linked && <ExtensionSteps b={b} run={run} />}
        {b.installed && b.sandbox_note && <p className="text-xs text-muted-foreground">{b.sandbox_note}</p>}
      </li>
    );
  };

  return (
    <Dialog title={t("Tarayıcı uzantısı", "Browser extension")} onClose={onClose} className="max-w-2xl">
      <div role="tablist" aria-label={t("Tarayıcı ayar sekmeleri", "Browser settings tabs")} className="mb-4 flex gap-1 border-b border-border pb-2">
        {(
          [
            ["browsers", t("Tarayıcılar", "Browsers"), Globe],
            ["capture", t("Yakalama ve Video", "Capture & Video"), Sliders],
            ["diagnose", t("Test ve Onarım", "Test & Repair"), Stethoscope],
          ] as const
        ).map(([id, label, Icon]) => {
          const on = tab === id;
          return (
            <button
              key={id}
              type="button"
              role="tab"
              aria-selected={on}
              onClick={() => setTab(id)}
              className={cn(
                "inline-flex items-center gap-1.5 rounded-lg px-3 py-1.5 text-xs font-medium outline-none transition-colors focus-visible:ring-2 focus-visible:ring-ring",
                on ? "bg-secondary text-secondary-foreground" : "text-muted-foreground hover:bg-muted/60 hover:text-foreground",
              )}
            >
              <Icon className="size-3.5" aria-hidden />
              {label}
            </button>
          );
        })}
      </div>

      <div className="max-h-[min(520px,calc(100vh-14rem))] overflow-y-auto pr-1">
        {tab === "browsers" && (
          <div className="flex flex-col gap-3">
            <p className="text-sm text-muted-foreground">
              {t(
                "Bağlayınca tarayıcıdaki indirmeler Akış'a gelir, videoların yanında İndir düğmesi çıkar.",
                "Once connected, browser downloads go to Akış and videos get a Download button.",
              )}
            </p>
            {detected.length > 0 ? (
              <ul className="divide-y divide-border rounded-lg border border-border">{detected.map(renderBrowserRow)}</ul>
            ) : (
              <p className="rounded-lg border border-dashed border-border p-4 text-center text-xs text-muted-foreground">
                {t("Bilinen bir tarayıcı algılanmadı. Aşağıdan elle seçebilirsiniz.", "No known browser detected. Expand below to pick one.")}
              </p>
            )}
            {others.length > 0 && (
              <div>
                <button
                  type="button"
                  onClick={() => setShowOther((v) => !v)}
                  className="inline-flex items-center gap-1 text-xs font-medium text-muted-foreground hover:text-foreground"
                >
                  {showOther ? <ChevronDown className="size-3.5" aria-hidden /> : <ChevronRight className="size-3.5" aria-hidden />}
                  {t(`Diğer tarayıcılar (${others.length})`, `Other browsers (${others.length})`)}
                </button>
                {showOther && <ul className="mt-2 divide-y divide-border rounded-lg border border-border">{others.map(renderBrowserRow)}</ul>}
              </div>
            )}
          </div>
        )}

        {tab === "capture" && cfg && (
          <div className="grid gap-4">
            <label htmlFor={ids.enabled} className="flex items-start gap-2 text-sm">
              <input id={ids.enabled} type="checkbox" className="mt-1" checked={cfg.enabled} onChange={(e) => void saveCfg({ ...cfg, enabled: e.target.checked })} />
              <span>
                {t("Gelişmiş tarayıcı yakalamasını etkinleştir", "Enable browser download capture")}
                <span className="block text-xs text-muted-foreground">
                  {t("Alt (macOS'ta Option) + tıklama yakalamayı tek seferlik atlar.", "Hold Alt (Option on macOS) while clicking to bypass capture once.")}
                </span>
              </span>
            </label>

            <label htmlFor={ids.inline} className="flex items-start gap-2 text-sm">
              <input id={ids.inline} type="checkbox" className="mt-1" checked={cfg.capture_inline} onChange={(e) => void saveCfg({ ...cfg, capture_inline: e.target.checked })} />
              <span>
                {t("Tarayıcının açacağı dosyaları da yakala (PDF, ses, video)", "Also capture files opened inline (PDF, audio, video)")}
                <span className="block text-xs text-muted-foreground">
                  {t("Google Drive yazdırma sekmeleri ve gömülü PDF görüntüleyicileri hariç tutulur.", "Google Drive print tabs and built-in PDF viewers are excluded.")}
                </span>
              </span>
            </label>

            <label htmlFor={ids.proxy} className="flex items-start gap-2 text-sm">
              <input id={ids.proxy} type="checkbox" className="mt-1" checked={cfg.use_browser_proxy} onChange={(e) => void saveCfg({ ...cfg, use_browser_proxy: e.target.checked })} />
              <span>
                {t("Tarayıcının isteğindeki proxy'yi kullan (VPN uzantıları dahil)", "Use the browser's request proxy (including VPN extensions)")}
                <span className="block text-xs text-muted-foreground">
                  {t("Site kurallarınız tarayıcıdan gelen indirmelere de uygulanır.", "Your site rules also apply to downloads coming from browsers.")}
                </span>
              </span>
            </label>

            <div className="grid gap-1.5">
              <label htmlFor={ids.minSize} className="text-sm">{t("En küçük dosya boyutu (KB)", "Minimum file size (KB)")}</label>
              <input
                id={ids.minSize}
                type="number"
                min={0}
                step={64}
                value={cfg.min_size_kb}
                onChange={(e) => setCfg({ ...cfg, min_size_kb: Math.max(0, Number(e.target.value) || 0) })}
                onBlur={() => void saveCfg(cfg)}
                className={cn(field, "w-40")}
              />
            </div>

            <div className="grid gap-1.5">
              <label htmlFor={ids.exts} className="text-sm">{t("Yakalanacak dosya türleri", "File types to capture")}</label>
              <textarea
                id={ids.exts}
                value={extsText}
                onChange={(e) => setExtsText(e.target.value)}
                onBlur={() => void saveCfg({ ...cfg, extensions: extsText.split(/[\s,;]+/).filter(Boolean) })}
                className={area}
              />
            </div>

            <div className="grid gap-1.5">
              <label htmlFor={ids.excl} className="text-sm">{t("Hariç tutulan siteler ve adresler (satır başına bir tane)", "Excluded sites and URLs (one per line)")}</label>
              <textarea
                id={ids.excl}
                value={exclText}
                placeholder={t("ornek.com\n*.banka.com", "example.com\n*.bank.com")}
                onChange={(e) => setExclText(e.target.value)}
                onBlur={() => void saveCfg({ ...cfg, excluded_sites: exclText.split(/\r?\n/).filter(Boolean) })}
                className={area}
              />
            </div>

            <div className="grid gap-2 border-t border-border pt-3">
              <span className="text-xs font-semibold tracking-wide text-muted-foreground uppercase">{t("Video üzerindeki indirme düğmesi", "Video download button")}</span>
              <div className="flex flex-wrap items-center gap-2">
                <span className="text-sm">{t("Boyut", "Size")}:</span>
                <div role="radiogroup" aria-label={t("Video düğmesi boyutu", "Video button size")} className="inline-flex rounded-lg bg-muted p-0.5">
                  {BTN_SIZES.map((s) => (
                    <button
                      key={s.id}
                      type="button"
                      role="radio"
                      aria-checked={cfg.video_button_size === s.id}
                      onClick={() => void saveCfg({ ...cfg, video_button_size: s.id })}
                      className={cn(
                        "rounded-md px-2.5 py-1 text-xs font-medium outline-none focus-visible:ring-2 focus-visible:ring-ring",
                        cfg.video_button_size === s.id ? "bg-background text-foreground shadow-sm" : "text-muted-foreground hover:text-foreground",
                      )}
                    >
                      {s.label}
                    </button>
                  ))}
                </div>
              </div>
              <label htmlFor={ids.hideFs} className="flex items-center gap-2 text-sm">
                <input id={ids.hideFs} type="checkbox" checked={cfg.hide_video_fullscreen} onChange={(e) => void saveCfg({ ...cfg, hide_video_fullscreen: e.target.checked })} />
                {t("Tam ekran videoda düğmeyi gizle", "Hide button in fullscreen video")}
              </label>
              <div className="grid gap-1">
                <label htmlFor={ids.vidRules} className="text-xs text-muted-foreground">{t("Video düğmesi site istisnaları (satır başına bir joker kalıp)", "Video button site exceptions (one wildcard pattern per line)")}</label>
                <textarea
                  id={ids.vidRules}
                  value={vidRulesText}
                  onChange={(e) => setVidRulesText(e.target.value)}
                  onBlur={() => void saveCfg({ ...cfg, video_site_rules: vidRulesText.split(/\r?\n/).filter(Boolean) })}
                  className={area}
                />
              </div>
            </div>

            <div className="grid gap-1 border-t border-border pt-3">
              <label htmlFor={ids.extIds} className="text-xs text-muted-foreground">
                {t("Ek Chromium uzantı kimlikleri (paketsiz geliştirici yüklemesi için)", "Extra Chromium extension IDs (for unpacked developer loading)")}
              </label>
              <textarea
                id={ids.extIds}
                value={extIdsText}
                placeholder="abcdefghijklmnopabcdefghijklmnop"
                onChange={(e) => setExtIdsText(e.target.value)}
                onBlur={() => void saveCfg({ ...cfg, extra_chromium_ids: extIdsText.split(/\s+/).filter(Boolean) })}
                className={cn(area, "min-h-12")}
              />
            </div>

            {cnl && (
              <div className="grid gap-2 border-t border-border pt-3">
                <div className="flex items-center justify-between gap-2">
                  <span className="text-xs font-semibold tracking-wide text-muted-foreground uppercase">
                    Click&apos;n&apos;Load (127.0.0.1:{cnl.port})
                  </span>
                  <span className="text-[11px] text-muted-foreground">
                    {cnl.running ? t("Dinliyor", "Listening") : t("Kapalı", "Off")}
                  </span>
                </div>
                <label className="flex items-center gap-2 text-sm">
                  <input
                    type="checkbox"
                    checked={cnl.enabled}
                    onChange={async (e) => {
                      try {
                        setCnl(await engine.cnlSetEnabled(e.target.checked));
                      } catch (err) {
                        setError(errorText(err));
                      }
                    }}
                  />
                  {t(
                    "Click'n'Load yerel sunucusunu aç (varsayılan kapalı; her site için izin sorar)",
                    "Enable Click'n'Load local server (off by default; asks per site)",
                  )}
                </label>
                {cnl.error && <p className="text-xs text-destructive">{cnl.error}</p>}
                {(cnl.allowed.length > 0 || cnl.blocked.length > 0) && (
                  <div className="grid gap-1.5 rounded-md border border-border/70 bg-muted/20 p-2 text-xs">
                    {cnl.allowed.map((site) => (
                      <div key={`a-${site}`} className="flex items-center justify-between gap-2">
                        <span>
                          <span className="mr-1.5 rounded bg-emerald-500/15 px-1.5 py-0.5 text-[10px] text-emerald-700 dark:text-emerald-300">
                            {t("İzinli", "Allowed")}
                          </span>
                          {site}
                        </span>
                        <button
                          type="button"
                          onClick={async () => setCnl(await engine.cnlRemoveSite(site))}
                          className="text-muted-foreground hover:text-destructive"
                        >
                          {t("Kaldır", "Remove")}
                        </button>
                      </div>
                    ))}
                    {cnl.blocked.map((site) => (
                      <div key={`b-${site}`} className="flex items-center justify-between gap-2">
                        <span>
                          <span className="mr-1.5 rounded bg-destructive/15 px-1.5 py-0.5 text-[10px] text-destructive">
                            {t("Engelli", "Blocked")}
                          </span>
                          {site}
                        </span>
                        <button
                          type="button"
                          onClick={async () => setCnl(await engine.cnlRemoveSite(site))}
                          className="text-muted-foreground hover:text-destructive"
                        >
                          {t("Kaldır", "Remove")}
                        </button>
                      </div>
                    ))}
                  </div>
                )}
              </div>
            )}
          </div>
        )}

        {tab === "diagnose" && (
          <div className="grid gap-3">
            <div className="flex flex-wrap items-center gap-2">
              <Button size="sm" variant="secondary" disabled={testing} onClick={() => void runDiagnose()}>
                {testing ? <Loader2 className="size-3.5 animate-spin" aria-hidden /> : <RefreshCw className="size-3.5" aria-hidden />}
                {t("Tarayıcı entegrasyonunu test et", "Test browser integration")}
              </Button>
              <Button size="sm" disabled={repairing} onClick={() => void runRepair()}>
                {repairing ? <Loader2 className="size-3.5 animate-spin" aria-hidden /> : <Wrench className="size-3.5" aria-hidden />}
                {t("Tek tıkla onar", "One-click repair")}
              </Button>
            </div>
            {diag && (
              <>
                <ul className="divide-y divide-border rounded-lg border border-border">
                  {diag.checks.map((c) => (
                    <li key={c.id} className="flex items-start gap-2.5 px-3 py-2.5 text-sm">
                      {c.ok ? (
                        <CheckCircle2 className="mt-0.5 size-4 shrink-0 text-success" aria-hidden />
                      ) : (
                        <TriangleAlert className="mt-0.5 size-4 shrink-0 text-destructive" aria-hidden />
                      )}
                      <div className="min-w-0 flex-1">
                        <p className="font-medium">{c.label}</p>
                        <p className="text-xs break-all text-muted-foreground">{c.detail}</p>
                      </div>
                    </li>
                  ))}
                </ul>
                <dl className="grid gap-1 rounded-lg bg-muted/50 px-3 py-2 font-mono text-11 text-muted-foreground">
                  <div>
                    <dt className="inline font-sans font-medium text-foreground">{t("IPC soketi:", "IPC socket:")} </dt>
                    <dd className="inline break-all">{diag.socket_path}</dd>
                  </div>
                  <div>
                    <dt className="inline font-sans font-medium text-foreground">{t("Native host:", "Native host:")} </dt>
                    <dd className="inline break-all">{diag.host_path}</dd>
                  </div>
                </dl>
              </>
            )}
          </div>
        )}
      </div>

      {notice && (
        <p role="status" className="mt-3 text-xs text-muted-foreground">
          {notice}
        </p>
      )}
      {error && (
        <p role="alert" className="mt-3 text-xs text-destructive">
          {error}
        </p>
      )}
    </Dialog>
  );
}
