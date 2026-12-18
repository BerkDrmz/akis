import { useCallback, useEffect, useState } from "react";
import { AlertTriangle, FileUp, KeyRound, Puzzle, RotateCcw, ShieldCheck, Trash2 } from "lucide-react";
import { Dialog } from "@/components/ui/dialog";
import { Button } from "@/components/ui/button";
import { errorText } from "@/lib/engine";
import { pluginsApi, type PickedPlugin, type PluginManifest, type PluginsSnapshot } from "@/lib/engineExtra";
import { t } from "@/lib/i18n";
import { cn } from "@/lib/utils";

function formatCap(c: PluginManifest["capabilities"][number]): string {
  if (c.cap === "http_fetch") return c.hosts.join(", ");
  return { fs_none: t("dosya yok", "no files"), fs_read_output: t("çıktıyı okur", "reads output"), notify: t("bildirim", "notify"), read_metadata: t("üst veri", "metadata") }[c.cap];
}

/** Eklenti türünün kısa adı (#29). */
function kindLabel(k: PluginManifest["kind"]): string {
  return {
    site_resolver: t("site çözücü", "site resolver"),
    importer: t("içe aktarıcı", "importer"),
    pipeline_step: t("işlem hattı", "pipeline step"),
    notify_channel: t("bildirim", "notification"),
  }[k];
}

/** Uzun Ed25519 anahtarını okunur dörtlü gruplara böler. */
function keyGroups(hex: string): string {
  return hex.match(/.{1,4}/g)?.join(" ") ?? hex;
}

function CapChips({ m }: { m: PluginManifest }) {
  return (
    <div className="flex flex-wrap gap-1">
      {m.capabilities.map((c, i) => (
        <span key={i} className="rounded bg-muted px-1.5 py-0.5 font-mono text-[10px] text-muted-foreground">
          {formatCap(c)}
        </span>
      ))}
    </div>
  );
}

/**
 * İmzalı WASM eklentileri (§13 #29): `.akisplugin` paketini inceleyip kurma, açıp kapama, geri alma,
 * kaldırma ve güvenilen imzacılar. Site çözücü, içe aktarıcı ve işlem hattı eklentileri çalışır;
 * bildirim eklentisi (ağ erişimi gerekir) kurulmaz.
 */
export function PluginsDialog({ onClose }: { onClose: () => void }) {
  const [snap, setSnap] = useState<PluginsSnapshot | null>(null);
  const [picked, setPicked] = useState<PickedPlugin | null>(null);
  const [trustOk, setTrustOk] = useState(false);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [info, setInfo] = useState<string | null>(null);

  const load = useCallback(() => {
    pluginsApi.snapshot().then(setSnap, (e) => setError(errorText(e)));
  }, []);

  useEffect(load, [load]);

  const act = async (fn: () => Promise<unknown>, done?: string) => {
    setError(null);
    setInfo(null);
    setBusy(true);
    try {
      await fn();
      if (done) setInfo(done);
      load();
    } catch (e) {
      setError(errorText(e));
    } finally {
      setBusy(false);
    }
  };

  const pick = () =>
    act(async () => {
      setTrustOk(false);
      setPicked(await pluginsApi.pickBundle());
    });

  const install = () =>
    picked &&
    act(async () => {
      const p = await pluginsApi.install(picked.path, !picked.info.signer_trusted);
      setPicked(null);
      setInfo(t(`${p.manifest.name} v${p.manifest.version} kuruldu.`, `${p.manifest.name} v${p.manifest.version} installed.`));
    });

  const trusted = new Set(snap?.trusted_keys.map((k) => k.public_key_hex) ?? []);

  return (
    <Dialog title={t("Eklentiler", "Plugins")} onClose={onClose} className="max-w-2xl">
      <div className="grid gap-3 text-xs">
        <p className="flex items-start gap-1.5 text-muted-foreground">
          <ShieldCheck className="mt-0.5 size-4 shrink-0 text-primary" aria-hidden />
          {t(
            "Eklentiler Akış'ın tanımadığı bağlantıları (ör. ipfs://) HTTPS adresine çevirir, kendi liste biçimlerini içe aktarır ya da biten dosyaya yeni ad önerir. Yalnızca güvendiğiniz imzacıların paketleri kurulur; her eklenti yalıtılmış, süre ve bellek sınırlı çalışır, dosyalara ve ağa erişemez.",
            "Plugins turn links Akış doesn't know (e.g. ipfs://) into HTTPS addresses, import their own list formats, or suggest a new name for a finished file. Only packages from signers you trust are installed; each plugin runs isolated with time and memory limits and can't touch files or the network.",
          )}
        </p>

        {error && <p className="rounded-md border border-destructive/40 bg-destructive/10 px-3 py-2 text-destructive">{error}</p>}
        {info && <p className="rounded-md border border-emerald-500/40 bg-emerald-500/10 px-3 py-2 text-emerald-700 dark:text-emerald-300">{info}</p>}

        {picked ? (
          <div className="grid gap-2 rounded-lg border border-border bg-muted/20 p-3">
            <div className="flex items-baseline justify-between gap-2">
              <span className="text-sm font-medium">{picked.info.manifest.name}</span>
              <span className="font-mono text-[10px] text-muted-foreground">
                {kindLabel(picked.info.manifest.kind)} · {picked.info.manifest.id} · v{picked.info.manifest.version}
                {picked.info.installed_version && ` (${t("kurulu", "installed")}: v${picked.info.installed_version})`}
              </span>
            </div>
            <p className="text-muted-foreground">{picked.info.manifest.description}</p>
            <div className="grid gap-1">
              <span className="text-[11px] text-muted-foreground">{t("Yönlendirebileceği sunucular ve izinler", "Servers it may point to and permissions")}</span>
              <CapChips m={picked.info.manifest} />
            </div>
            <div className="grid gap-1">
              <span className="text-[11px] text-muted-foreground">{t("İmzacı anahtarı", "Signer key")}</span>
              <code className="break-all font-mono text-[11px]">{keyGroups(picked.info.signer_public_key_hex)}</code>
            </div>
            {picked.info.signer_trusted ? (
              <p className="flex items-center gap-1.5 text-[11px] text-emerald-700 dark:text-emerald-300">
                <ShieldCheck className="size-3.5" aria-hidden />
                {t(`Güvenilen imzacı: ${picked.info.signer_label}`, `Trusted signer: ${picked.info.signer_label}`)}
              </p>
            ) : (
              <label className="flex items-start gap-2 rounded-md border border-amber-500/40 bg-amber-500/10 px-2.5 py-2 text-[11px]">
                <input type="checkbox" className="mt-0.5" checked={trustOk} onChange={(e) => setTrustOk(e.target.checked)} />
                <span>
                  <AlertTriangle className="mr-1 inline size-3.5 text-amber-600" aria-hidden />
                  {t(
                    "Bu imzacıyı tanımıyorsunuz. Anahtarı eklentinin yazarından ayrı bir yoldan doğruladıysanız güvenin; bu imzacının gelecekteki paketleri de kurulabilecek.",
                    "You don't know this signer yet. Trust it only if you verified the key with the plugin's author separately; future packages from this signer will also be installable.",
                  )}
                </span>
              </label>
            )}
            <div className="flex justify-end gap-2">
              <Button size="sm" variant="ghost" onClick={() => setPicked(null)}>
                {t("Vazgeç", "Cancel")}
              </Button>
              <Button size="sm" disabled={busy || (!picked.info.signer_trusted && !trustOk)} onClick={() => void install()}>
                {picked.info.signer_trusted
                  ? picked.info.installed_version
                    ? t("Güncelle", "Update")
                    : t("Kur", "Install")
                  : t("Güven ve kur", "Trust and install")}
              </Button>
            </div>
          </div>
        ) : (
          <Button size="sm" variant="secondary" className="justify-self-start" disabled={busy} onClick={() => void pick()}>
            <FileUp className="size-3.5" aria-hidden />
            {t("Eklenti paketi seç (.akisplugin)…", "Choose plugin package (.akisplugin)…")}
          </Button>
        )}

        {snap && (
          <>
            <section className="grid gap-1.5">
              <h3 className="flex items-center gap-1.5 font-medium">
                <Puzzle className="size-3.5 text-muted-foreground" aria-hidden />
                {t(`Kurulu eklentiler (${snap.installed.length})`, `Installed plugins (${snap.installed.length})`)}
              </h3>
              {snap.installed.length === 0 ? (
                <p className="rounded-md border border-border bg-muted/30 px-3 py-2 text-muted-foreground">
                  {t("Kurulu eklenti yok.", "No plugins installed.")}
                </p>
              ) : (
                <div className="divide-y divide-border/60 rounded-lg border border-border">
                  {snap.installed.map((p) => {
                    const signerOk = trusted.has(p.signer_public_key_hex.toLowerCase());
                    return (
                      <div key={p.manifest.id} className={cn("flex items-center gap-3 px-3 py-2", !p.enabled && "opacity-60")}>
                        <input
                          type="checkbox"
                          checked={p.enabled}
                          disabled={busy}
                          aria-label={t(`${p.manifest.name} açık`, `${p.manifest.name} enabled`)}
                          onChange={(e) => void act(() => pluginsApi.setEnabled(p.manifest.id, e.target.checked))}
                        />
                        <div className="grid min-w-0 flex-1 gap-1">
                          <div className="truncate font-medium">
                            {p.manifest.name}{" "}
                            <span className="font-mono text-[10px] text-muted-foreground">
                              v{p.manifest.version} · {kindLabel(p.manifest.kind)}
                            </span>
                          </div>
                          <CapChips m={p.manifest} />
                          {!signerOk && (
                            <span className="text-[11px] text-amber-700 dark:text-amber-300">
                              {t("İmzacısına artık güvenilmiyor; çalışmaz.", "Its signer is no longer trusted; it won't run.")}
                            </span>
                          )}
                        </div>
                        {p.previous_manifest && (
                          <Button
                            size="sm"
                            variant="ghost"
                            disabled={busy}
                            onClick={() => void act(() => pluginsApi.rollback(p.manifest.id))}
                            title={t(`v${p.previous_manifest.version} sürümüne dön`, `Roll back to v${p.previous_manifest.version}`)}
                          >
                            <RotateCcw className="size-3.5" aria-hidden />
                            {t("Geri al", "Roll back")}
                          </Button>
                        )}
                        <Button
                          size="sm"
                          variant="ghost"
                          disabled={busy}
                          onClick={() => void act(() => pluginsApi.remove(p.manifest.id))}
                          aria-label={t("Eklentiyi kaldır", "Remove plugin")}
                        >
                          <Trash2 className="size-3.5 text-destructive" aria-hidden />
                        </Button>
                      </div>
                    );
                  })}
                </div>
              )}
            </section>

            {snap.trusted_keys.length > 0 && (
              <section className="grid gap-1.5">
                <h3 className="flex items-center gap-1.5 font-medium">
                  <KeyRound className="size-3.5 text-muted-foreground" aria-hidden />
                  {t(`Güvenilen imzacılar (${snap.trusted_keys.length})`, `Trusted signers (${snap.trusted_keys.length})`)}
                </h3>
                <div className="divide-y divide-border/60 rounded-lg border border-border">
                  {snap.trusted_keys.map((k) => (
                    <div key={k.public_key_hex} className="flex items-center gap-3 px-3 py-2">
                      <div className="grid min-w-0 flex-1 gap-0.5">
                        <span className="font-medium">{k.label}</span>
                        <code className="truncate font-mono text-[10px] text-muted-foreground">{keyGroups(k.public_key_hex)}</code>
                      </div>
                      <Button
                        size="sm"
                        variant="ghost"
                        disabled={busy}
                        onClick={() => void act(() => pluginsApi.untrust(k.public_key_hex))}
                      >
                        {t("Güveni kaldır", "Untrust")}
                      </Button>
                    </div>
                  ))}
                </div>
              </section>
            )}
          </>
        )}
      </div>
    </Dialog>
  );
}
