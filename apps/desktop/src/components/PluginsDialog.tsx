import { useEffect, useState } from "react";
import { Play, Puzzle, RotateCcw, ShieldCheck } from "lucide-react";
import { Dialog } from "@/components/ui/dialog";
import { Button } from "@/components/ui/button";
import { errorText } from "@/lib/engine";
import { pluginsApi, type PluginManifest, type PluginsSnapshot, type WasmSandboxDemoResult } from "@/lib/engineExtra";
import { t } from "@/lib/i18n";

function formatCap(c: PluginManifest["capabilities"][number]): string {
  if (c.cap === "http_fetch") return `http:fetch(${c.hosts.join(", ")})`;
  return c.cap.replace("_", ":");
}

/**
 * Ed25519 imzalı yetenek tabanlı WASM eklenti kataloğu, canlı bayt kodu sanal alan sınayıcısı ve geri alma penceresi (§7, §13 #29).
 */
export function PluginsDialog({ onClose }: { onClose: () => void }) {
  const [snap, setSnap] = useState<PluginsSnapshot | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [testUrl, setTestUrl] = useState("HTTPS://IPFS.IO/ipfs/QmExampleHash");
  const [demo, setDemo] = useState<WasmSandboxDemoResult | null>(null);
  const [demoErr, setDemoErr] = useState<string | null>(null);
  const [running, setRunning] = useState(false);

  const load = () => {
    pluginsApi.snapshot().then(setSnap, (e) => setError(errorText(e)));
  };

  useEffect(() => {
    load();
  }, []);

  const runDemo = async () => {
    setRunning(true);
    setDemo(null);
    setDemoErr(null);
    try {
      setDemo(await pluginsApi.runSandboxDemo(testUrl));
    } catch (e) {
      setDemoErr(errorText(e));
    } finally {
      setRunning(false);
    }
  };

  return (
    <Dialog title={t("WASM Eklentileri ve Katalog", "WASM Plugins & Catalog")} onClose={onClose} className="max-w-2xl">
      <div className="grid gap-3 text-xs">
        <p className="flex items-center gap-1.5 text-muted-foreground">
          <ShieldCheck className="size-4 shrink-0 text-primary" aria-hidden />
          {t(
            "Tüm eklentiler Ed25519 imzası, SHA-256 özeti, yakıt sayacı (fuel), 4 MiB bellek sınırı ve yetenek tabanlı HTTPS/SSRF izin listesiyle çalışır.",
            "All plugins run under Ed25519 signature checks, SHA-256 verification, fuel metering, a 4 MiB memory cap and HTTPS/SSRF allowlists.",
          )}
        </p>

        {error && <p className="text-destructive">{error}</p>}

        <div className="grid gap-1.5 rounded-md border border-border bg-muted/20 p-2.5">
          <div className="font-medium">{t("Canlı WASM Sandbox Sınayıcı (yakıt + yetenek denetimi)", "Live WASM Sandbox Tester (fuel + capability check)")}</div>
          <div className="flex gap-1.5">
            <input
              value={testUrl}
              onChange={(e) => setTestUrl(e.target.value)}
              spellCheck={false}
              className="h-8 flex-1 rounded-md border border-border bg-background px-2 font-mono text-[11px]"
              placeholder="HTTPS://IPFS.IO/ipfs/Qm..."
            />
            <Button size="sm" variant="secondary" disabled={running || !testUrl.trim()} onClick={() => void runDemo()}>
              <Play className="size-3.5" aria-hidden />
              {t("Çalıştır", "Run")}
            </Button>
          </div>
          {demo && (
            <div className="rounded bg-background/70 px-2 py-1.5 font-mono text-[11px] text-success">
              <div>{t("Çıktı:", "Output:")} {demo.rewritten}</div>
              <div className="text-[10px] text-muted-foreground">
                {t(`Yakıt: ${demo.fuel_consumed} yönerge · Bellek: ${demo.memory_pages * 64} KiB · Günlük: ${demo.logs.length}`, `Fuel: ${demo.fuel_consumed} ops · Memory: ${demo.memory_pages * 64} KiB · Logs: ${demo.logs.length}`)}
              </div>
            </div>
          )}
          {demoErr && <p className="font-mono text-[11px] text-destructive">{demoErr}</p>}
        </div>

        {snap && (
          <>
            <div className="grid gap-1.5">
              <h3 className="font-medium">{t(`Kurulu eklentiler (${snap.installed.length})`, `Installed plugins (${snap.installed.length})`)}</h3>
              {snap.installed.length === 0 ? (
                <p className="rounded-md border border-border bg-muted/30 px-3 py-2 text-muted-foreground">
                  {t("Henüz üçüncü taraf WASM eklentisi kurulmadı.", "No third-party WASM plugins installed yet.")}
                </p>
              ) : (
                snap.installed.map((p) => (
                  <div key={p.manifest.id} className="flex items-center justify-between gap-2 rounded-md border border-border p-2.5">
                    <div>
                      <div className="font-medium">{p.manifest.name} <span className="font-mono text-[10px] text-muted-foreground">v{p.manifest.version}</span></div>
                      <div className="text-[11px] text-muted-foreground">{p.manifest.capabilities.map(formatCap).join(" · ")}</div>
                    </div>
                    {p.previous_manifest && (
                      <Button
                        size="sm"
                        variant="secondary"
                        onClick={() => void pluginsApi.rollback(p.manifest.id).then(load, (e) => setError(errorText(e)))}
                      >
                        <RotateCcw className="size-3.5" />
                        {t("Geri al", "Rollback")}
                      </Button>
                    )}
                  </div>
                ))
              )}
            </div>

            <div className="grid gap-1.5">
              <h3 className="flex items-center gap-1.5 font-medium">
                <Puzzle className="size-3.5 text-muted-foreground" aria-hidden />
                {t(`Örnek referans kataloğu (${snap.reference_catalog.length})`, `Reference catalog (${snap.reference_catalog.length})`)}
              </h3>
              <div className="grid gap-1.5">
                {snap.reference_catalog.map((mf) => (
                  <div key={mf.id} className="rounded-md border border-border/80 bg-muted/20 p-2.5">
                    <div className="flex items-center justify-between gap-2">
                      <span className="font-medium">{mf.name}</span>
                      <span className="rounded bg-muted px-1.5 py-0.5 font-mono text-[10px]">{mf.kind} · v{mf.version}</span>
                    </div>
                    <p className="mt-0.5 text-muted-foreground">{mf.description}</p>
                    <p className="mt-1 font-mono text-[10px] text-muted-foreground">
                      {t("İzinler:", "Capabilities:")} {mf.capabilities.map(formatCap).join(" · ")} · export: {mf.entry_export}
                    </p>
                  </div>
                ))}
              </div>
            </div>
          </>
        )}
      </div>
    </Dialog>
  );
}
