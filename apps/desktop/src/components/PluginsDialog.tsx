import { useEffect, useState } from "react";
import { Puzzle, RotateCcw, ShieldCheck } from "lucide-react";
import { Dialog } from "@/components/ui/dialog";
import { Button } from "@/components/ui/button";
import { errorText } from "@/lib/engine";
import { pluginsApi, type PluginManifest, type PluginsSnapshot } from "@/lib/engineExtra";
import { t } from "@/lib/i18n";

function formatCap(c: PluginManifest["capabilities"][number]): string {
  if (c.cap === "http_fetch") return `http:fetch(${c.hosts.join(", ")})`;
  return c.cap.replace("_", ":");
}

/**
 * Ed25519 imzalı yetenek tabanlı WASM eklenti kataloğu ve geri alma penceresi (§7, §13 #29).
 */
export function PluginsDialog({ onClose }: { onClose: () => void }) {
  const [snap, setSnap] = useState<PluginsSnapshot | null>(null);
  const [error, setError] = useState<string | null>(null);

  const load = () => {
    pluginsApi.snapshot().then(setSnap, (e) => setError(errorText(e)));
  };

  useEffect(() => {
    load();
  }, []);

  return (
    <Dialog title={t("WASM Eklentileri ve Katalog", "WASM Plugins & Catalog")} onClose={onClose} className="max-w-2xl">
      <div className="grid gap-3 text-xs">
        <p className="flex items-center gap-1.5 text-muted-foreground">
          <ShieldCheck className="size-4 shrink-0 text-primary" aria-hidden />
          {t(
            "Tüm eklentiler Ed25519 imzası, SHA-256 özeti ve yetenek tabanlı HTTPS/SSRF izin listesiyle doğrulanır; yerel ağa erişemez.",
            "All plugins are verified with Ed25519 signatures, SHA-256 hashes and capability-based HTTPS/SSRF allowlists.",
          )}
        </p>

        {error && <p className="text-destructive">{error}</p>}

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
