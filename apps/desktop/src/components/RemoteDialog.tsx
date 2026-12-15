import { useCallback, useEffect, useState } from "react";
import { Check, Copy, Laptop, QrCode, Radio, Send, Shield, Smartphone, Trash2 } from "lucide-react";
import { Button } from "@/components/ui/button";
import { Dialog, field } from "@/components/ui/dialog";
import { engine, errorText, type PairingCodeInfo, type RemoteStatus } from "@/lib/engine";
import { t } from "@/lib/i18n";
import { cn, formatBytes } from "@/lib/utils";

type Tab = "control" | "send";

function fmtTime(unix: number): string {
  if (!unix) return "—";
  return new Date(unix * 1000).toLocaleString();
}

/**
 * Uzaktan kontrol (N01) ve Cihaza Gönder (N03) penceresi.
 */
export function RemoteDialog({
  initialTarget,
  onClose,
}: {
  initialTarget?: string;
  onClose: () => void;
}) {
  const [tab, setTab] = useState<Tab>(initialTarget ? "send" : "control");
  const [st, setSt] = useState<RemoteStatus | null>(null);
  const [codeInfo, setCodeInfo] = useState<PairingCodeInfo | null>(null);
  const [port, setPort] = useState("8463");
  const [listenAddr, setListenAddr] = useState("0.0.0.0");
  const [deviceName, setDeviceName] = useState("Akış");

  // Cihaza Gönder (N03)
  const [peerUrl, setPeerUrl] = useState("");
  const [peerCode, setPeerCode] = useState("");
  const [peerFp, setPeerFp] = useState("");
  const [selectedPeer, setSelectedPeer] = useState("");
  const [sendTarget, setSendTarget] = useState(initialTarget ?? "");
  const [busy, setBusy] = useState(false);
  const [copied, setCopied] = useState<string | null>(null);
  const [notice, setNotice] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);

  const load = useCallback(async () => {
    try {
      const s = await engine.remoteStatus();
      setSt(s);
      setPort(String(s.config.port));
      setListenAddr(s.config.listen_addr);
      setDeviceName(s.config.device_name);
      if (s.peers.length > 0) {
        setSelectedPeer((cur) => cur || s.peers[0].id);
      }
    } catch (e) {
      setError(errorText(e));
    }
  }, []);

  useEffect(() => {
    void load();
  }, [load]);

  // N03: Gönderme sekmesi açıkken LAN keşif penceresini aç, kapanınca 60 sn geri sayımlı kapat.
  useEffect(() => {
    if (tab !== "send") return;
    void engine.remoteSetSendWindow(true).then(() => load());
    return () => {
      void engine.remoteSetSendWindow(false);
    };
  }, [tab, load]);

  const copy = async (key: string, text: string) => {
    await engine.clipboardWrite(text);
    setCopied(key);
    setTimeout(() => setCopied((k) => (k === key ? null : k)), 1800);
  };

  if (!st) return null;

  const saveConfig = async (enabled: boolean) => {
    setError(null);
    setNotice(null);
    try {
      const next = await engine.remoteSetConfig({
        ...st.config,
        enabled,
        listen_addr: listenAddr.trim() || "0.0.0.0",
        port: Number(port) || 8463,
        device_name: deviceName.trim() || "Akış",
      });
      setSt(next);
      setCodeInfo(null);
    } catch (e) {
      setError(errorText(e));
    }
  };

  return (
    <Dialog title={t("Uzaktan Kontrol ve Cihaza Gönder", "Remote Control & Send to Device")} onClose={onClose} className="max-w-2xl">
      <div className="grid gap-3 text-xs">
        <div role="tablist" className="flex gap-1 rounded-lg bg-muted p-1">
          {(
            [
              ["control", t("Uzaktan Kontrol (N01)", "Remote Control (N01)"), Smartphone],
              ["send", t("Cihaza Gönder (N03)", "Send to Device (N03)"), Send],
            ] as const
          ).map(([id, label, Icon]) => (
            <button
              key={id}
              type="button"
              role="tab"
              aria-selected={tab === id}
              onClick={() => setTab(id)}
              className={cn(
                "flex-1 rounded-md px-3 py-1.5 font-medium transition-colors",
                tab === id ? "bg-background text-foreground shadow-sm" : "text-muted-foreground hover:text-foreground",
              )}
            >
              <Icon className="mr-1.5 inline h-3.5 w-3.5" />
              {label}
            </button>
          ))}
        </div>

        {error && <p className="rounded-md border border-destructive/40 bg-destructive/10 px-3 py-2 text-destructive">{error}</p>}
        {notice && (
          <p className="rounded-md border border-emerald-500/40 bg-emerald-500/10 px-3 py-2 text-emerald-700 dark:text-emerald-300">
            {notice}
          </p>
        )}

        {tab === "control" && (
          <div className="grid gap-3">
            <div className="grid gap-2.5 rounded-lg border border-border p-3">
              <div className="flex items-center justify-between gap-2">
                <label className="flex items-center gap-2 text-sm font-medium">
                  <input
                    type="checkbox"
                    checked={st.config.enabled}
                    onChange={(e) => void saveConfig(e.target.checked)}
                  />
                  {t("Yerel ağda uzaktan kontrolü aç (varsayılan kapalı)", "Enable LAN remote control (off by default)")}
                </label>
                <span
                  className={cn(
                    "rounded px-2 py-0.5 text-[11px] font-medium",
                    st.running ? "bg-emerald-500/15 text-emerald-700 dark:text-emerald-300" : "bg-muted text-muted-foreground",
                  )}
                >
                  {st.running ? `${t("Dinliyor", "Listening")}: ${st.listen_addr}` : t("Kapalı", "Stopped")}
                </span>
              </div>

              <div className="grid grid-cols-3 gap-2">
                <label className="grid gap-1">
                  <span className="text-muted-foreground">{t("Cihaz adı", "Device name")}</span>
                  <input value={deviceName} onChange={(e) => setDeviceName(e.target.value)} className={field} />
                </label>
                <label className="grid gap-1">
                  <span className="text-muted-foreground">{t("Dinleme adresi", "Listen address")}</span>
                  <input value={listenAddr} onChange={(e) => setListenAddr(e.target.value)} className={field} />
                </label>
                <label className="grid gap-1">
                  <span className="text-muted-foreground">{t("Port (varsayılan 8463)", "Port (default 8463)")}</span>
                  <div className="flex gap-1">
                    <input type="number" value={port} onChange={(e) => setPort(e.target.value)} className={cn(field, "min-w-0 flex-1")} />
                    <Button size="sm" variant="secondary" onClick={() => void saveConfig(st.config.enabled)}>
                      {t("Kaydet", "Save")}
                    </Button>
                  </div>
                </label>
              </div>

              <div className="flex items-center gap-2 rounded bg-muted/60 px-2.5 py-1.5 text-[11px]">
                <Shield className="h-3.5 w-3.5 shrink-0 text-primary" />
                <span className="truncate font-mono">{t("Parmak izi", "Fingerprint")}: {st.fingerprint}</span>
                <Button size="sm" variant="ghost" onClick={() => void copy("fp", st.fingerprint)}>
                  {copied === "fp" ? <Check className="h-3 w-3" /> : <Copy className="h-3 w-3" />}
                </Button>
              </div>
              <p className="text-[11px] text-muted-foreground">
                {t(
                  "Yalnızca yerel ağ (LAN) adresleri kabul edilir; çapraz kökenli web sayfaları 403 ile engellenir.",
                  "Only LAN addresses are accepted; cross-origin web pages are blocked with 403.",
                )}
              </p>
            </div>

            {st.running && (
              <div className="grid gap-2 rounded-lg border border-border p-3">
                <div className="flex items-center justify-between">
                  <span className="font-medium">{t("Yeni cihaz eşleştir (6 haneli kod / QR)", "Pair a new device (6-digit code / QR)")}</span>
                  <Button
                    size="sm"
                    onClick={async () => {
                      try {
                        setCodeInfo(await engine.remoteGenerateCode());
                      } catch (e) {
                        setError(errorText(e));
                      }
                    }}
                  >
                    <QrCode className="mr-1 h-3.5 w-3.5" />
                    {t("Eşleştirme kodu üret", "Generate pairing code")}
                  </Button>
                </div>
                {codeInfo && (
                  <div className="flex flex-wrap items-center justify-between gap-2 rounded-md bg-primary/10 p-3">
                    <div>
                      <div className="font-mono text-2xl font-bold tracking-[0.25em]">{codeInfo.code}</div>
                      <p className="text-[11px] text-muted-foreground">
                        {t("Tek kullanımlık · 5 dk geçerli", "Single-use · valid for 5 min")}
                      </p>
                    </div>
                    <div className="flex gap-1">
                      <Button size="sm" variant="secondary" onClick={() => void copy("code", codeInfo.code)}>
                        {copied === "code" ? <Check className="mr-1 h-3 w-3" /> : <Copy className="mr-1 h-3 w-3" />}
                        {t("Kodu kopyala", "Copy code")}
                      </Button>
                      <Button size="sm" variant="secondary" onClick={() => void copy("qr", codeInfo.qr_uri)}>
                        {copied === "qr" ? <Check className="mr-1 h-3 w-3" /> : <QrCode className="mr-1 h-3 w-3" />}
                        {t("QR URI kopyala", "Copy QR URI")}
                      </Button>
                    </div>
                  </div>
                )}
              </div>
            )}

            <div className="grid gap-1.5 rounded-lg border border-border p-3">
              <span className="font-medium">
                {t(`Eşleşmiş cihazlar (${st.devices.length})`, `Paired devices (${st.devices.length})`)}
              </span>
              {st.devices.length === 0 ? (
                <p className="text-muted-foreground">{t("Henüz eşleşmiş cihaz yok.", "No paired devices yet.")}</p>
              ) : (
                st.devices.map((d) => (
                  <div key={d.id} className="flex items-center justify-between gap-2 border-t border-border/50 pt-2">
                    <div className="min-w-0">
                      <div className="font-medium">{d.name}</div>
                      <div className="text-[11px] text-muted-foreground">
                        {t("Eşleşti", "Paired")}: {fmtTime(d.paired_at)} · {t("Son görülme", "Last seen")}: {fmtTime(d.last_seen)}
                      </div>
                    </div>
                    <Button
                      size="sm"
                      variant="destructive"
                      onClick={async () => {
                        setSt(await engine.remoteUnpairDevice(d.id));
                        setNotice(t(`${d.name} kaldırıldı; erişimi anında kesildi.`, `Removed ${d.name}; access revoked immediately.`));
                      }}
                    >
                      <Trash2 className="mr-1 h-3 w-3" />
                      {t("Kaldır", "Revoke")}
                    </Button>
                  </div>
                ))
              )}
            </div>
          </div>
        )}

        {tab === "send" && (
          <div className="grid gap-3">
            {st.discovery && (
              <div className="flex items-center gap-2 rounded-md border border-primary/30 bg-primary/5 px-3 py-2 text-[11px]">
                <Radio className="h-3.5 w-3.5 text-primary" />
                <span>
                  {t("LAN keşif kimliği (bu oturuma özel)", "LAN discovery identity (ephemeral)")}:{" "}
                  <code>{st.discovery.ephemeral_id}</code> ({st.discovery.service_type})
                </span>
              </div>
            )}

            <div className="grid gap-2 rounded-lg border border-border p-3">
              <span className="font-medium">{t("Hedef Akış cihazıyla eşleş", "Pair with a target Akış device")}</span>
              <div className="grid grid-cols-3 gap-2">
                <input
                  value={peerUrl}
                  onChange={(e) => setPeerUrl(e.target.value)}
                  placeholder={t("https://192.168.1.10:8463 ya da akis://pair?… adresi", "https://192.168.1.10:8463 or akis://pair?… link")}
                  className={cn(field, "col-span-2")}
                />
                <input
                  value={peerCode}
                  onChange={(e) => setPeerCode(e.target.value)}
                  placeholder={t("6 haneli kod", "6-digit code")}
                  className={field}
                />
                <input
                  value={peerFp}
                  onChange={(e) => setPeerFp(e.target.value)}
                  placeholder={t("Karşı ekrandaki parmak izi (önerilir)", "Fingerprint shown on the other screen (recommended)")}
                  spellCheck={false}
                  className={cn(field, "col-span-3 font-mono text-[11px]")}
                />
              </div>
              <p className="text-[11px] text-muted-foreground">
                {t(
                  "Bağlantı şifreli ve karşı cihazın sertifikasına sabitlenir. Parmak izini girmezseniz ilk görülen sertifika kabul edilir; eşleştikten sonra aşağıdaki parmak izini karşı ekranla karşılaştırın.",
                  "The connection is encrypted and pinned to the other device's certificate. Without a fingerprint the first certificate seen is accepted; compare the fingerprint below with the other screen after pairing.",
                )}
              </p>
              <div className="flex justify-end">
                <Button
                  size="sm"
                  disabled={busy || !peerUrl.trim() || (!peerCode.trim() && !peerUrl.trim().startsWith("akis://"))}
                  onClick={async () => {
                    setBusy(true);
                    setError(null);
                    try {
                      const next = await engine.remotePairPeer(peerUrl.trim(), peerCode.trim(), peerFp.trim() || null);
                      setSt(next);
                      setPeerCode("");
                      setPeerFp("");
                      const last = next.peers[next.peers.length - 1];
                      if (last) setSelectedPeer(last.id);
                      setNotice(
                        t(
                          `Eşleştirildi. Karşı cihazın sertifikası: ${last?.fingerprint ?? "?"}`,
                          `Paired. The other device's certificate: ${last?.fingerprint ?? "?"}`,
                        ),
                      );
                    } catch (e) {
                      setError(errorText(e));
                    } finally {
                      setBusy(false);
                    }
                  }}
                >
                  <Laptop className="mr-1 h-3.5 w-3.5" />
                  {t("Eşleş", "Pair")}
                </Button>
              </div>
            </div>

            <div className="grid gap-2 rounded-lg border border-border p-3">
              <span className="font-medium">{t("Dosya, URL veya Magnet gönder (4 MiB parçalı + SHA-256)", "Send file, URL or Magnet (4 MiB chunks + SHA-256)")}</span>
              <div className="grid grid-cols-3 gap-2">
                <select
                  value={selectedPeer}
                  onChange={(e) => setSelectedPeer(e.target.value)}
                  className={field}
                >
                  <option value="">{t("Hedef seçin…", "Select target…")}</option>
                  {st.peers.map((p) => (
                    <option key={p.id} value={p.id}>
                      {p.name} ({p.base_url})
                    </option>
                  ))}
                </select>
                <input
                  value={sendTarget}
                  onChange={(e) => setSendTarget(e.target.value)}
                  placeholder={t("Dosya yolu, URL veya magnet:?", "File path, URL, or magnet:?")}
                  className={cn(field, "col-span-2")}
                />
              </div>
              <div className="flex items-center justify-between gap-2">
                {selectedPeer && (
                  <Button
                    size="sm"
                    variant="ghost"
                    onClick={async () => {
                      const next = await engine.remoteRemovePeer(selectedPeer);
                      setSt(next);
                      setSelectedPeer(next.peers[0]?.id ?? "");
                    }}
                  >
                    <Trash2 className="mr-1 h-3 w-3" />
                    {t("Hedefi unut", "Forget target")}
                  </Button>
                )}
                <Button
                  size="sm"
                  className="ml-auto"
                  disabled={busy || !selectedPeer || !sendTarget.trim()}
                  onClick={async () => {
                    setBusy(true);
                    setError(null);
                    setNotice(null);
                    try {
                      const res = await engine.remoteSendToPeer(selectedPeer, sendTarget.trim());
                      setNotice(
                        res.mode === "file"
                          ? t(
                              `Dosya aktarıldı (${formatBytes(res.bytes_sent)}, SHA-256 doğrulandı).`,
                              `File transferred (${formatBytes(res.bytes_sent)}, SHA-256 verified).`,
                            )
                          : t(`Gönderildi (${res.mode}).`, `Sent (${res.mode}).`),
                      );
                    } catch (e) {
                      setError(errorText(e));
                    } finally {
                      setBusy(false);
                    }
                  }}
                >
                  <Send className="mr-1 h-3.5 w-3.5" />
                  {t("Gönder", "Send")}
                </Button>
              </div>
            </div>
          </div>
        )}
      </div>
    </Dialog>
  );
}
