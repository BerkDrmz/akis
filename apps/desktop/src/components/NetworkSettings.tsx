import { useEffect, useId, useState } from "react";
import { motion } from "motion/react";
import { CheckCircle2, FolderOpen, Loader2, RefreshCw, TriangleAlert, X } from "lucide-react";
import { Button } from "@/components/ui/button";
import { engine, type NetworkConfig, type TestReport } from "@/lib/engine";
import { networkExtraApi, protocolCacheApi, type HostProtocolProfile } from "@/lib/engineExtra";
import { useUiBusy } from "@/lib/busy";
import { cn } from "@/lib/utils";
import { t } from "@/lib/i18n";

type ProxyMode = NetworkConfig["proxy"]["mode"];

const DNS_CHOICES: { value: string; label: string }[] = [
  { value: "system", label: t("Sistem", "System") },
  { value: "doh:cloudflare", label: "Cloudflare (DNS over HTTPS)" },
  { value: "doh:google", label: "Google (DNS over HTTPS)" },
  { value: "doh:quad9", label: "Quad9 (DNS over HTTPS)" },
  { value: "doh:custom", label: t("Özel DoH sunucusu…", "Custom DoH server…") },
  { value: "dot:cloudflare", label: "Cloudflare (DNS over TLS)" },
  { value: "dot:google", label: "Google (DNS over TLS)" },
  { value: "dot:quad9", label: "Quad9 (DNS over TLS)" },
  { value: "dot:custom", label: t("Özel DoT sunucusu…", "Custom DoT server…") },
];

function dnsValue(d: NetworkConfig["dns"]): string {
  if (d.mode === "system") return "system";
  return `${d.mode}:${d.server.kind}`;
}

function summarize(r: TestReport): string {
  const kv = Object.fromEntries(r.body.split("\n").map((l) => l.split("=") as [string, string]));
  const parts = [`HTTP ${r.status}`, `${r.millis} ms`];
  if (kv.ip) parts.push(t(`çıkış IP'si ${kv.ip}`, `exit IP ${kv.ip}`));
  if (kv.loc) parts.push(t(`konum ${kv.loc}`, `location ${kv.loc}`));
  return parts.join(" · ");
}

const field = "h-9 w-full rounded-md border border-border bg-transparent px-3 text-sm outline-none focus-visible:ring-2 focus-visible:ring-ring";

export function NetworkSettings({ onClose, onDiagnose }: { onClose: () => void; onDiagnose?: () => void }) {
  const [cfg, setCfg] = useState<NetworkConfig | null>(null);
  useUiBusy();
  const [interfaces, setInterfaces] = useState<string[]>([]);
  const [manualUrl, setManualUrl] = useState("");
  const [pacUrl, setPacUrl] = useState("");
  const [customIp, setCustomIp] = useState("9.9.9.9");
  const [customName, setCustomName] = useState("dns.quad9.net");
  const [customPath, setCustomPath] = useState("/dns-query");
  const [test, setTest] = useState<{ state: "idle" | "running" | "ok" | "error"; text?: string }>({ state: "idle" });
  const [protocols, setProtocols] = useState<HostProtocolProfile[]>([]);
  const [error, setError] = useState<string | null>(null);
  const ids = { proxy: useId(), url: useId(), pac: useId(), bypass: useId(), dns: useId(), iface: useId() };

  useEffect(() => {
    engine.getNetwork().then((c) => {
      setCfg(c);
      if (c.proxy.mode === "manual") setManualUrl(c.proxy.url);
      if (c.proxy.mode === "pac") setPacUrl(c.proxy.url);
      if (c.dns.mode !== "system" && c.dns.server.kind === "custom") {
        setCustomIp(c.dns.server.ip);
        setCustomName(c.dns.server.name);
        setCustomPath(c.dns.server.path ?? "/dns-query");
      }
    });
    engine.interfaces().then(setInterfaces).catch(() => setInterfaces([]));
    protocolCacheApi.list().then(setProtocols).catch(() => setProtocols([]));
  }, []);

  useEffect(() => {
    const onKey = (e: KeyboardEvent) => e.key === "Escape" && onClose();
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [onClose]);

  if (!cfg) return null;

  const current = (): NetworkConfig => {
    const proxy =
      cfg.proxy.mode === "manual"
        ? ({ mode: "manual", url: manualUrl.trim() } as const)
        : cfg.proxy.mode === "pac"
          ? ({ mode: "pac", url: pacUrl.trim() } as const)
          : cfg.proxy;
    const dns: NetworkConfig["dns"] =
      cfg.dns.mode !== "system" && cfg.dns.server.kind === "custom"
        ? {
            mode: cfg.dns.mode,
            server: {
              kind: "custom",
              ip: customIp.trim(),
              name: customName.trim(),
              path: cfg.dns.mode === "doh" ? customPath.trim() || "/dns-query" : null,
            },
          }
        : cfg.dns;
    return { ...cfg, proxy, dns };
  };

  const setProxyMode = (mode: ProxyMode) => {
    setTest({ state: "idle" });
    if (mode === "manual") setCfg({ ...cfg, proxy: { mode, url: manualUrl } });
    else if (mode === "pac") setCfg({ ...cfg, proxy: { mode, url: pacUrl } });
    else setCfg({ ...cfg, proxy: { mode } });
  };

  async function importFromSystem() {
    setError(null);
    try {
      const sys = await networkExtraApi.detectSystemProxy();
      if (sys.pac_url) {
        setPacUrl(sys.pac_url);
        setCfg((c) => (c ? { ...c, proxy: { mode: "pac", url: sys.pac_url! }, no_proxy: sys.no_proxy } : c));
        setTest({ state: "ok", text: t(`Sistem PAC bulundu: ${sys.pac_url}`, `System PAC detected: ${sys.pac_url}`) });
        return;
      }
      const p = sys.https_proxy ?? sys.http_proxy ?? sys.socks_proxy;
      if (p) {
        setManualUrl(p);
        setCfg((c) => (c ? { ...c, proxy: { mode: "manual", url: p }, no_proxy: sys.no_proxy } : c));
        setTest({ state: "ok", text: t(`Sistem proxy'si alındı: ${p}`, `Imported system proxy: ${p}`) });
      } else {
        setTest({ state: "ok", text: t("Sistemde etkin proxy tanımlı değil.", "No active system proxy detected.") });
      }
    } catch (e) {
      setError(String(e));
    }
  }

  async function runTest() {
    setError(null);
    setTest({ state: "running" });
    try {
      const c = current();
      if (c.proxy.mode === "pac" && c.proxy.url) {
        await networkExtraApi.loadPac(c.proxy.url);
      }
      setTest({ state: "ok", text: summarize(await engine.testNetwork(c)) });
    } catch (e) {
      setTest({ state: "error", text: String(e) });
    }
  }

  async function save() {
    setError(null);
    try {
      const c = current();
      await engine.setNetwork(c);
      // PAC betiği yüklenemez ya da desteklenmeyen bir şey içerirse ayar kaydedilir ama pencere
      // kapanmaz: kullanıcı nedenini görmeli (betik hatalıyken bağlantılar kapalı kalır).
      if (c.proxy.mode === "pac" && c.proxy.url) {
        try {
          await networkExtraApi.loadPac(c.proxy.url);
        } catch (e) {
          setError(t(`Ayar kaydedildi ama PAC betiği kullanılamıyor: ${String(e)}`, `Settings saved, but the PAC script can't be used: ${String(e)}`));
          return;
        }
      }
      onClose();
    } catch (e) {
      setError(String(e));
    }
  }

  const modes: { mode: ProxyMode; label: string }[] = [
    { mode: "system", label: t("Sistem", "System") },
    { mode: "none", label: t("Yok", "None") },
    { mode: "pac", label: "PAC" },
    { mode: "manual", label: t("Elle", "Manual") },
  ];

  const isCustomDns = cfg.dns.mode !== "system" && cfg.dns.server.kind === "custom";

  return (
    <motion.div
      className="fixed inset-0 z-50 flex items-start justify-center bg-black/40 p-6"
      initial={{ opacity: 0 }}
      animate={{ opacity: 1 }}
      exit={{ opacity: 0 }}
      onMouseDown={(e) => e.target === e.currentTarget && onClose()}
    >
      <motion.section
        role="dialog"
        aria-modal="true"
        aria-labelledby="net-title"
        className="max-h-[calc(100vh-3rem)] w-full max-w-lg overflow-y-auto rounded-xl border border-border bg-background p-5 shadow-2xl"
        initial={{ y: -12, opacity: 0 }}
        animate={{ y: 0, opacity: 1 }}
        transition={{ duration: 0.18 }}
      >
        <div className="mb-4 flex items-center">
          <h2 id="net-title" className="text-base font-semibold">{t("Ağ ayarları", "Network settings")}</h2>
          <Button variant="ghost" size="icon" className="ml-auto" onClick={onClose} aria-label={t("Kapat", "Close")}><X /></Button>
        </div>

        <fieldset className="mb-4">
          <div className="mb-1.5 flex items-center justify-between gap-2">
            <legend id={ids.proxy} className="text-sm font-medium">Proxy</legend>
            <Button type="button" variant="ghost" size="sm" onClick={() => void importFromSystem()}>
              <RefreshCw className="size-3.5" aria-hidden />
              {t("Sistemden al", "Import from system")}
            </Button>
          </div>
          <div role="radiogroup" aria-labelledby={ids.proxy} className="inline-flex rounded-md border border-border p-0.5">
            {modes.map((m) => (
              <button
                key={m.mode}
                type="button"
                role="radio"
                aria-checked={cfg.proxy.mode === m.mode}
                onClick={() => setProxyMode(m.mode)}
                className={cn("rounded px-3 py-1 text-sm transition-colors", cfg.proxy.mode === m.mode ? "bg-primary text-primary-foreground" : "hover:bg-accent")}
              >
                {m.label}
              </button>
            ))}
          </div>
          <p className="mt-1.5 text-xs text-muted-foreground">
            {cfg.proxy.mode === "system" && t("İşletim sisteminin proxy ve PAC ayarı kullanılır.", "The operating system's proxy and PAC settings are used.")}
            {cfg.proxy.mode === "none" && t("Hiçbir proxy kullanılmaz; ortam değişkenleri de yok sayılır.", "No proxy is used; environment variables are ignored too.")}
            {cfg.proxy.mode === "pac" && t("PAC betiği (http(s):// adresi veya yerel .pac dosyası) istek başına değerlendirilir.", "PAC script (http(s):// URL or local .pac file) is evaluated per request.")}
            {cfg.proxy.mode === "manual" && t("socks5h:// adı proxy'de çözer; kimlik bilgisi için http://kullanici:parola@sunucu:port yazabilirsiniz (ayar dışa aktarımında gizlenir).", "socks5h:// resolves names on the proxy; you may use http://user:pass@host:port for authentication (stripped on settings export).")}
          </p>
          {cfg.proxy.mode === "pac" && (
            <div className="mt-2 flex gap-2">
              <label htmlFor={ids.pac} className="sr-only">{t("PAC adresi veya dosyası", "PAC URL or file")}</label>
              <input
                id={ids.pac}
                className={field}
                value={pacUrl}
                spellCheck={false}
                placeholder={t("https://sirket.local/proxy.pac veya /yol/proxy.pac", "https://corp.local/proxy.pac or /path/proxy.pac")}
                onChange={(e) => setPacUrl(e.target.value)}
              />
              <Button
                type="button"
                variant="secondary"
                onClick={() => {
                  void networkExtraApi.pickPacFile().then((p) => {
                    if (p) setPacUrl(p);
                  });
                }}
                aria-label={t("PAC dosyası seç", "Pick PAC file")}
              >
                <FolderOpen className="size-4" aria-hidden />
              </Button>
            </div>
          )}
          {cfg.proxy.mode === "manual" && (
            <div className="mt-2 grid gap-2">
              <label htmlFor={ids.url} className="sr-only">{t("Proxy adresi", "Proxy address")}</label>
              <input id={ids.url} className={field} value={manualUrl} spellCheck={false} placeholder={t("socks5h://127.0.0.1:1080 veya http://kullanici:parola@proxy:3128", "socks5h://127.0.0.1:1080 or http://user:pass@proxy:3128")} onChange={(e) => setManualUrl(e.target.value)} />
              <label htmlFor={ids.bypass} className="text-xs text-muted-foreground">{t("Proxy'siz gidilecek adresler (virgülle)", "Addresses that bypass the proxy (comma-separated)")}</label>
              <input id={ids.bypass} className={field} value={cfg.no_proxy} spellCheck={false} placeholder={t("localhost,.sirket.local", "localhost,.company.local")} onChange={(e) => setCfg({ ...cfg, no_proxy: e.target.value })} />
            </div>
          )}
        </fieldset>

        <div className="mb-4">
          <label htmlFor={ids.dns} className="mb-1.5 block text-sm font-medium">DNS</label>
          <select
            id={ids.dns}
            className={field}
            value={dnsValue(cfg.dns)}
            onChange={(e) => {
              const v = e.target.value;
              if (v === "system") return setCfg({ ...cfg, dns: { mode: "system" } });
              const [mode, kind] = v.split(":") as ["doh" | "dot", "cloudflare" | "google" | "quad9" | "custom"];
              if (kind === "custom") {
                setCfg({
                  ...cfg,
                  dns: { mode, server: { kind: "custom", ip: customIp, name: customName, path: mode === "doh" ? customPath : null } },
                });
              } else {
                setCfg({ ...cfg, dns: { mode, server: { kind } } });
              }
            }}
          >
            {DNS_CHOICES.map((c) => <option key={c.value} value={c.value}>{c.label}</option>)}
          </select>
          {isCustomDns && (
            <div className="mt-2 grid grid-cols-2 gap-2">
              <input className={field} value={customIp} onChange={(e) => setCustomIp(e.target.value)} placeholder={t("IP (ör. 9.9.9.9)", "IP (e.g. 9.9.9.9)")} spellCheck={false} />
              <input className={field} value={customName} onChange={(e) => setCustomName(e.target.value)} placeholder={t("TLS adı (dns.quad9.net)", "TLS name (dns.quad9.net)")} spellCheck={false} />
              {cfg.dns.mode === "doh" && (
                <input className={cn(field, "col-span-2")} value={customPath} onChange={(e) => setCustomPath(e.target.value)} placeholder="/dns-query" spellCheck={false} />
              )}
            </div>
          )}
          {cfg.proxy.mode === "manual" && cfg.dns.mode !== "system" && (
            <p className="mt-1.5 text-xs text-muted-foreground">{t("Proxy kullanılırken adları çoğunlukla proxy çözer; bu seçim proxy'siz adreslerde ve FTP bağlantılarında etkilidir.", "When a proxy is used, it usually resolves names; this choice applies to bypassed addresses and FTP connections.")}</p>
          )}
        </div>

        <div className="mb-5">
          <label htmlFor={ids.iface} className="mb-1.5 block text-sm font-medium">{t("Ağ bağdaştırıcısı", "Network adapter")}</label>
          <select id={ids.iface} className={field} value={cfg.interface ?? ""} onChange={(e) => setCfg({ ...cfg, interface: e.target.value || null })}>
            <option value="">{t("Hepsi (sistem seçer)", "All (system chooses)")}</option>
            {interfaces.map((i) => <option key={i} value={i}>{i}</option>)}
          </select>
          <p className="mt-1.5 text-xs text-muted-foreground">{t("Seçilirse indirmeler yalnızca bu bağdaştırıcıdan çıkar; o bağdaştırıcı düşerse başka yoldan veri gönderilmez (VPN için).", "If selected, downloads go out only through this adapter; if it goes down, no data is sent any other way (for VPNs).")}</p>
        </div>

        {protocols.length > 0 && (
          <div className="mb-4 rounded-md border border-border bg-muted/20 p-2.5 text-xs">
            <div className="mb-1 flex items-center justify-between font-medium">
              <span>{t(`Öğrenilen HTTP/2 & Alt-Svc (H3) önbelleği (${protocols.length})`, `Learned HTTP/2 & Alt-Svc (H3) cache (${protocols.length})`)}</span>
            </div>
            <div className="grid max-h-24 gap-1 overflow-y-auto font-mono text-[11px]">
              {protocols.slice(0, 8).map((p) => (
                <div key={p.host} className="flex items-center justify-between gap-2 text-muted-foreground">
                  <span className="truncate text-foreground">{p.host}</span>
                  <span className="shrink-0">{p.negotiated.toUpperCase()} → {p.preferred.toUpperCase()}</span>
                </div>
              ))}
            </div>
          </div>
        )}

        <div aria-live="polite" className="mb-4 min-h-5 text-sm">
          {test.state === "running" && <span className="inline-flex items-center gap-2 text-muted-foreground"><Loader2 className="size-4 animate-spin" aria-hidden /> {t("Deneniyor…", "Testing…")}</span>}
          {test.state === "ok" && <span className="inline-flex items-center gap-2 text-success"><CheckCircle2 className="size-4" aria-hidden /> {test.text}</span>}
          {test.state === "error" && <span className="inline-flex items-start gap-2 text-destructive"><TriangleAlert className="mt-0.5 size-4 shrink-0" aria-hidden /> {test.text}</span>}
          {error && <span role="alert" className="text-destructive">{error}</span>}
        </div>

        <div className="flex gap-2">
          <Button variant="secondary" onClick={runTest} disabled={test.state === "running"}>Test</Button>
          {onDiagnose && <Button variant="ghost" onClick={onDiagnose}>{t("Bir adresi sına…", "Test an address…")}</Button>}
          <Button className="ml-auto" variant="ghost" onClick={onClose}>{t("Vazgeç", "Cancel")}</Button>
          <Button onClick={save}>{t("Kaydet", "Save")}</Button>
        </div>
        <p className="mt-3 text-xs text-muted-foreground">{t("Yeni ayar sonradan başlayan veya sürdürülen indirmelere uygulanır.", "The new setting applies to downloads that start or resume afterwards.")}</p>
      </motion.section>
    </motion.div>
  );
}
