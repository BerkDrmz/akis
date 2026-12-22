import { useCallback, useEffect, useState } from "react";
import { Cloud, Database, ExternalLink, KeyRound, Loader2, Lock, Plus, ShieldCheck, Trash2, Unlock } from "lucide-react";
import { Button } from "@/components/ui/button";
import { Dialog, field } from "@/components/ui/dialog";
import {
  engine,
  errorText,
  type DebridAccount,
  type DebridProvider,
  type DeviceAuthStart,
  type Login,
  type PortableInfo,
  type S3Profile,
} from "@/lib/engine";
import { t } from "@/lib/i18n";
import { cn } from "@/lib/utils";

type Tab = "debrid" | "logins" | "s3";

const PROVIDERS: { id: DebridProvider; name: string; supportsDevice: boolean }[] = [
  { id: "real_debrid", name: "Real-Debrid", supportsDevice: true },
  { id: "all_debrid", name: "AllDebrid", supportsDevice: true },
  { id: "premiumize", name: "Premiumize", supportsDevice: false },
  { id: "tor_box", name: "TorBox", supportsDevice: false },
  { id: "mega_debrid", name: "Mega-Debrid", supportsDevice: false },
];

/**
 * Hesaplar ve Site Girişleri (H02 Debrid hesapları + H03 yol kapsamlı girişler & taşınabilir kasa).
 */
export function AccountsDialog({ onClose }: { onClose: () => void }) {
  const [tab, setTab] = useState<Tab>("debrid");
  const [accounts, setAccounts] = useState<DebridAccount[]>([]);
  const [logins, setLogins] = useState<Login[]>([]);
  const [portable, setPortable] = useState<PortableInfo | null>(null);

  // Debrid form
  const [provider, setProvider] = useState<DebridProvider>("real_debrid");
  const [label, setLabel] = useState("");
  const [apiKey, setApiKey] = useState("");
  const [deviceAuth, setDeviceAuth] = useState<DeviceAuthStart | null>(null);
  const [magnetInput, setMagnetInput] = useState("");
  const [busy, setBusy] = useState(false);

  // Site login form (H03)
  const [siteUrl, setSiteUrl] = useState("");
  const [pathPrefix, setPathPrefix] = useState("");
  const [loginUser, setLoginUser] = useState("");
  const [loginPass, setLoginPass] = useState("");

  // Portable vault unlock (H03)
  const [vaultPass, setVaultPass] = useState("");
  const [vaultOpen, setVaultOpen] = useState(false);

  // S3 profili (#16)
  const [s3, setS3] = useState<S3Profile | null>(null);
  const [s3Form, setS3Form] = useState<S3Profile>({ endpoint: "", region: "", access_key: "", path_style: false });
  const [s3Secret, setS3Secret] = useState("");

  const [info, setInfo] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);

  const reload = useCallback(async () => {
    try {
      const [accs, logs, port, s3p] = await Promise.all([
        engine.debridAccounts(),
        engine.logins(),
        engine.portableInfo(),
        engine.s3Profile(),
      ]);
      setAccounts(accs);
      setLogins(logs);
      setPortable(port);
      setS3(s3p);
      if (s3p) setS3Form(s3p);
    } catch (e) {
      setError(errorText(e));
    }
  }, []);

  useEffect(() => {
    void reload();
  }, [reload]);

  // Kodla tarayıcıda oturum açma yoklaması (H02)
  useEffect(() => {
    if (!deviceAuth) return;
    const timer = setInterval(async () => {
      try {
        const acc = await engine.debridDevicePoll(deviceAuth);
        if (acc) {
          setDeviceAuth(null);
          setInfo(t(`${acc.label} hesabı bağlandı.`, `Connected ${acc.label} account.`));
          await reload();
        }
      } catch (e) {
        setError(errorText(e));
        setDeviceAuth(null);
      }
    }, Math.max(3, deviceAuth.interval) * 1000);
    return () => clearInterval(timer);
  }, [deviceAuth, reload]);

  const addDebridKey = async (e: React.FormEvent) => {
    e.preventDefault();
    if (!apiKey.trim()) return;
    setBusy(true);
    setError(null);
    setInfo(null);
    try {
      await engine.debridSave(provider, label.trim(), apiKey.trim());
      setApiKey("");
      setLabel("");
      setInfo(t("Debrid hesabı eklendi; anahtar anahtar deposunda saklandı.", "Debrid account saved; key stored in keyring."));
      await reload();
    } catch (err) {
      setError(errorText(err));
    } finally {
      setBusy(false);
    }
  };

  const startBrowserAuth = async () => {
    setBusy(true);
    setError(null);
    setInfo(null);
    try {
      const start = await engine.debridDeviceStart(provider);
      setDeviceAuth(start);
      // Yalnızca servisin doğrulanmış resmi HTTPS sayfası açılır (H02).
      await engine.debridOpenAuthUrl(start.provider, start.verification_url);
    } catch (err) {
      setError(errorText(err));
    } finally {
      setBusy(false);
    }
  };

  const sendMagnet = async (e: React.FormEvent) => {
    e.preventDefault();
    if (!magnetInput.trim()) return;
    setBusy(true);
    setError(null);
    setInfo(null);
    try {
      const badge = await engine.debridSendMagnet(magnetInput.trim());
      setMagnetInput("");
      setInfo(t(`Magnet ${badge} hesabına gönderildi.`, `Magnet sent to ${badge}.`));
    } catch (err) {
      setError(errorText(err));
    } finally {
      setBusy(false);
    }
  };

  const addSiteLogin = async (e: React.FormEvent) => {
    e.preventDefault();
    if (!siteUrl.trim() || !loginUser.trim() || !loginPass) return;
    setError(null);
    setInfo(null);
    try {
      await engine.saveLogin(siteUrl.trim(), loginUser.trim(), loginPass, pathPrefix.trim() || null);
      setSiteUrl("");
      setPathPrefix("");
      setLoginUser("");
      setLoginPass("");
      setInfo(t("Site girişi kaydedildi; parola gizli olarak saklandı.", "Site login saved; password stored securely."));
      await reload();
    } catch (err) {
      setError(errorText(err));
    }
  };

  // Silme anahtar deposunda başarısız olabilir: hata gösterilir, liste her durumda gerçeği yansıtır.
  const remove = async (run: () => Promise<unknown>, done: string) => {
    setError(null);
    setInfo(null);
    try {
      await run();
      setInfo(done);
    } catch (err) {
      setError(errorText(err));
    }
    await reload();
  };

  const unlockVault = async (e: React.FormEvent) => {
    e.preventDefault();
    if (!vaultPass) return;
    setError(null);
    try {
      await engine.portableVaultUnlock(vaultPass);
      setVaultPass("");
      setVaultOpen(true);
      setInfo(t("Taşınabilir şifreli kasa (kasa.enc) açıldı.", "Portable encrypted vault (kasa.enc) unlocked."));
    } catch (err) {
      setError(errorText(err));
    }
  };

  const activeProv = PROVIDERS.find((p) => p.id === provider)!;

  return (
    <Dialog title={t("Hesaplar ve site girişleri", "Accounts & site logins")} onClose={onClose} className="max-w-2xl">
      <div className="grid gap-3">
        <div role="tablist" className="flex gap-1 rounded-lg bg-muted p-1 text-xs">
          <button
            type="button"
            role="tab"
            aria-selected={tab === "debrid"}
            onClick={() => setTab("debrid")}
            className={cn(
              "flex-1 rounded-md px-3 py-1.5 font-medium transition-colors",
              tab === "debrid" ? "bg-background text-foreground shadow-sm" : "text-muted-foreground hover:text-foreground",
            )}
          >
            <Cloud className="mr-1.5 inline h-3.5 w-3.5" />
            {t("Debrid hesapları", "Debrid accounts")} ({accounts.length})
          </button>
          <button
            type="button"
            role="tab"
            aria-selected={tab === "logins"}
            onClick={() => setTab("logins")}
            className={cn(
              "flex-1 rounded-md px-3 py-1.5 font-medium transition-colors",
              tab === "logins" ? "bg-background text-foreground shadow-sm" : "text-muted-foreground hover:text-foreground",
            )}
          >
            <KeyRound className="mr-1.5 inline h-3.5 w-3.5" />
            {t("Site girişleri (HTTP/FTP)", "Site logins (HTTP/FTP)")} ({logins.length})
          </button>
          <button
            type="button"
            role="tab"
            aria-selected={tab === "s3"}
            onClick={() => setTab("s3")}
            className={cn(
              "flex-1 rounded-md px-3 py-1.5 font-medium transition-colors",
              tab === "s3" ? "bg-background text-foreground shadow-sm" : "text-muted-foreground hover:text-foreground",
            )}
          >
            <Database className="mr-1.5 inline h-3.5 w-3.5" />
            {t("S3 depolama", "S3 storage")}
          </button>
        </div>

        {error && <p className="rounded-md border border-destructive/40 bg-destructive/10 px-3 py-2 text-xs text-destructive">{error}</p>}
        {info && <p className="rounded-md border border-emerald-500/40 bg-emerald-500/10 px-3 py-2 text-xs text-emerald-700 dark:text-emerald-300">{info}</p>}

        {/* Taşınabilir kip şifreli kasa (H03) */}
        {portable?.dir && (
          <form onSubmit={unlockVault} className="flex flex-wrap items-center gap-2 rounded-md border border-border bg-muted/30 px-3 py-2 text-xs">
            {vaultOpen ? <Unlock className="h-4 w-4 text-emerald-600" /> : <Lock className="h-4 w-4 text-muted-foreground" />}
            <span className="flex-1 text-muted-foreground">
              {vaultOpen
                ? t("Taşınabilir şifreli kasa (kasa.enc, AES-256-GCM) etkin.", "Portable encrypted vault (kasa.enc, AES-256-GCM) active.")
                : t("Taşınabilir kipte sırları kasa.enc dosyasında şifreli saklamak için kasa parolası girin:", "Enter a vault passphrase to store secrets encrypted in kasa.enc:")}
            </span>
            {!vaultOpen && (
              <>
                <input
                  type="password"
                  value={vaultPass}
                  onChange={(e) => setVaultPass(e.target.value)}
                  placeholder={t("Kasa parolası", "Vault passphrase")}
                  className={cn(field, "h-7 w-40 px-2 text-xs")}
                />
                <Button size="sm" type="submit" disabled={!vaultPass}>
                  {t("Kasayı aç", "Unlock")}
                </Button>
              </>
            )}
          </form>
        )}

        {tab === "debrid" && (
          <div className="grid gap-3">
            <form onSubmit={addDebridKey} className="grid gap-2 rounded-lg border border-border/80 bg-muted/20 p-3">
              <div className="grid grid-cols-1 gap-2 sm:grid-cols-2">
                <select
                  value={provider}
                  onChange={(e) => {
                    setProvider(e.target.value as DebridProvider);
                    setDeviceAuth(null);
                  }}
                  aria-label={t("Debrid servisi", "Debrid provider")}
                  className={cn(field, "h-8 px-2 text-xs")}
                >
                  {PROVIDERS.map((p) => (
                    <option key={p.id} value={p.id}>
                      {p.name}
                    </option>
                  ))}
                </select>
                <input
                  type="text"
                  value={label}
                  onChange={(e) => setLabel(e.target.value)}
                  placeholder={t("Etiket (isteğe bağlı, ör. Kişisel)", "Label (optional, e.g. Personal)")}
                  className={cn(field, "h-8 px-2 text-xs")}
                />
              </div>
              <div className="flex flex-wrap items-center gap-2">
                <input
                  type="password"
                  value={apiKey}
                  onChange={(e) => setApiKey(e.target.value)}
                  placeholder={t("API anahtarı / jeton (gizli saklanır)", "API key / token (stored securely)")}
                  className={cn(field, "h-8 min-w-[200px] flex-1 px-2 text-xs")}
                  autoComplete="off"
                />
                <Button size="sm" type="submit" disabled={busy || !apiKey.trim()}>
                  <Plus className="h-3.5 w-3.5" />
                  {t("API anahtarıyla ekle", "Add API key")}
                </Button>
                {activeProv.supportsDevice && (
                  <Button size="sm" type="button" variant="secondary" disabled={busy} onClick={() => void startBrowserAuth()}>
                    <ExternalLink className="h-3.5 w-3.5" />
                    {t("Tarayıcıda oturum aç", "Sign in in browser")}
                  </Button>
                )}
              </div>

              {deviceAuth && (
                <div className="mt-1 flex items-center justify-between gap-2 rounded-md border border-primary/40 bg-primary/5 px-3 py-2 text-xs">
                  <div className="space-y-0.5">
                    <div className="font-medium">
                      {t("Tarayıcıda şu kodu onaylayın:", "Confirm this code in your browser:")}{" "}
                      <span className="rounded bg-background px-2 py-0.5 font-mono text-sm font-bold tracking-wider">
                        {deviceAuth.user_code}
                      </span>
                    </div>
                    <div className="text-muted-foreground">{deviceAuth.verification_url}</div>
                  </div>
                  <Loader2 className="h-4 w-4 animate-spin text-primary" />
                </div>
              )}
            </form>

            {/* Kayıtlı Debrid hesapları */}
            {accounts.length === 0 ? (
              <p className="py-4 text-center text-xs text-muted-foreground">
                {t("Henüz Debrid hesabı eklenmedi.", "No Debrid accounts added yet.")}
              </p>
            ) : (
              <div className="divide-y divide-border/60 rounded-lg border border-border">
                {accounts.map((acc) => (
                  <div key={acc.id} className="flex items-center gap-3 px-3 py-2 text-xs">
                    <input
                      type="checkbox"
                      checked={acc.enabled}
                      onChange={async (e) => setAccounts(await engine.debridSetEnabled(acc.id, e.target.checked))}
                      aria-label={acc.label}
                    />
                    <div className="min-w-0 flex-1">
                      <div className="font-medium">{acc.label}</div>
                      <div className="text-[11px] text-muted-foreground">
                        {PROVIDERS.find((p) => p.id === acc.provider)?.name ?? acc.provider} · ••••••••••••
                      </div>
                    </div>
                    <Button
                      size="sm"
                      variant="ghost"
                      onClick={() => void remove(() => engine.debridDelete(acc.id), t("Debrid hesabı silindi.", "Debrid account deleted."))}
                      aria-label={t("Hesabı sil", "Delete account")}
                    >
                      <Trash2 className="h-3.5 w-3.5 text-destructive" />
                    </Button>
                  </div>
                ))}
              </div>
            )}

            {/* Torrentleri Debrid üzerinden indirme (H02) */}
            {accounts.some((a) => a.enabled) && (
              <form onSubmit={sendMagnet} className="flex items-center gap-2 border-t border-border pt-2.5 text-xs">
                <input
                  type="text"
                  value={magnetInput}
                  onChange={(e) => setMagnetInput(e.target.value)}
                  placeholder={t("magnet:? bağlantısını etkin Debrid hesabına gönder…", "Send magnet:? link to active Debrid account…")}
                  className={cn(field, "h-8 flex-1 px-2 text-xs")}
                />
                <Button size="sm" variant="secondary" type="submit" disabled={busy || !magnetInput.trim()}>
                  {t("Debrid'e gönder", "Send to Debrid")}
                </Button>
              </form>
            )}
          </div>
        )}

        {tab === "logins" && (
          <div className="grid gap-3">
            <form onSubmit={addSiteLogin} className="grid gap-2 rounded-lg border border-border/80 bg-muted/20 p-3 text-xs">
              <div className="grid grid-cols-1 gap-2 sm:grid-cols-2">
                <input
                  type="text"
                  value={siteUrl}
                  onChange={(e) => setSiteUrl(e.target.value)}
                  placeholder={t("Site adresi (https://… veya ftp://…)", "Site URL (https://… or ftp://…)")}
                  className={cn(field, "h-8 px-2 text-xs")}
                />
                <input
                  type="text"
                  value={pathPrefix}
                  onChange={(e) => setPathPrefix(e.target.value)}
                  placeholder={t("Yol kapsamı (isteğe bağlı, ör. /ozel)", "Path scope (optional, e.g. /private)")}
                  className={cn(field, "h-8 px-2 text-xs")}
                />
                <input
                  type="text"
                  value={loginUser}
                  onChange={(e) => setLoginUser(e.target.value)}
                  placeholder={t("Kullanıcı adı", "Username")}
                  className={cn(field, "h-8 px-2 text-xs")}
                />
                <input
                  type="password"
                  value={loginPass}
                  onChange={(e) => setLoginPass(e.target.value)}
                  placeholder={t("Parola (gizli saklanır)", "Password (stored securely)")}
                  className={cn(field, "h-8 px-2 text-xs")}
                  autoComplete="new-password"
                />
              </div>
              <div className="flex items-center justify-between gap-2">
                <span className="inline-flex items-center gap-1 text-[11px] text-muted-foreground">
                  <ShieldCheck className="h-3.5 w-3.5" />
                  {t("Parolalar arayüzde gizlenir ve dışa aktarıma girmez.", "Passwords stay masked and are never exported.")}
                </span>
                <Button size="sm" type="submit" disabled={!siteUrl.trim() || !loginUser.trim() || !loginPass}>
                  <Plus className="h-3.5 w-3.5" />
                  {t("Giriş ekle", "Add login")}
                </Button>
              </div>
            </form>

            {logins.length === 0 ? (
              <p className="py-4 text-center text-xs text-muted-foreground">
                {t("Kayıtlı site girişi yok.", "No saved site logins.")}
              </p>
            ) : (
              <div className="divide-y divide-border/60 rounded-lg border border-border">
                {logins.map((l) => (
                  <div key={`${l.origin}${l.path_prefix ?? ""}`} className="flex items-center gap-3 px-3 py-2 text-xs">
                    <div className="min-w-0 flex-1">
                      <div className="truncate font-mono font-medium">
                        {l.origin}
                        {l.path_prefix ? <span className="text-primary">{l.path_prefix}</span> : ""}
                      </div>
                      <div className="text-[11px] text-muted-foreground">
                        {l.user} · ••••••••
                      </div>
                    </div>
                    <Button
                      size="sm"
                      variant="ghost"
                      onClick={() => void remove(() => engine.forgetLogin(l.origin, l.path_prefix ?? null), t("Site girişi silindi.", "Site login deleted."))}
                      aria-label={t("Girişi unut", "Forget login")}
                    >
                      <Trash2 className="h-3.5 w-3.5 text-destructive" />
                    </Button>
                  </div>
                ))}
              </div>
            )}
          </div>
        )}
        {tab === "s3" && (
          <form
            onSubmit={async (e) => {
              e.preventDefault();
              setError(null);
              setInfo(null);
              try {
                const saved = await engine.setS3Profile(s3Form, s3Secret.trim() || null);
                setS3(saved);
                setS3Form(saved);
                setS3Secret("");
                setInfo(t("S3 profili kaydedildi. s3://kova/anahtar bağlantıları artık eklenebilir.", "S3 profile saved. s3://bucket/key links can now be added."));
              } catch (err) {
                setError(errorText(err));
              }
            }}
            className="grid gap-2 rounded-lg border border-border/80 bg-muted/20 p-3 text-xs"
          >
            <p className="text-[11px] text-muted-foreground">
              {t(
                "AWS S3, Cloudflare R2, MinIO, Backblaze B2 gibi S3 uyumlu depolardan s3://kova/anahtar bağlantısıyla indirmek için. Her indirmede kısa ömürlü imzalı adres üretilir; WebDAV için davs:// bağlantısı yeterli.",
                "For downloading from S3-compatible storage (AWS S3, Cloudflare R2, MinIO, Backblaze B2) with s3://bucket/key links. A short-lived signed URL is made for each download; for WebDAV a davs:// link is enough.",
              )}
            </p>
            <div className="grid grid-cols-1 gap-2 sm:grid-cols-2">
              <input
                type="url"
                value={s3Form.endpoint}
                onChange={(e) => setS3Form({ ...s3Form, endpoint: e.target.value })}
                placeholder={t("Uç nokta (https://s3.eu-central-1.amazonaws.com)", "Endpoint (https://s3.eu-central-1.amazonaws.com)")}
                aria-label={t("Uç nokta", "Endpoint")}
                className={cn(field, "h-8 px-2 text-xs")}
              />
              <input
                type="text"
                value={s3Form.region}
                onChange={(e) => setS3Form({ ...s3Form, region: e.target.value })}
                placeholder={t("Bölge (ör. eu-central-1; R2 için auto)", "Region (e.g. eu-central-1; auto for R2)")}
                aria-label={t("Bölge", "Region")}
                className={cn(field, "h-8 px-2 text-xs")}
              />
              <input
                type="text"
                value={s3Form.access_key}
                onChange={(e) => setS3Form({ ...s3Form, access_key: e.target.value })}
                placeholder={t("Erişim anahtarı", "Access key")}
                aria-label={t("Erişim anahtarı", "Access key")}
                className={cn(field, "h-8 px-2 font-mono text-xs")}
                autoComplete="off"
                spellCheck={false}
              />
              <input
                type="password"
                value={s3Secret}
                onChange={(e) => setS3Secret(e.target.value)}
                placeholder={s3 ? t("Gizli anahtar (değiştirmek için)", "Secret key (to change)") : t("Gizli anahtar", "Secret key")}
                aria-label={t("Gizli anahtar", "Secret key")}
                className={cn(field, "h-8 px-2 text-xs")}
                autoComplete="new-password"
              />
            </div>
            <label className="inline-flex items-center gap-2 text-[11px]">
              <input
                type="checkbox"
                checked={s3Form.path_style}
                onChange={(e) => setS3Form({ ...s3Form, path_style: e.target.checked })}
              />
              {t("Yol biçimi (uç/kova/anahtar; MinIO ve R2'de genelde açık)", "Path style (endpoint/bucket/key; usually on for MinIO and R2)")}
            </label>
            <div className="flex items-center justify-between gap-2">
              <span className="inline-flex items-center gap-1 text-[11px] text-muted-foreground">
                <ShieldCheck className="h-3.5 w-3.5" />
                {t("Gizli anahtar sistemin anahtar deposunda saklanır, geri gösterilmez.", "The secret key is kept in the system keychain and never shown again.")}
              </span>
              <div className="flex gap-2">
                {s3 && (
                  <Button
                    size="sm"
                    variant="ghost"
                    type="button"
                    onClick={async () => {
                      setError(null);
                      setInfo(null);
                      try {
                        await engine.clearS3Profile();
                        setS3(null);
                        setS3Form({ endpoint: "", region: "", access_key: "", path_style: false });
                        setInfo(t("S3 profili silindi.", "S3 profile removed."));
                      } catch (err) {
                        setError(errorText(err));
                      }
                    }}
                  >
                    <Trash2 className="h-3.5 w-3.5 text-destructive" />
                    {t("Sil", "Remove")}
                  </Button>
                )}
                <Button
                  size="sm"
                  type="submit"
                  disabled={!s3Form.endpoint.trim() || !s3Form.region.trim() || !s3Form.access_key.trim() || (!s3 && !s3Secret.trim())}
                >
                  {t("Kaydet", "Save")}
                </Button>
              </div>
            </div>
          </form>
        )}
      </div>
    </Dialog>
  );
}
