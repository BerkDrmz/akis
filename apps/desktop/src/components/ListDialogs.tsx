import { useEffect, useId, useState } from "react";
import { motion } from "motion/react";
import { Copy, FileCheck2, Power, Replace, Trash2, Undo2 } from "lucide-react";
import { Button } from "@/components/ui/button";
import { cn } from "@/lib/utils";
import { Dialog } from "@/components/ui/dialog";
import { engine, type AfterPending, type ConfirmDelete, type DoubleClick, type LoginItem, type DuplicatePolicy, type Login, type PortableInfo, type Preferences, type Record, type UaMode } from "@/lib/engine";

type BoolPref = "close_to_tray" | "minimize_to_tray" | "hide_dock" | "notify_done" | "notify_failed" | "notify_queue" | "file_info" | "watch_clipboard" | "check_updates" | "mark_origin" | "server_time";
import { displayName } from "@/lib/view";
import { ShortcutField } from "@/components/ShortcutField";
import { SettingsTransfer } from "@/components/SettingsTransfer";
import { UpdateSection } from "@/components/UpdateControls";
import { CrashSection } from "@/components/CrashReports";
import { RenderSection } from "@/components/RenderSettings";
import { openSetup } from "@/lib/setup";
import { AppearanceSection } from "@/components/AppearanceSection";

const CHOICES: { policy: Exclude<DuplicatePolicy, "ask">; icon: React.ReactNode; title: (done: boolean) => string; text: (done: boolean) => string }[] = [
  {
    policy: "reuse",
    icon: <FileCheck2 aria-hidden />,
    title: (done) => (done ? "Var olanı aç" : "Yarım kalanı sürdür"),
    text: (done) => (done ? "Yeniden indirmez; bitmiş dosyayı açar." : "Yeni kayıt açmaz; var olan indirme kaldığı yerden sürer."),
  },
  { policy: "number", icon: <Copy aria-hidden />, title: () => "Yeni kopya indir", text: () => "Dosya numaralı adla kaydedilir, ör. dosya (1).zip." },
  {
    policy: "replace",
    icon: <Replace aria-hidden />,
    title: () => "Eskisinin yerine indir",
    text: (done) => (done ? "Eski dosya çöpe gider (oradan geri alınabilir), aynı adla yeniden iner." : "Yarım kalan silinir, baştan iner."),
  },
];

/** Aynı bağlantı yeniden eklenince (A13). */
export function DuplicateDialog({ existing, onChoose, onClose }: { existing: Record; onChoose: (p: DuplicatePolicy, remember: boolean) => void; onClose: () => void }) {
  const [remember, setRemember] = useState(false);
  const done = existing.status === "done";
  const rememberId = useId();
  return (
    <Dialog title="Bu bağlantı listede zaten var" onClose={onClose} className="max-w-md">
      <p className="mb-3 truncate text-sm text-muted-foreground" title={existing.url}>{displayName(existing)}</p>
      <div className="grid gap-2">
        {CHOICES.map((c, i) => (
          <button
            key={c.policy}
            type="button"
            autoFocus={i === 0}
            onClick={() => onChoose(c.policy, remember)}
            className="flex items-start gap-3 rounded-lg border border-border px-3 py-2.5 text-left hover:bg-accent focus-visible:ring-2 focus-visible:ring-ring focus-visible:outline-none [&_svg]:mt-0.5 [&_svg]:size-4 [&_svg]:shrink-0"
          >
            {c.icon}
            <span>
              <span className="block text-sm font-medium">{c.title(done)}</span>
              <span className="block text-xs text-muted-foreground">{c.text(done)}</span>
            </span>
          </button>
        ))}
      </div>
      <label htmlFor={rememberId} className="mt-3 flex items-center gap-2 text-xs">
        <input id={rememberId} type="checkbox" checked={remember} onChange={(e) => setRemember(e.target.checked)} />
        Bir daha sorma, hep böyle yap (Bağlantılar penceresinden değişir)
      </label>
    </Dialog>
  );
}

/** Silme onayı (P02). Enter siler, Esc vazgeçer; silinen yine 10 sn geri alınabilir. */
export function DeleteDialog({ names, withFile, onConfirm, onClose }: { names: string[]; withFile: boolean; onConfirm: (remember: boolean) => void; onClose: () => void }) {
  const [remember, setRemember] = useState(false);
  const rememberId = useId();
  const n = names.length;
  const title = withFile ? (n === 1 ? "Dosya çöpe atılsın mı?" : `${n} dosya çöpe atılsın mı?`) : n === 1 ? "Listeden kaldırılsın mı?" : `${n} indirme listeden kaldırılsın mı?`;
  return (
    <Dialog title={title} onClose={onClose} className="max-w-sm">
      <ul className="mb-3 max-h-28 overflow-y-auto text-sm text-muted-foreground">
        {names.slice(0, 5).map((name, i) => (
          <li key={i} className="truncate" title={name}>{name}</li>
        ))}
        {n > 5 && <li>ve {n - 5} tane daha</li>}
      </ul>
      <p className="mb-4 text-xs text-muted-foreground">
        {withFile ? "İndirme listeden kalkar, dosya sistem çöpüne gider. " : "Dosya diskte kalır. "}10 saniye içinde geri alabilirsiniz.
      </p>
      <label htmlFor={rememberId} className="mb-4 flex items-center gap-2 text-xs">
        <input id={rememberId} type="checkbox" checked={remember} onChange={(e) => setRemember(e.target.checked)} />
        Bir daha sorma (Genel penceresinden değişir)
      </label>
      <div className="flex justify-end gap-2">
        <Button variant="ghost" onClick={onClose}>Vazgeç</Button>
        <Button autoFocus variant={withFile ? "destructive" : "default"} onClick={() => onConfirm(remember)}>
          <Trash2 aria-hidden />
          {withFile ? "Çöpe at" : "Kaldır"}
        </Button>
      </div>
    </Dialog>
  );
}

/** Silmeden sonra kısa süre görünen "Geri al" (yeni özellik 4). */
export function UndoToast({ text, onUndo, onClose }: { text: string; onUndo: () => void; onClose: () => void }) {
  return (
    <motion.div
      role="status"
      initial={{ y: 16, opacity: 0 }}
      animate={{ y: 0, opacity: 1 }}
      exit={{ y: 16, opacity: 0 }}
      transition={{ duration: 0.18 }}
      className="fixed bottom-10 left-1/2 z-40 flex -translate-x-1/2 items-center gap-3 rounded-lg border border-border bg-background px-4 py-2 text-sm shadow-xl"
    >
      <span>{text}</span>
      <Button size="sm" variant="secondary" onClick={onUndo}><Undo2 aria-hidden /> Geri al</Button>
      <Button size="sm" variant="ghost" onClick={onClose} aria-label="Kapat">✕</Button>
    </motion.div>
  );
}

const AFTER_TEXT: { [kind: string]: string } = {
  quit: "Akış kapatılacak",
  sleep: "Bilgisayar uyutulacak",
  hibernate: "Bilgisayar hazırda bekletilecek",
  shutdown: "Bilgisayar kapatılacak",
};

/** Kuyruk bitince geri sayım (E05): vazgeç ya da hemen yap. */
export function AfterQueueDialog({ pending }: { pending: AfterPending }) {
  const [left, setLeft] = useState(() => Math.max(0, Math.ceil((pending.deadline_ms - Date.now()) / 1000)));
  useEffect(() => {
    const t = setInterval(() => setLeft(Math.max(0, Math.ceil((pending.deadline_ms - Date.now()) / 1000))), 250);
    return () => clearInterval(t);
  }, [pending.deadline_ms]);
  const what = AFTER_TEXT[pending.action.kind] ?? "İş yapılacak";
  return (
    <Dialog title={`"${pending.queue}" kuyruğu bitti`} onClose={() => engine.cancelAfterQueue()} className="max-w-sm">
      <div className="flex items-center gap-3">
        <Power className="size-8 shrink-0 text-muted-foreground" aria-hidden />
        <p className="text-sm" role="timer" aria-live="polite">
          {what}: <span className="font-semibold tabular-nums">{left} sn</span> sonra.
        </p>
      </div>
      <div className="mt-5 flex gap-2">
        <Button variant="ghost" className="ml-auto" autoFocus onClick={() => engine.cancelAfterQueue()}>Vazgeç</Button>
        <Button variant="secondary" onClick={() => engine.runAfterQueueNow()}>Şimdi yap</Button>
      </div>
    </Dialog>
  );
}

/** Genel ayarlar: menü çubuğunda sürme ve bildirimler (P01). */
export function GeneralDialog({ onClose }: { onClose: () => void }) {
  const [prefs, setPrefs] = useState<Preferences | null>(null);
  const [permission, setPermission] = useState<string | null>(null);
  const [logins, setLogins] = useState<Login[]>([]);
  const [browserUa, setBrowserUa] = useState("");
  const [cleared, setCleared] = useState(false);
  const [login, setLogin] = useState<LoginItem | null>(null);
  const [loginError, setLoginError] = useState<string | null>(null);
  const [portable, setPortable] = useState<PortableInfo | null>(null);
  // "İndirme tamamlandı" penceresi (C05); ayar masaüstü tarafında.
  const [doneWindow, setDoneWindow] = useState<boolean | null>(null);
  const doneId = useId();
  const ids = { login: useId(), tray: useId(), mini: useId(), dock: useId(), hotkey: useId(), done: useId(), failed: useId(), queue: useId(), info: useId(), clip: useId(), ua: useId(), uaValue: useId(), dbl: useId(), del: useId(), upd: useId(), origin: useId(), mtime: useId() };
  useEffect(() => {
    engine.getPreferences().then(setPrefs);
    engine.notificationPermission().then(setPermission);
    engine.logins().then(setLogins);
    engine.browserUserAgent().then(setBrowserUa);
    engine.portableInfo().then(setPortable).catch(() => {});
    engine.doneEnabled().then(setDoneWindow).catch(() => {});
    // Kullanıcı öğeyi Sistem Ayarları'nda değiştirip dönerse yeniden oku.
    const refresh = () => engine.loginItem().then(setLogin).catch(() => {});
    refresh();
    window.addEventListener("focus", refresh);
    return () => window.removeEventListener("focus", refresh);
  }, []);
  const setLoginItem = async (on: boolean) => {
    setLoginError(null);
    try {
      setLogin(await engine.setLoginItem(on));
    } catch (e) {
      setLoginError(String(e));
      engine.loginItem().then(setLogin).catch(() => {});
    }
  };
  const mac = navigator.platform.includes("Mac");
  const [hotkeyLost, setHotkeyLost] = useState(false);
  useEffect(() => {
    if (prefs?.toggle_shortcut) engine.toggleShortcutActive().then((on) => setHotkeyLost(!on));
    else setHotkeyLost(false);
  }, [prefs?.toggle_shortcut]);
  const save = async (p: Preferences) => {
    setPrefs(p);
    await engine.setPreferences(p);
  };
  const toggle = async (k: BoolPref, v: boolean) => prefs && save({ ...prefs, [k]: v });
  const row = (id: string, k: BoolPref, label: string, hint?: string) =>
    prefs && (
      <label htmlFor={id} className="flex items-start gap-2 text-sm">
        <input id={id} type="checkbox" className="mt-1" checked={prefs[k]} onChange={(e) => toggle(k, e.target.checked)} />
        <span>
          {label}
          {hint && <span className="block text-xs text-muted-foreground">{hint}</span>}
        </span>
      </label>
    );
  return (
    <Dialog title="Genel" onClose={onClose} className="max-w-md">
      <div className="grid gap-3">
        {portable?.dir && (
          <div role="status" className="grid gap-0.5 rounded-md border border-border px-3 py-2 text-xs">
            <span className="text-sm font-medium">Taşınabilir kip</span>
            <span className="text-muted-foreground">
              Veriler ve indirmeler programın yanındaki <span className="font-mono text-foreground" title={portable.dir}>akis-data</span> klasöründe. Site parolaları bu bilgisayara kaydedilmez; Akış kapanana kadar hatırlanır.
            </span>
          </div>
        )}
        {portable?.translocated && !portable.dir && (
          <p role="status" className="rounded-md border border-border px-3 py-2 text-xs text-muted-foreground">
            macOS Akış'ı geçici bir yoldan çalıştırıyor; yanındaki <span className="font-mono">akis-data</span> klasörü görülemez. Taşınabilir kip için Akış'ı Finder'da başka bir klasöre taşıyıp oradan açın.
          </p>
        )}
        <AppearanceSection />
        <h3 className="mt-2 text-xs font-semibold tracking-wide text-muted-foreground uppercase">Başlangıç ve pencere</h3>
        {login && prefs && (
          <div className="grid gap-2">
            <label htmlFor={ids.login} className="flex items-start gap-2 text-sm">
              <input
                id={ids.login}
                type="checkbox"
                className="mt-1"
                disabled={login.state === "unavailable"}
                checked={login.state === "on" || login.state === "needs_approval"}
                onChange={(e) => setLoginItem(e.target.checked)}
              />
              <span>
                Oturum açılınca başlat
                <span className="block text-xs text-muted-foreground">
                  {login.state === "unavailable"
                    ? login.reason
                    : prefs.close_to_tray
                      ? `Pencere açılmaz; Akış ${mac ? "menü çubuğunda" : "bildirim alanında"} bekler, kuyruklar ve zamanlayıcı çalışır.`
                      : `Pencere ${mac ? "Dock'ta" : "görev çubuğunda"} simge durumunda açılır; kuyruklar ve zamanlayıcı çalışır.`}
                </span>
              </span>
            </label>
            {login.state === "needs_approval" && (
              <div role="status" className="flex items-center gap-2 rounded-md border border-border px-3 py-2 text-xs">
                <span className="flex-1">macOS, Akış'ın oturum açılışında başlamasına henüz izin vermedi. Sistem Ayarları'nda Akış'ı açın.</span>
                <Button size="sm" variant="secondary" onClick={() => engine.openLoginItemsSettings()}>Sistem Ayarları</Button>
              </div>
            )}
            {loginError && <p role="alert" className="text-xs text-destructive">{loginError}</p>}
          </div>
        )}
        {row(ids.tray, "close_to_tray", "Pencere kapatılınca menü çubuğunda sürsün", "İndirmeler, kuyruklar ve zamanlayıcı çalışmaya devam eder. Çıkmak için menü çubuğundaki simgeden \"Akış'tan çık\" ya da ⌘Q.")}
        {row(
          ids.mini,
          "minimize_to_tray",
          mac ? "Simge durumuna küçültünce menü çubuğuna gizle" : "Simge durumuna küçültünce bildirim alanına gizle",
          mac
            ? "Sarı düğme ve ⌘M pencereyi Dock yerine menü çubuğuna gönderir. Geri getirmek için menü çubuğundaki simgeyi ya da kısayolu kullanın."
            : "Pencere görev çubuğunda kalmaz. Geri getirmek için bildirim alanındaki simgeyi ya da kısayolu kullanın.",
        )}
        {mac && prefs && (
          <label htmlFor={ids.dock} className={cn("flex items-start gap-2 text-sm", !(prefs.close_to_tray || prefs.minimize_to_tray) && "opacity-50")}>
            <input
              id={ids.dock}
              type="checkbox"
              className="mt-1"
              disabled={!(prefs.close_to_tray || prefs.minimize_to_tray)}
              checked={prefs.hide_dock}
              onChange={(e) => toggle("hide_dock", e.target.checked)}
            />
            <span>
              Pencere gizliyken Dock simgesini gizle
              <span className="block text-xs text-muted-foreground">
                Akış yalnızca menü çubuğunda görünür ve ⌘Tab listesinden çıkar. Pencere açılınca simge geri gelir.
              </span>
            </span>
          </label>
        )}
        {prefs && (
          <div className="grid gap-1.5">
            <label htmlFor={ids.hotkey} className="text-sm">Pencereyi göster / gizle kısayolu</label>
            <ShortcutField
              id={ids.hotkey}
              value={prefs.toggle_shortcut}
              onChange={async (v) => setPrefs(await engine.setToggleShortcut(v))}
            />
            <p className="text-xs text-muted-foreground">Her uygulamadan çalışır: Akış öndeyse gizler, değilse öne getirir.</p>
            {hotkeyLost && (
              <p role="status" className="text-xs text-amber-600 dark:text-amber-400">Bu kısayol şu an etkin değil; başka bir uygulama almış olabilir. Başka bir bileşim seçin.</p>
            )}
          </div>
        )}
        <h3 className="mt-2 text-xs font-semibold tracking-wide text-muted-foreground uppercase">Bildirimler</h3>
        <p className="-mt-1 text-xs text-muted-foreground">Akış penceresi öndeyken bildirim gösterilmez.</p>
        {permission === "unsigned" && (
          <p role="status" className="rounded-md border border-border px-3 py-2 text-xs">
            Bu Akış derlemesi bir geliştirici sertifikasıyla imzalı olmadığı için macOS bildirim göstermesine izin vermiyor. Sertifikayla imzalı sürümde bildirimler kendiliğinden çalışır.
          </p>
        )}
        {(permission === "denied" || permission === "unknown") && (
          <div role="status" className="flex items-center gap-2 rounded-md border border-border px-3 py-2 text-xs">
            <span className="flex-1">
              {permission === "denied" ? "macOS, Akış'ın bildirim göstermesine izin vermiyor." : "Bildirim izni henüz verilmedi."}
            </span>
            <Button size="sm" variant="secondary" onClick={() => engine.openNotificationSettings()}>Sistem Ayarları</Button>
          </div>
        )}
        {doneWindow !== null && (
          <label htmlFor={doneId} className="flex items-start gap-2 text-sm">
            <input
              id={doneId}
              type="checkbox"
              className="mt-1"
              checked={doneWindow}
              onChange={(e) => {
                const on = e.target.checked;
                setDoneWindow(on);
                engine.setDoneEnabled(on).catch(() => setDoneWindow(!on));
              }}
            />
            <span>
              İndirme bitince pencere göster
              <span className="block text-xs text-muted-foreground">Ekranın sağ altında açılır: Aç, Birlikte aç, Klasörde göster ve dosyayı sürükleme kutusu. Birlikte eklenenler tek özette gelir. Pencere gösterilince "İndirme bitti" bildirimi gitmez.</span>
            </span>
          </label>
        )}
        {row(ids.done, "notify_done", "İndirme bitince")}
        {row(ids.failed, "notify_failed", "İndirme başarısız olunca")}
        {row(ids.queue, "notify_queue", "Kuyruk bitince")}

        <h3 className="mt-2 text-xs font-semibold tracking-wide text-muted-foreground uppercase">Liste</h3>
        {prefs && (
          <div className="grid gap-1.5">
            <label htmlFor={ids.dbl} className="text-sm">Listede çift tıklayınca</label>
            <select
              id={ids.dbl}
              className="h-8 rounded-md border border-border bg-transparent px-2 text-xs outline-none focus-visible:ring-2 focus-visible:ring-ring"
              value={prefs.double_click}
              onChange={(e) => save({ ...prefs, double_click: e.target.value as DoubleClick })}
            >
              <option value="open">Bitmiş dosyayı aç</option>
              <option value="folder">Klasöründe göster</option>
              <option value="properties">Özellikleri aç</option>
            </select>
            <p className="text-xs text-muted-foreground">Enter dosyayı açar, {navigator.platform.includes("Mac") ? "⌥" : "Alt+"}Enter özellikleri, F2 yeniden adlandırır. Bitmemiş indirmede çift tıklama sürdürür ya da özellikleri açar.</p>
          </div>
        )}

        {prefs && (
          <div className="grid gap-1.5">
            <label htmlFor={ids.del} className="text-sm">Silmeden önce sor</label>
            <select
              id={ids.del}
              className="h-8 rounded-md border border-border bg-transparent px-2 text-xs outline-none focus-visible:ring-2 focus-visible:ring-ring"
              value={prefs.confirm_delete}
              onChange={(e) => save({ ...prefs, confirm_delete: e.target.value as ConfirmDelete })}
            >
              <option value="files">Dosyalar çöpe atılırken</option>
              <option value="always">Her zaman</option>
              <option value="never">Hiçbir zaman</option>
            </select>
            <p className="text-xs text-muted-foreground">Sorulmasa da silinen 10 saniye içinde geri alınabilir.</p>
          </div>
        )}

        <h3 className="mt-2 text-xs font-semibold tracking-wide text-muted-foreground uppercase">Ekleme</h3>
        {row(ids.info, "file_info", "Eklerken dosya bilgisi penceresini göster", "Ad, boyut, kategori ve klasör seçilir. Kapalıysa indirme doğrudan başlar ya da kuyruğa girer.")}
        {row(ids.clip, "watch_clipboard", "Panoyu izle", "Panoya bir dosya bağlantısı kopyalayınca eklemeyi önerir. Açık olduğu sürece pano saniyede bir okunur; hiçbir yere gönderilmez.")}
        {prefs && (
          <div className="grid gap-1.5">
            <label htmlFor={ids.ua} className="text-sm">Sitelere kendini nasıl tanıtsın</label>
            <select
              id={ids.ua}
              className="h-8 rounded-md border border-border bg-transparent px-2 text-xs outline-none focus-visible:ring-2 focus-visible:ring-ring"
              value={prefs.user_agent.mode}
              onChange={(e) => {
                const mode = e.target.value as UaMode["mode"];
                save({ ...prefs, user_agent: mode === "custom" ? { mode, value: "" } : ({ mode } as UaMode) });
              }}
            >
              <option value="browser">Varsayılan tarayıcı gibi</option>
              <option value="akis">Akış olarak</option>
              <option value="custom">Kendi yazdığım</option>
            </select>
            {prefs.user_agent.mode === "custom" ? (
              <>
                <label htmlFor={ids.uaValue} className="sr-only">User-Agent</label>
                <input
                  id={ids.uaValue}
                  spellCheck={false}
                  className="h-8 rounded-md border border-border bg-transparent px-2 font-mono text-11 outline-none focus-visible:ring-2 focus-visible:ring-ring"
                  placeholder="Mozilla/5.0 …"
                  value={prefs.user_agent.value}
                  onChange={(e) => setPrefs({ ...prefs, user_agent: { mode: "custom", value: e.target.value } })}
                  onBlur={() => save(prefs)}
                />
              </>
            ) : (
              <p className="truncate font-mono text-11 text-muted-foreground" title={prefs.user_agent.mode === "browser" ? browserUa : undefined}>
                {prefs.user_agent.mode === "browser" ? browserUa : "Akis/<sürüm>"}
              </p>
            )}
            <p className="text-xs text-muted-foreground">Site kuralındaki ya da indirmenin kendi User-Agent'ı her zaman önce gelir.</p>
          </div>
        )}
        {logins.length > 0 && (
          <div className="grid gap-1">
            <p className="text-sm">Kayıtlı site girişleri</p>
            <ul className="grid gap-1">
              {logins.map((l) => (
                <li key={l.origin} className="flex items-center gap-2 rounded-md border border-border px-2.5 py-1.5 text-xs">
                  <span className="min-w-0 flex-1 truncate">{l.user} · {l.origin.replace(/^https:\/\//, "")}</span>
                  <Button size="sm" variant="ghost" className="h-6 px-2 text-destructive" onClick={() => engine.forgetLogin(l.origin).then(() => setLogins((x) => x.filter((y) => y.origin !== l.origin)))}>Unut</Button>
                </li>
              ))}
            </ul>
            <p className="text-xs text-muted-foreground">{portable?.dir ? "Taşınabilir kip: parolalar kaydedilmez, Akış kapanınca unutulur." : mac ? "Parolalar Anahtar Zinciri'nde durur." : "Parolalar sistemin parola deposunda durur."}</p>
          </div>
        )}
        <div className="flex items-center gap-2 text-xs text-muted-foreground">
          <span className="flex-1">Son eklenen adresler ve klasörler listesi</span>
          <Button size="sm" variant="secondary" disabled={cleared} onClick={() => engine.clearRecent().then(() => setCleared(true))}>{cleared ? "Temizlendi" : "Temizle"}</Button>
        </div>
        <div className="flex items-center gap-2 text-xs text-muted-foreground">
          <span className="flex-1">İlk açılış penceresi: dil, video araçları, tarayıcılar</span>
          <Button size="sm" variant="secondary" onClick={() => (onClose(), openSetup())}>Aç</Button>
        </div>
        <RenderSection />
        <h3 className="mt-2 text-xs font-semibold tracking-wide text-muted-foreground uppercase">İnen dosyalar</h3>
        {row(
          ids.origin,
          "mark_origin",
          "İnternetten geldiğini işaretle",
          mac
            ? "macOS ilk açılışta sorar ve Finder'da \"Nereden\" satırı görünür. Kapatırsan bu koruma olmaz."
            : "Sistem dosyayı açmadan önce denetler. Kapatırsan bu koruma olmaz.",
        )}
        {row(ids.mtime, "server_time", "Dosya tarihi sunucunun tarihi olsun", "Kapalıysa dosyanın tarihi indirildiği an olur.")}
        <h3 className="mt-2 text-xs font-semibold tracking-wide text-muted-foreground uppercase">Güncellemeler</h3>
        {row(ids.upd, "check_updates", "Güncellemeleri denetle", "Açılışta ve çalışırken günde bir kez. İmzası doğrulanmayan sürüm kurulmaz.")}
        <UpdateSection />
        <CrashSection />
        <SettingsTransfer />
      </div>
    </Dialog>
  );
}
