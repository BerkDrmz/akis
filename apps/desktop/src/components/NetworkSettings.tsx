import { useEffect, useId, useState } from "react";
import { motion } from "motion/react";
import { CheckCircle2, Loader2, TriangleAlert, X } from "lucide-react";
import { Button } from "@/components/ui/button";
import { engine, type NetworkConfig, type TestReport } from "@/lib/engine";
import { useUiBusy } from "@/lib/busy";
import { cn } from "@/lib/utils";
import { t } from "@/lib/i18n";

type ProxyMode = NetworkConfig["proxy"]["mode"];

const DNS_CHOICES: { value: string; label: string }[] = [
  { value: "system", label: t("Sistem", "System") },
  { value: "doh:cloudflare", label: "Cloudflare (DNS over HTTPS)" },
  { value: "doh:google", label: "Google (DNS over HTTPS)" },
  { value: "doh:quad9", label: "Quad9 (DNS over HTTPS)" },
  { value: "dot:cloudflare", label: "Cloudflare (DNS over TLS)" },
  { value: "dot:google", label: "Google (DNS over TLS)" },
  { value: "dot:quad9", label: "Quad9 (DNS over TLS)" },
];

function dnsValue(d: NetworkConfig["dns"]): string {
  if (d.mode === "system") return "system";
  return d.server.kind === "custom" ? "system" : `${d.mode}:${d.server.kind}`;
}

function dnsFrom(v: string): NetworkConfig["dns"] {
  if (v === "system") return { mode: "system" };
  const [mode, kind] = v.split(":") as ["doh" | "dot", "cloudflare" | "google" | "quad9"];
  return { mode, server: { kind } };
}

/** Cloudflare `cdn-cgi/trace` yanıtından okunabilir satırlar. */
function summarize(r: TestReport): string {
  const kv = Object.fromEntries(r.body.split("\n").map((l) => l.split("=") as [string, string]));
  const parts = [`HTTP ${r.status}`, `${r.millis} ms`];
  if (kv.ip) parts.push(t(`çıkış IP'si ${kv.ip}`, `exit IP ${kv.ip}`));
  if (kv.loc) parts.push(t(`konum ${kv.loc}`, `location ${kv.loc}`));
  return parts.join(" · ");
}

const field = "h-9 w-full rounded-md border border-border bg-transparent px-3 text-sm outline-none focus-visible:ring-2 focus-visible:ring-ring";

export function NetworkSettings({ onClose, onDiagnose }: { onClose: () => void; /** "Neden indiremiyorum?" teşhisini açar. */ onDiagnose?: () => void }) {
  const [cfg, setCfg] = useState<NetworkConfig | null>(null);
  useUiBusy();
  const [interfaces, setInterfaces] = useState<string[]>([]);
  const [manualUrl, setManualUrl] = useState("");
  const [test, setTest] = useState<{ state: "idle" | "running" | "ok" | "error"; text?: string }>({ state: "idle" });
  const [error, setError] = useState<string | null>(null);
  const ids = { proxy: useId(), url: useId(), bypass: useId(), dns: useId(), iface: useId() };

  useEffect(() => {
    engine.getNetwork().then((c) => {
      setCfg(c);
      if (c.proxy.mode === "manual") setManualUrl(c.proxy.url);
    });
    engine.interfaces().then(setInterfaces).catch(() => setInterfaces([]));
  }, []);

  useEffect(() => {
    const onKey = (e: KeyboardEvent) => e.key === "Escape" && onClose();
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [onClose]);

  if (!cfg) return null;

  const current = (): NetworkConfig => ({
    ...cfg,
    proxy: cfg.proxy.mode === "manual" ? { mode: "manual", url: manualUrl.trim() } : cfg.proxy,
  });

  const setProxyMode = (mode: ProxyMode) => {
    setTest({ state: "idle" });
    setCfg({ ...cfg, proxy: mode === "manual" ? { mode, url: manualUrl } : { mode } });
  };

  async function runTest() {
    setError(null);
    setTest({ state: "running" });
    try {
      setTest({ state: "ok", text: summarize(await engine.testNetwork(current())) });
    } catch (e) {
      setTest({ state: "error", text: String(e) });
    }
  }

  async function save() {
    setError(null);
    try {
      await engine.setNetwork(current());
      onClose();
    } catch (e) {
      setError(String(e));
    }
  }

  const modes: { mode: ProxyMode; label: string }[] = [
    { mode: "system", label: t("Sistem", "System") },
    { mode: "none", label: t("Yok", "None") },
    { mode: "manual", label: t("Elle", "Manual") },
  ];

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
        className="w-full max-w-lg rounded-xl border border-border bg-background p-5 shadow-2xl"
        initial={{ y: -12, opacity: 0 }}
        animate={{ y: 0, opacity: 1 }}
        transition={{ duration: 0.18 }}
      >
        <div className="mb-4 flex items-center">
          <h2 id="net-title" className="text-base font-semibold">{t("Ağ ayarları", "Network settings")}</h2>
          <Button variant="ghost" size="icon" className="ml-auto" onClick={onClose} aria-label={t("Kapat", "Close")}><X /></Button>
        </div>

        <fieldset className="mb-4">
          <legend id={ids.proxy} className="mb-1.5 text-sm font-medium">Proxy</legend>
          <div role="radiogroup" aria-labelledby={ids.proxy} className="inline-flex rounded-md border border-border p-0.5">
            {modes.map((m) => (
              <button
                key={m.mode}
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
            {cfg.proxy.mode === "system" && t("İşletim sisteminin proxy ayarı kullanılır (PAC betikleri henüz desteklenmiyor).", "The operating system's proxy setting is used (PAC scripts are not supported yet).")}
            {cfg.proxy.mode === "none" && t("Hiçbir proxy kullanılmaz; ortam değişkenleri de yok sayılır.", "No proxy is used; environment variables are ignored too.")}
            {cfg.proxy.mode === "manual" && t("socks5h:// adı proxy'de çözer; DNS sızıntısını önler.", "socks5h:// resolves names on the proxy; this prevents DNS leaks.")}
          </p>
          {cfg.proxy.mode === "manual" && (
            <div className="mt-2 grid gap-2">
              <label htmlFor={ids.url} className="sr-only">{t("Proxy adresi", "Proxy address")}</label>
              <input id={ids.url} className={field} value={manualUrl} spellCheck={false} placeholder={t("socks5h://127.0.0.1:1080 veya http://proxy:3128", "socks5h://127.0.0.1:1080 or http://proxy:3128")} onChange={(e) => setManualUrl(e.target.value)} />
              <label htmlFor={ids.bypass} className="text-xs text-muted-foreground">{t("Proxy'siz gidilecek adresler (virgülle)", "Addresses that bypass the proxy (comma-separated)")}</label>
              <input id={ids.bypass} className={field} value={cfg.no_proxy} spellCheck={false} placeholder={t("localhost,.sirket.local", "localhost,.company.local")} onChange={(e) => setCfg({ ...cfg, no_proxy: e.target.value })} />
            </div>
          )}
        </fieldset>

        <div className="mb-4">
          <label htmlFor={ids.dns} className="mb-1.5 block text-sm font-medium">DNS</label>
          <select id={ids.dns} className={field} value={dnsValue(cfg.dns)} onChange={(e) => setCfg({ ...cfg, dns: dnsFrom(e.target.value) })}>
            {DNS_CHOICES.map((c) => <option key={c.value} value={c.value}>{c.label}</option>)}
          </select>
          {cfg.proxy.mode === "manual" && cfg.dns.mode !== "system" && (
            <p className="mt-1.5 text-xs text-muted-foreground">{t("Proxy kullanılırken adları çoğunlukla proxy çözer; bu seçim proxy'siz adreslerde etkilidir.", "When a proxy is used, it usually resolves names; this choice only affects addresses that bypass the proxy.")}</p>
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
