import { useEffect, useId, useState } from "react";
import { motion } from "motion/react";
import { Copy, FileCheck2, Power, Replace, Trash2, Undo2 } from "lucide-react";
import { Button } from "@/components/ui/button";
import { cn } from "@/lib/utils";
import { Dialog } from "@/components/ui/dialog";
import { engine, errorText, type AfterPending, type ConfirmDelete, type DoubleClick, type LoginItem, type DuplicatePolicy, type Login, type PortableInfo, type Preferences, type ProgressSettings, type Record, type UaMode } from "@/lib/engine";

type BoolPref = "close_to_tray" | "minimize_to_tray" | "hide_dock" | "notify_done" | "notify_failed" | "notify_queue" | "file_info" | "watch_clipboard" | "check_updates" | "mark_origin" | "server_time" | "show_advanced";
import { displayName } from "@/lib/view";
import { ShortcutField } from "@/components/ShortcutField";
import { SettingsTransfer } from "@/components/SettingsTransfer";
import { UpdateSection } from "@/components/UpdateControls";
import { CrashSection } from "@/components/CrashReports";
import { RenderSection } from "@/components/RenderSettings";
import { openSetup } from "@/lib/setup";
import { AppearanceSection } from "@/components/AppearanceSection";
import { ArchiveSection } from "@/components/ArchiveSection";
import { LanguagePicker } from "@/components/LanguagePicker";
import { SoundsSection } from "@/components/SoundsSection";
import { isEn, t } from "@/lib/i18n";
import { announceShowAdvanced, onShowAdvanced } from "@/lib/advanced";

const CHOICES: { policy: Exclude<DuplicatePolicy, "ask">; icon: React.ReactNode; title: (done: boolean) => string; text: (done: boolean) => string }[] = [
  {
    policy: "reuse",
    icon: <FileCheck2 aria-hidden />,
    title: (done) => t(done ? "Var olanı aç" : "Yarım kalanı sürdür", done ? "Open the existing file" : "Resume the unfinished one"),
    text: (done) => t(done ? "Yeniden indirmez; bitmiş dosyayı açar." : "Yeni kayıt açmaz; var olan indirme kaldığı yerden sürer.", done ? "Doesn't download again; opens the finished file." : "Doesn't add a new entry; the existing download continues where it left off."),
  },
  { policy: "number", icon: <Copy aria-hidden />, title: () => t("Yeni kopya indir", "Download a new copy"), text: () => t("Dosya numaralı adla kaydedilir, ör. dosya (1).zip.", "The file is saved with a numbered name, e.g. file (1).zip.") },
  {
    policy: "replace",
    icon: <Replace aria-hidden />,
    title: () => t("Eskisinin yerine indir", "Replace the old one"),
    text: (done) => t(done ? "Eski dosya çöpe gider (oradan geri alınabilir), aynı adla yeniden iner." : "Yarım kalan silinir, baştan iner.", done ? "The old file goes to the Trash (you can restore it there) and downloads again with the same name." : "The unfinished file is deleted and the download starts over."),
  },
];

/** Aynı bağlantı yeniden eklenince (A13). */
export function DuplicateDialog({ existing, onChoose, onClose }: { existing: Record; onChoose: (p: DuplicatePolicy, remember: boolean) => void; onClose: () => void }) {
  const [remember, setRemember] = useState(false);
  const done = existing.status === "done";
  const rememberId = useId();
  return (
    <Dialog title={t("Bu bağlantı listede zaten var", "This link is already in the list")} onClose={onClose} className="max-w-md">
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
        {t("Bir daha sorma, hep böyle yap (Bağlantılar penceresinden değişir)", "Don't ask again, always do this (change it in Connection settings)")}
      </label>
    </Dialog>
  );
}

/** Silme onayı (P02). Enter siler, Esc vazgeçer; silinen yine 10 sn geri alınabilir. */
export function DeleteDialog({ names, withFile, onConfirm, onClose }: { names: string[]; withFile: boolean; onConfirm: (remember: boolean) => void; onClose: () => void }) {
  const [remember, setRemember] = useState(false);
  const rememberId = useId();
  const n = names.length;
  const title = withFile
    ? n === 1
      ? t("Dosya çöpe atılsın mı?", "Move the file to the Trash?")
      : t(`${n} dosya çöpe atılsın mı?`, `Move ${n} files to the Trash?`)
    : n === 1
      ? t("Listeden kaldırılsın mı?", "Remove from the list?")
      : t(`${n} indirme listeden kaldırılsın mı?`, `Remove ${n} downloads from the list?`);
  return (
    <Dialog title={title} onClose={onClose} className="max-w-sm">
      <ul className="mb-3 max-h-28 overflow-y-auto text-sm text-muted-foreground">
        {names.slice(0, 5).map((name, i) => (
          <li key={i} className="truncate" title={name}>{name}</li>
        ))}
        {n > 5 && <li>{t(`ve ${n - 5} tane daha`, `and ${n - 5} more`)}</li>}
      </ul>
      <p className="mb-4 text-xs text-muted-foreground">
        {withFile ? t("İndirme listeden kalkar, dosya sistem çöpüne gider. ", "The download is removed from the list and the file goes to the Trash. ") : t("Dosya diskte kalır. ", "The file stays on disk. ")}{t("10 saniye içinde geri alabilirsiniz.", "You can undo this within 10 seconds.")}
      </p>
      <label htmlFor={rememberId} className="mb-4 flex items-center gap-2 text-xs">
        <input id={rememberId} type="checkbox" checked={remember} onChange={(e) => setRemember(e.target.checked)} />
        {t("Bir daha sorma (Genel penceresinden değişir)", "Don't ask again (change it in General settings)")}
      </label>
      <div className="flex justify-end gap-2">
        <Button variant="ghost" onClick={onClose}>{t("Vazgeç", "Cancel")}</Button>
        <Button autoFocus variant={withFile ? "destructive" : "default"} onClick={() => onConfirm(remember)}>
          <Trash2 aria-hidden />
          {withFile ? t("Çöpe at", "Move to Trash") : t("Kaldır", "Remove")}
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
      <Button size="sm" variant="secondary" onClick={onUndo}><Undo2 aria-hidden /> {t("Geri al", "Undo")}</Button>
      <Button size="sm" variant="ghost" onClick={onClose} aria-label={t("Kapat", "Close")}>✕</Button>
    </motion.div>
  );
}

const AFTER_TEXT: { [kind: string]: string } = {
  quit: t("Akış kapatılacak", "Akış will quit"),
  sleep: t("Bilgisayar uyutulacak", "The computer will go to sleep"),
  hibernate: t("Bilgisayar hazırda bekletilecek", "The computer will hibernate"),
  shutdown: t("Bilgisayar kapatılacak", "The computer will shut down"),
};

/** Kuyruk bitince geri sayım (E05): vazgeç ya da hemen yap. */
export function AfterQueueDialog({ pending }: { pending: AfterPending }) {
  const [left, setLeft] = useState(() => Math.max(0, Math.ceil((pending.deadline_ms - Date.now()) / 1000)));
  useEffect(() => {
    const timer = setInterval(() => setLeft(Math.max(0, Math.ceil((pending.deadline_ms - Date.now()) / 1000))), 250);
    return () => clearInterval(timer);
  }, [pending.deadline_ms]);
  const what = AFTER_TEXT[pending.action.kind] ?? t("İş yapılacak", "An action will run");
  const title = pending.is_download
    ? t(`"${pending.queue}" bitti`, `"${pending.queue}" finished`)
    : t(`"${pending.queue}" kuyruğu bitti`, `Queue "${pending.queue}" finished`);
  return (
    <Dialog title={title} onClose={() => engine.cancelAfterQueue()} className="max-w-sm">
      <div className="flex items-center gap-3">
        <Power className="size-8 shrink-0 text-muted-foreground" aria-hidden />
        <p className="text-sm" role="timer" aria-live="polite">
          {what}: <span className="font-semibold tabular-nums">{t(`${left} sn`, `${left} s`)}</span> {t("sonra.", "from now.")}
        </p>
      </div>
      <div className="mt-5 flex gap-2">
        <Button variant="ghost" className="ml-auto" autoFocus onClick={() => engine.cancelAfterQueue()}>{t("Vazgeç", "Cancel")}</Button>
        <Button variant="secondary" onClick={() => engine.runAfterQueueNow()}>{t("Şimdi yap", "Do it now")}</Button>
      </div>
    </Dialog>
  );
}

/** Genel ayarlar: menü çubuğunda sürme ve bildirimler (P01). */
export function GeneralDialog({ onClose }: { onClose: () => void }) {
  const [prefs, setPrefs] = useState<Preferences | null>(null);
  const [permission, setPermission] = useState<string | null>(null);
  const [logins, setLogins] = useState<Login[]>([]);
  const [forgetError, setForgetError] = useState<string | null>(null);
  const [browserUa, setBrowserUa] = useState("");
  const [cleared, setCleared] = useState(false);
  const [login, setLogin] = useState<LoginItem | null>(null);
  const [loginError, setLoginError] = useState<string | null>(null);
  const [portable, setPortable] = useState<PortableInfo | null>(null);
  // "İndirme tamamlandı" penceresi (C05) ve "İlerleme penceresi" (C01); ayarlar masaüstü tarafında.
  const [doneWindow, setDoneWindow] = useState<boolean | null>(null);
  const [progressCfg, setProgressCfg] = useState<ProgressSettings | null>(null);
  const doneId = useId();
  const progId = useId();
  const progMinId = useId();
  const ids = { login: useId(), tray: useId(), mini: useId(), dock: useId(), hotkey: useId(), done: useId(), failed: useId(), queue: useId(), info: useId(), clip: useId(), ua: useId(), uaValue: useId(), dbl: useId(), del: useId(), upd: useId(), origin: useId(), mtime: useId(), adv: useId() };
  useEffect(() => {
    engine.getPreferences().then(setPrefs);
    engine.notificationPermission().then(setPermission);
    engine.logins().then(setLogins);
    engine.browserUserAgent().then(setBrowserUa);
    engine.portableInfo().then(setPortable).catch(() => {});
    engine.doneEnabled().then(setDoneWindow).catch(() => {});
    engine.progressSettings().then(setProgressCfg).catch(() => {});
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
  // Yol kapsamı da gönderilir; yoksa yalnızca satır kaybolur, giriş ve parolası kalırdı.
  const forgetLogin = async (l: Login) => {
    setForgetError(null);
    try {
      await engine.forgetLogin(l.origin, l.path_prefix ?? null);
    } catch (e) {
      setForgetError(errorText(e));
    }
    engine.logins().then(setLogins).catch(() => {});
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
  const toggle = async (k: BoolPref, v: boolean) => {
    if (!prefs) return;
    await save({ ...prefs, [k]: v });
    if (k === "show_advanced") announceShowAdvanced(v);
  };
  // Ayarlar'daki "Göster" düğmesi tercihi açınca bu sayfadaki kopya eskimesin.
  useEffect(() => onShowAdvanced((on) => setPrefs((p) => (p ? { ...p, show_advanced: on } : p))), []);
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
    <Dialog title={t("Genel", "General")} onClose={onClose} className="max-w-md">
      <div className="grid gap-3">
        {portable?.dir && (
          <div role="status" className="grid gap-0.5 rounded-md border border-border px-3 py-2 text-xs">
            <span className="text-sm font-medium">{t("Taşınabilir kip", "Portable mode")}</span>
            <span className="text-muted-foreground">
              {isEn() ? (<>Data and downloads are in the <span className="font-mono text-foreground" title={portable.dir}>akis-data</span> folder next to the app. Site passwords aren't saved on this computer; they're remembered until Akış quits.</>) : (<>Veriler ve indirmeler programın yanındaki <span className="font-mono text-foreground" title={portable.dir}>akis-data</span> klasöründe. Site parolaları bu bilgisayara kaydedilmez; Akış kapanana kadar hatırlanır.</>)}
            </span>
          </div>
        )}
        {portable?.translocated && !portable.dir && (
          <p role="status" className="rounded-md border border-border px-3 py-2 text-xs text-muted-foreground">
            {isEn() ? (<>macOS is running Akış from a temporary location, so the <span className="font-mono">akis-data</span> folder next to it can't be seen. For portable mode, move Akış to another folder in Finder and open it from there.</>) : (<>macOS Akış'ı geçici bir yoldan çalıştırıyor; yanındaki <span className="font-mono">akis-data</span> klasörü görülemez. Taşınabilir kip için Akış'ı Finder'da başka bir klasöre taşıyıp oradan açın.</>)}
          </p>
        )}
        {prefs && (
          <div className="flex items-center justify-between gap-3">
            <span className="text-sm">{t("Dil", "Language")}</span>
            <LanguagePicker value={prefs.language} onChange={(l) => save({ ...prefs, language: l })} />
          </div>
        )}
        <AppearanceSection />
        <h3 className="mt-2 text-xs font-semibold tracking-wide text-muted-foreground uppercase">{t("Başlangıç ve pencere", "Startup and window")}</h3>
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
                {t("Oturum açılınca başlat", "Open at login")}
                <span className="block text-xs text-muted-foreground">
                  {login.state === "unavailable"
                    ? login.reason
                    : prefs.close_to_tray
                      ? t(`Pencere açılmaz; Akış ${mac ? "menü çubuğunda" : "bildirim alanında"} bekler, kuyruklar ve zamanlayıcı çalışır.`, `No window opens; Akış waits in the ${mac ? "menu bar" : "notification area"}, and queues and the scheduler run.`)
                      : t(`Pencere ${mac ? "Dock'ta" : "görev çubuğunda"} simge durumunda açılır; kuyruklar ve zamanlayıcı çalışır.`, `The window opens minimized ${mac ? "in the Dock" : "on the taskbar"}, and queues and the scheduler run.`)}
                </span>
              </span>
            </label>
            {login.state === "needs_approval" && (
              <div role="status" className="flex items-center gap-2 rounded-md border border-border px-3 py-2 text-xs">
                <span className="flex-1">{t("macOS, Akış'ın oturum açılışında başlamasına henüz izin vermedi. Sistem Ayarları'nda Akış'ı açın.", "macOS hasn't allowed Akış to open at login yet. Turn Akış on in System Settings.")}</span>
                <Button size="sm" variant="secondary" onClick={() => engine.openLoginItemsSettings()}>{t("Sistem Ayarları", "System Settings")}</Button>
              </div>
            )}
            {loginError && <p role="alert" className="text-xs text-destructive">{loginError}</p>}
          </div>
        )}
        {row(
          ids.tray,
          "close_to_tray",
          mac ? t("Pencere kapatılınca menü çubuğunda sürsün", "Keep running in the menu bar when the window is closed") : t("Pencere kapatılınca bildirim alanında sürsün", "Keep running in the notification area when the window is closed"),
          mac
            ? t("İndirmeler, kuyruklar ve zamanlayıcı çalışmaya devam eder. Çıkmak için menü çubuğundaki simgeden \"Akış'tan çık\" ya da ⌘Q.", "Downloads, queues and the scheduler keep running. To quit, choose \"Quit Akış\" from the menu bar icon or press ⌘Q.")
            : t("İndirmeler, kuyruklar ve zamanlayıcı çalışmaya devam eder. Çıkmak için bildirim alanındaki simgeye sağ tıklayıp \"Akış'tan çık\"ı seçin.", "Downloads, queues and the scheduler keep running. To quit, right-click the notification area icon and choose \"Quit Akış\"."),
        )}
        {row(
          ids.mini,
          "minimize_to_tray",
          mac ? t("Simge durumuna küçültünce menü çubuğuna gizle", "Hide in the menu bar when minimized") : t("Simge durumuna küçültünce bildirim alanına gizle", "Hide in the notification area when minimized"),
          mac
            ? t("Sarı düğme ve ⌘M pencereyi Dock yerine menü çubuğuna gönderir. Geri getirmek için menü çubuğundaki simgeyi ya da kısayolu kullanın.", "The yellow button and ⌘M send the window to the menu bar instead of the Dock. To bring it back, use the menu bar icon or the shortcut.")
            : t("Pencere görev çubuğunda kalmaz. Geri getirmek için bildirim alanındaki simgeyi ya da kısayolu kullanın.", "The window doesn't stay on the taskbar. To bring it back, use the notification area icon or the shortcut."),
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
              {t("Pencere gizliyken Dock simgesini gizle", "Hide the Dock icon while the window is hidden")}
              <span className="block text-xs text-muted-foreground">
                {t("Akış yalnızca menü çubuğunda görünür ve ⌘Tab listesinden çıkar. Pencere açılınca simge geri gelir.", "Akış appears only in the menu bar and leaves the ⌘Tab list. The icon returns when the window opens.")}
              </span>
            </span>
          </label>
        )}
        {prefs && (
          <div className="grid gap-1.5">
            <label htmlFor={ids.hotkey} className="text-sm">{t("Pencereyi göster / gizle kısayolu", "Show / hide window shortcut")}</label>
            <ShortcutField
              id={ids.hotkey}
              value={prefs.toggle_shortcut}
              onChange={async (v) => setPrefs(await engine.setToggleShortcut(v))}
            />
            <p className="text-xs text-muted-foreground">{t("Her uygulamadan çalışır: Akış öndeyse gizler, değilse öne getirir.", "Works from any app: hides Akış if it's in front, otherwise brings it to the front.")}</p>
            {hotkeyLost && (
              <p role="status" className="text-xs text-amber-600 dark:text-amber-400">{t("Bu kısayol şu an etkin değil; başka bir uygulama almış olabilir. Başka bir bileşim seçin.", "This shortcut isn't active right now; another app may have taken it. Choose a different combination.")}</p>
            )}
          </div>
        )}
        {progressCfg && (
          <div className="grid gap-2">
            <label htmlFor={progId} className="flex items-start gap-2 text-sm">
              <input
                id={progId}
                type="checkbox"
                className="mt-1"
                checked={progressCfg.show_on_start}
                onChange={(e) => {
                  const next = { ...progressCfg, show_on_start: e.target.checked };
                  setProgressCfg(next);
                  engine.setProgressSettings(next).then(setProgressCfg, () => setProgressCfg(progressCfg));
                }}
              />
              <span>
                {t("İndirme başlayınca ilerleme penceresini göster", "Show progress window when a download starts")}
                <span className="block text-xs text-muted-foreground">
                  {t("Canlı bağlantı haritası, bağlantı tablosu ve sunucu bilgisini ayrı pencerede gösterir. Kapatılsa da indirme arka planda sürer.", "Shows the live segment map, connection table and server location in a separate window. Closing it keeps the download running.")}
                </span>
              </span>
            </label>
            <label htmlFor={progMinId} className={cn("ml-5 flex items-start gap-2 text-sm", !progressCfg.show_on_start && "opacity-50")}>
              <input
                id={progMinId}
                type="checkbox"
                className="mt-1"
                disabled={!progressCfg.show_on_start}
                checked={progressCfg.start_minimized}
                onChange={(e) => {
                  const next = { ...progressCfg, start_minimized: e.target.checked };
                  setProgressCfg(next);
                  engine.setProgressSettings(next).then(setProgressCfg, () => setProgressCfg(progressCfg));
                }}
              />
              <span>
                {t("İlerleme penceresini simge durumunda başlat", "Start progress window minimized")}
              </span>
            </label>
          </div>
        )}
        <h3 className="mt-2 text-xs font-semibold tracking-wide text-muted-foreground uppercase">{t("Bildirimler", "Notifications")}</h3>
        <p className="-mt-1 text-xs text-muted-foreground">{t("Akış penceresi öndeyken bildirim gösterilmez.", "Notifications aren't shown while the Akış window is in front.")}</p>
        {permission === "unsigned" && (
          <p role="status" className="rounded-md border border-border px-3 py-2 text-xs">
            {t("Bu Akış derlemesi bir geliştirici sertifikasıyla imzalı olmadığı için macOS bildirim göstermesine izin vermiyor. Sertifikayla imzalı sürümde bildirimler kendiliğinden çalışır.", "This Akış build isn't signed with a developer certificate, so macOS doesn't allow it to show notifications. In a certificate-signed build, notifications work automatically.")}
          </p>
        )}
        {(permission === "denied" || permission === "unknown") && (
          <div role="status" className="flex items-center gap-2 rounded-md border border-border px-3 py-2 text-xs">
            <span className="flex-1">
              {permission === "denied" ? t("macOS, Akış'ın bildirim göstermesine izin vermiyor.", "macOS doesn't allow Akış to show notifications.") : t("Bildirim izni henüz verilmedi.", "Notification permission hasn't been granted yet.")}
            </span>
            <Button size="sm" variant="secondary" onClick={() => engine.openNotificationSettings()}>{t("Sistem Ayarları", "System Settings")}</Button>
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
              {t("İndirme bitince pencere göster", "Show a window when a download finishes")}
              <span className="block text-xs text-muted-foreground">{t("Ekranın sağ altında açılır: Aç, Birlikte aç, Klasörde göster ve dosyayı sürükleme kutusu. Birlikte eklenenler tek özette gelir. Pencere gösterilince \"İndirme bitti\" bildirimi gitmez.", "Opens at the bottom right of the screen: Open, Open with, Show in Finder and a box for dragging the file. Downloads added together arrive in a single summary. When the window is shown, no \"Download finished\" notification is sent.")}</span>
            </span>
          </label>
        )}
        {row(ids.done, "notify_done", t("İndirme bitince", "When a download finishes"))}
        {row(ids.failed, "notify_failed", t("İndirme başarısız olunca", "When a download fails"))}
        {row(ids.queue, "notify_queue", t("Kuyruk bitince", "When a queue finishes"))}
        <SoundsSection />
        <ArchiveSection />

        <h3 className="mt-2 text-xs font-semibold tracking-wide text-muted-foreground uppercase">{t("Liste", "List")}</h3>
        {prefs && (
          <div className="grid gap-1.5">
            <label htmlFor={ids.dbl} className="text-sm">{t("Listede çift tıklayınca", "When double-clicking in the list")}</label>
            <select
              id={ids.dbl}
              className="h-8 rounded-md border border-border bg-transparent px-2 text-xs outline-none focus-visible:ring-2 focus-visible:ring-ring"
              value={prefs.double_click}
              onChange={(e) => save({ ...prefs, double_click: e.target.value as DoubleClick })}
            >
              <option value="open">{t("Bitmiş dosyayı aç", "Open the finished file")}</option>
              <option value="folder">{t("Klasöründe göster", "Show in folder")}</option>
              <option value="properties">{t("Özellikleri aç", "Open properties")}</option>
            </select>
            <p className="text-xs text-muted-foreground">{t("Enter dosyayı açar, ", "Enter opens the file, ")}{navigator.platform.includes("Mac") ? "⌥" : "Alt+"}{t("Enter özellikleri, F2 yeniden adlandırır. Bitmemiş indirmede çift tıklama sürdürür ya da özellikleri açar.", "Enter opens properties, and F2 renames. On an unfinished download, double-click resumes it or opens its properties.")}</p>
          </div>
        )}

        {prefs && (
          <div className="grid gap-1.5">
            <label htmlFor={ids.del} className="text-sm">{t("Silmeden önce sor", "Ask before deleting")}</label>
            <select
              id={ids.del}
              className="h-8 rounded-md border border-border bg-transparent px-2 text-xs outline-none focus-visible:ring-2 focus-visible:ring-ring"
              value={prefs.confirm_delete}
              onChange={(e) => save({ ...prefs, confirm_delete: e.target.value as ConfirmDelete })}
            >
              <option value="files">{t("Dosyalar çöpe atılırken", "When files are moved to the Trash")}</option>
              <option value="always">{t("Her zaman", "Always")}</option>
              <option value="never">{t("Hiçbir zaman", "Never")}</option>
            </select>
            <p className="text-xs text-muted-foreground">{t("Sorulmasa da silinen 10 saniye içinde geri alınabilir.", "Even if you aren't asked, a deletion can be undone within 10 seconds.")}</p>
          </div>
        )}

        <h3 className="mt-2 text-xs font-semibold tracking-wide text-muted-foreground uppercase">{t("Ekleme", "Adding")}</h3>
        {row(ids.info, "file_info", t("Eklerken dosya bilgisi penceresini göster", "Show the file info window when adding"), t("Ad, boyut, kategori ve klasör seçilir. Kapalıysa indirme doğrudan başlar ya da kuyruğa girer.", "You choose the name, size, category and folder. When off, the download starts right away or joins the queue."))}
        {row(ids.clip, "watch_clipboard", t("Panoyu izle", "Watch the clipboard"), t("Panoya bir dosya bağlantısı kopyalayınca eklemeyi önerir. Açık olduğu sürece pano saniyede bir okunur; hiçbir yere gönderilmez.", "Suggests adding a file link when you copy one to the clipboard. While on, the clipboard is read once a second; nothing is sent anywhere."))}
        {prefs && (
          <div className="grid gap-1.5">
            <label htmlFor={ids.ua} className="text-sm">{t("Sitelere kendini nasıl tanıtsın", "How to identify itself to sites")}</label>
            <select
              id={ids.ua}
              className="h-8 rounded-md border border-border bg-transparent px-2 text-xs outline-none focus-visible:ring-2 focus-visible:ring-ring"
              value={prefs.user_agent.mode}
              onChange={(e) => {
                const mode = e.target.value as UaMode["mode"];
                save({ ...prefs, user_agent: mode === "custom" ? { mode, value: "" } : ({ mode } as UaMode) });
              }}
            >
              <option value="browser">{t("Varsayılan tarayıcı gibi", "Like the default browser")}</option>
              <option value="akis">{t("Akış olarak", "As Akış")}</option>
              <option value="custom">{t("Kendi yazdığım", "Custom")}</option>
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
                {prefs.user_agent.mode === "browser" ? browserUa : t("Akis/<sürüm>", "Akis/<version>")}
              </p>
            )}
            <p className="text-xs text-muted-foreground">{t("Site kuralındaki ya da indirmenin kendi User-Agent'ı her zaman önce gelir.", "A site rule's or the download's own User-Agent always takes priority.")}</p>
          </div>
        )}
        {(logins.length > 0 || forgetError) && (
          <div className="grid gap-1">
            <p className="text-sm">{t("Kayıtlı site girişleri", "Saved site sign-ins")}</p>
            <ul className="grid gap-1">
              {logins.map((l) => (
                <li key={`${l.origin}${l.path_prefix ?? ""}`} className="flex items-center gap-2 rounded-md border border-border px-2.5 py-1.5 text-xs">
                  <span className="min-w-0 flex-1 truncate">{l.user} · {l.origin.replace(/^https:\/\//, "")}{l.path_prefix ?? ""}</span>
                  <Button size="sm" variant="ghost" className="h-6 px-2 text-destructive" onClick={() => forgetLogin(l)}>{t("Unut", "Forget")}</Button>
                </li>
              ))}
            </ul>
            {forgetError && <p role="alert" className="text-xs text-destructive">{forgetError}</p>}
            <p className="text-xs text-muted-foreground">{portable?.dir ? t("Taşınabilir kip: parolalar kaydedilmez, Akış kapanınca unutulur.", "Portable mode: passwords aren't saved and are forgotten when Akış quits.") : mac ? t("Parolalar Anahtar Zinciri'nde durur.", "Passwords are kept in Keychain.") : t("Parolalar sistemin parola deposunda durur.", "Passwords are kept in the system password store.")}</p>
          </div>
        )}
        <div className="flex items-center gap-2 text-xs text-muted-foreground">
          <span className="flex-1">{t("Son eklenen adresler ve klasörler listesi", "Recently added addresses and folders list")}</span>
          <Button size="sm" variant="secondary" disabled={cleared} onClick={() => engine.clearRecent().then(() => setCleared(true))}>{cleared ? t("Temizlendi", "Cleared") : t("Temizle", "Clear")}</Button>
        </div>
        <div className="flex items-center gap-2 text-xs text-muted-foreground">
          <span className="flex-1">{t("İlk açılış penceresi: dil, video araçları, tarayıcılar", "Welcome window: language, video tools, browsers")}</span>
          <Button size="sm" variant="secondary" onClick={() => (onClose(), openSetup())}>{t("Aç", "Open")}</Button>
        </div>
        <RenderSection />
        <h3 className="mt-2 text-xs font-semibold tracking-wide text-muted-foreground uppercase">{t("İnen dosyalar", "Downloaded files")}</h3>
        {row(
          ids.origin,
          "mark_origin",
          t("İnternetten geldiğini işaretle", "Mark as downloaded from the internet"),
          mac
            ? t("macOS ilk açılışta sorar ve Finder'da \"Nereden\" satırı görünür. Kapatırsanız bu koruma olmaz.", "macOS asks on first open and Finder shows a \"Where from\" line. If you turn this off, you lose this protection.")
            : t("Sistem dosyayı açmadan önce denetler. Kapatırsanız bu koruma olmaz.", "The system checks the file before opening it. If you turn this off, you lose this protection."),
        )}
        {row(ids.mtime, "server_time", t("Dosya tarihi sunucunun tarihi olsun", "Use the server's date as the file date"), t("Kapalıysa dosyanın tarihi indirildiği an olur.", "When off, the file date is the moment it was downloaded."))}
        <h3 className="mt-2 text-xs font-semibold tracking-wide text-muted-foreground uppercase">{t("Menüler", "Menus")}</h3>
        {row(
          ids.adv,
          "show_advanced",
          t("Gelişmiş görünüm", "Advanced view"),
          t(
            "Ana pencerede kenar çubuğu, kuyruklar, sütunlu liste ve ayrıntı paneli çıkar. BitTorrent ve RSS, otomasyon, uzaktan kontrol, WASM eklentileri, kural motoru, şifreli eşitleme, istatistikler ve sunucu haritası menülerde ve Ayarlar'da görünür. Kapalıyken de açık olanlar çalışmayı sürdürür; kullandığınız bir özellik kendiliğinden görünür.",
            "The main window gets the sidebar, queues, a list with columns and the details panel. BitTorrent and RSS, automation, remote control, WASM plugins, the rule engine, encrypted sync, statistics and the server map appear in menus and Settings. When off, anything already on keeps working, and a feature you use shows up by itself.",
          ),
        )}
        <h3 className="mt-2 text-xs font-semibold tracking-wide text-muted-foreground uppercase">{t("Güncellemeler", "Updates")}</h3>
        {row(ids.upd, "check_updates", t("Güncellemeleri denetle", "Check for updates"), t("Açılışta ve çalışırken günde bir kez. İmzası doğrulanmayan sürüm kurulmaz.", "At launch and once a day while running. A version whose signature can't be verified isn't installed."))}
        <UpdateSection />
        <CrashSection />
        <SettingsTransfer />
      </div>
    </Dialog>
  );
}
