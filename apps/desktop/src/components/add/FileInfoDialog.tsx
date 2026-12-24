import { useEffect, useId, useMemo, useRef, useState } from "react";
import { AnimatePresence, motion } from "motion/react";
import { ArrowRight, Clock3, FileArchive, KeyRound, Loader2, Plus, StickyNote } from "lucide-react";
import { Button } from "@/components/ui/button";
import { Dialog, field } from "@/components/ui/dialog";
import { engine, errorText, isAddError, isFtp, isInspectError, isZip, type AddRequest, type Category, type Inspection, type Queue, type Record, type TargetCheck } from "@/lib/engine";
import { cn, formatBytes } from "@/lib/utils";
import { t } from "@/lib/i18n";
import { categoryName, queueName } from "@/lib/names";
import { scheduledQueue, whenDate, dayTime, type When } from "@/lib/when";
import { DiskMeter, FileGlyph, FolderField, nameFromUrl, Note, Pill, Row, typeLabel } from "./parts";
import { WhenPicker } from "./WhenPicker";

type Stage = { kind: "loading" } | { kind: "login"; user: string; error: string | null } | { kind: "failed"; error: string; retryable: boolean } | { kind: "ready"; ins: Inspection };

export interface FileInfoProps {
  url: string;
  /** Dış programdan gelen ad/klasör (IDM `/f`, `/p`). */
  name?: string | null;
  dir?: string | null;
  queues: Queue[];
  categories: Category[];
  /** Kullanıcı "Sonra" yerine bu kuyruğu önceden seçtiyse. */
  queueId?: number | null;
  /** Sade görünüm: "Sonra" ana kuyruğa ekler, kuyruk sorulmaz. */
  simple?: boolean;
  onClose: () => void;
  /** Eklendi; yinelenen bağlantıda kararı üst bileşen sorar. */
  onAdded: (r: Record | null, duplicate?: { existing: Record; req: AddRequest }) => void;
  onCategoriesChanged: () => void;
  /** ZIP arşivinin içine bak (A06); verilmezse düğme çıkmaz. */
  onPeek?: (name: string) => void;
}

/** Dosya bilgisi penceresi (A04, A05): ad, boyut, tür, kategori, klasör, boş alan, not. */
export function FileInfoDialog({ url, name: givenName, dir: givenDir, queues, categories, queueId, simple, onClose, onAdded, onCategoriesChanged, onPeek }: FileInfoProps) {
  const [stage, setStage] = useState<Stage>({ kind: "loading" });
  const [name, setName] = useState(givenName ?? "");
  const [dir, setDir] = useState(givenDir ?? "");
  const [category, setCategory] = useState<string>("");
  const [newCat, setNewCat] = useState<string | null>(null);
  const [note, setNote] = useState<string | null>(null);
  const [recentDirs, setRecentDirs] = useState<string[]>([]);
  const [target, setTarget] = useState<TargetCheck | null>(null);
  const [later, setLater] = useState<number>(queueId ?? queues[0]?.id ?? 1);
  const [skipNext, setSkipNext] = useState(false);
  const [when, setWhen] = useState<When>({ kind: "now" });
  const [confirmMkdir, setConfirmMkdir] = useState(false);
  const [busy, setBusy] = useState(false);
  const [directBypass, setDirectBypass] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [password, setPassword] = useState("");
  const ids = { name: useId(), cat: useId(), dir: useId(), note: useId(), user: useId(), pass: useId(), later: useId(), skip: useId() };
  const startRef = useRef<HTMLButtonElement>(null);
  // Şifresiz http:// bağlantısı ayarlar yüzünden reddedildiyse "Bu siteye izin ver" burada da
  // görünür (kılavuzdaki tarif: tek adım). Eskiden tek çıkış Ayarlar penceresiydi.
  const [httpBlocked, setHttpBlocked] = useState(false);

  async function load() {
    setStage({ kind: "loading" });
    setHttpBlocked(false);
    try {
      const ins = await engine.inspect(url, givenName);
      setStage({ kind: "ready", ins });
      setName((n) => n || ins.info.name);
      setDir((d) => d || ins.dir);
      setCategory(ins.category ?? "");
      setTarget(ins.target);
    } catch (e) {
      if (isInspectError(e) && e.login_required) setStage({ kind: "login", user: e.user ?? "", error: null });
      else {
        const ie = isInspectError(e) ? e : null;
        setStage({ kind: "failed", error: errorText(e), retryable: ie?.retryable ?? true });
        if (/^http:\/\//i.test(url))
          engine.httpAllowed([url]).then(([ok]) => setHttpBlocked(!ok)).catch(() => setHttpBlocked(false));
        // Bilgi alınamasa da klasör ve kategori adresten tahmin edilir; pencere boş kalmaz.
        if (ie?.dir) setDir((d) => d || ie.dir || "");
        if (ie?.category) setCategory((c) => c || ie.category || "");
      }
    }
  }

  /** Yalnızca bu siteye (site kuralı) ya da bütün şifresiz bağlantılara izin verip bilgiyi yeniden alır. */
  async function allowHttp(all: boolean) {
    try {
      if (all) {
        const p = await engine.getPreferences();
        await engine.setPreferences({ ...p, allow_insecure_http: true });
      } else {
        await engine.allowHttpSite(new URL(url).hostname);
      }
      await load();
    } catch (e) {
      setStage({ kind: "failed", error: errorText(e), retryable: false });
    }
  }

  useEffect(() => {
    load();
    engine.recent().then((r) => setRecentDirs(r.dirs));
  }, [url]);

  const size = stage.kind === "ready" ? stage.ins.info.size : null;
  // Ad veya klasör değişince hedef yeniden denetlenir (aynı ad, yer, yol uzunluğu).
  useEffect(() => {
    if (stage.kind !== "ready" || !dir) return;
    const timer = setTimeout(() => engine.checkTarget(dir, name.trim(), size).then(setTarget), 180);
    return () => clearTimeout(timer);
  }, [dir, name, size, stage.kind]);

  // Kategori değişince, kullanıcı klasörü elle seçmediyse kategorinin klasörüne geçilir.
  const pickedDir = useRef(!!givenDir);
  function changeCategory(id: string) {
    setCategory(id);
    const c = categories.find((x) => x.id === id);
    if (!pickedDir.current && c?.dir) setDir(c.dir);
  }

  async function login(e: React.FormEvent) {
    e.preventDefault();
    if (stage.kind !== "login") return;
    try {
      await engine.saveLogin(url, stage.user, password);
      setPassword("");
      await load();
    } catch (err) {
      setStage({ ...stage, error: errorText(err) });
    }
  }

  async function submit(queue: boolean) {
    if (stage.kind === "ready" && target && !target.dir_exists && !confirmMkdir) {
      setConfirmMkdir(true);
      return;
    }
    setBusy(true);
    setError(null);
    try {
      let cat = category || null;
      if (newCat !== null && newCat.trim()) {
        const list = await engine.setCategories([...categories, { id: "", name: newCat.trim(), extensions: [], sites: [], dir: null, builtin: false }]);
        cat = list[list.length - 1]?.id ?? null;
        onCategoriesChanged();
      }
      const effectiveUrl = stage.kind === "ready" && stage.ins.resolved_by && !directBypass ? stage.ins.info.url : url;
      // "Bu gece" / "Saat seç…": o saate kurulu kuyruğa eklenir, kuyruk zamanı gelince başlar.
      const at = queue ? null : whenDate(when);
      const timed = at ? await scheduledQueue(queues, at) : null;
      const req: AddRequest = {
        url: effectiveUrl,
        name: name.trim() || null,
        dir: dir || null,
        category: cat,
        note: note?.trim() || null,
        queue: queue || !!timed,
        queue_id: timed ? timed.id : queue ? later : null,
      };
      if (skipNext) {
        const p = await engine.getPreferences();
        await engine.setPreferences({ ...p, file_info: false });
      }
      await engine.rememberRecent(url, dir || null);
      try {
        const r = await engine.add(req);
        if (pickedDir.current) onCategoriesChanged();
        onAdded(r);
      } catch (e) {
        if (isAddError(e) && e.duplicate) onAdded(null, { existing: e.duplicate, req });
        else throw e;
      }
    } catch (e) {
      setError(errorText(e));
      setBusy(false);
    }
  }

  // Bilgi gelince odak Başlat'a geçer. Sunucu yanıtlarken düğmeler pasif olduğundan pencere odağı
  // ilk etkin denetime, "Bir daha gösterme"ye koyuyordu; Boşluk tuşu onu işaretliyordu. Bilgi hızlı
  // gelince de pencere odağı yeni çıkan ad kutusuna koyuyor, Boşluk ada boşluk ekliyordu. Ad kutusu
  // ancak bilgiyle çıktığı için oradaki odak kullanıcının seçimi olamaz. Kullanıcı odağı kendisi
  // başka bir yere taşıdıysa dokunulmaz.
  // Bilgi alınamasa da eklenebiliyorsa (yeniden denenecek) odak yine Başlat'a geçer; yoksa Boşluk
  // "Bir daha gösterme"yi işaretliyordu.
  const ready = stage.kind === "ready" || (stage.kind === "failed" && stage.retryable);
  useEffect(() => {
    if (!ready) return;
    const raf = requestAnimationFrame(() => {
      const start = startRef.current;
      const a = document.activeElement;
      const panel = start?.closest('[role="dialog"]');
      if (!start || !panel) return;
      if (!a || !panel.contains(a) || a === panel || a.id === ids.skip || a.id === ids.name) start.focus();
    });
    return () => cancelAnimationFrame(raf);
  }, [ready, ids.skip, ids.name]);

  // ⌘↵ başlatır.
  useEffect(() => {
    const k = (e: KeyboardEvent) => {
      if ((e.metaKey || e.ctrlKey) && e.key === "Enter" && stage.kind !== "loading") {
        e.preventDefault();
        startRef.current?.click();
      }
    };
    window.addEventListener("keydown", k);
    return () => window.removeEventListener("keydown", k);
  }, [stage.kind]);

  const { host } = useMemo(() => nameFromUrl(url), [url]);
  const ins = stage.kind === "ready" ? stage.ins : null;
  const kind = ins ? typeLabel(ins.info.content_type, name || ins.info.name) : null;
  const userQueues = queues.filter((q) => q.kind !== "sync");
  const startAt = whenDate(when);

  return (
    <Dialog title={t("Dosya bilgisi", "File info")} onClose={onClose} bare className="max-w-[34rem] p-0">
      {/* Kahraman: simge, düzenlenebilir ad, bilgi hapları */}
      <div className="flex gap-4 px-6 pt-6 pb-5">
        <AnimatePresence mode="wait" initial={false}>
          {stage.kind === "loading" ? (
            <motion.span key="l" exit={{ opacity: 0 }} className="grid size-12 shrink-0 place-items-center rounded-2xl bg-muted" aria-hidden>
              <Loader2 className="size-5 animate-spin text-muted-foreground" />
            </motion.span>
          ) : (
            <motion.span key="g" initial={{ scale: 0.8, opacity: 0 }} animate={{ scale: 1, opacity: 1 }} transition={{ type: "spring", stiffness: 420, damping: 22 }}>
              <FileGlyph category={category || null} />
            </motion.span>
          )}
        </AnimatePresence>
        <div className="min-w-0 flex-1 pr-8">
          {stage.kind === "loading" ? (
            <div className="grid gap-2 pt-1" aria-live="polite">
              <span className="sr-only">{t("Dosya bilgisi alınıyor", "Getting file info")}</span>
              <span className="h-5 w-3/4 animate-pulse rounded-md bg-muted" />
              <span className="h-3.5 w-1/2 animate-pulse rounded-md bg-muted" />
            </div>
          ) : (
            <>
              <label htmlFor={ids.name} className="sr-only">{t("Dosya adı", "File name")}</label>
              <input
                id={ids.name}
                value={name}
                onChange={(e) => setName(e.target.value)}
                placeholder={nameFromUrl(url).name}
                spellCheck={false}
                className="-mx-2 w-[calc(100%+1rem)] truncate rounded-lg bg-transparent px-2 py-0.5 text-17 font-semibold tracking-tight outline-none hover:bg-accent/60 focus-visible:bg-accent/60 focus-visible:ring-2 focus-visible:ring-ring"
              />
              <div className="mt-1.5 flex flex-wrap items-center gap-1.5 text-xs text-muted-foreground">
                {ins && <span className="font-medium text-foreground tabular-nums">{ins.info.size !== null ? formatBytes(ins.info.size) : t("Boyut bilinmiyor", "Size unknown")}</span>}
                {kind && <Pill>{kind}</Pill>}
                {ins && (ins.info.resumable ? <Pill tone="good" title={t("Durdurulup kaldığı yerden sürdürülebilir; birden çok bağlantı açılır", "Can be paused and resumed where it left off; multiple connections are used")}>{t("Sürdürülebilir", "Resumable")}</Pill> : <Pill tone="warn" title={t("Sunucu parça isteğini kabul etmiyor: tek bağlantı, durdurulursa baştan", "The server doesn't accept range requests: single connection, restarts from the beginning if paused")}>{t("Sürdürülemez", "Not resumable")}</Pill>)}
                {ins && onPeek && ins.info.resumable && !isFtp(ins.info.url) && isZip(name || ins.info.name, ins.info.content_type) && (
                  <button
                    type="button"
                    onClick={() => onPeek(name || ins.info.name)}
                    title={t("Arşivin tamamını indirmeden içindekileri gör, yalnızca seçtiklerini indir", "See what's inside without downloading the whole archive, and download only what you select")}
                    className="inline-flex h-5 items-center gap-1 rounded-full bg-primary/10 px-2 text-11 font-medium text-primary transition-colors hover:bg-primary/16 focus-visible:ring-2 focus-visible:ring-ring focus-visible:outline-none"
                  >
                    <FileArchive className="size-3" aria-hidden /> {t("İçine bak", "Peek inside")}
                  </button>
                )}
                <span className="truncate" title={url}>{host}</span>
                {ins?.resolved_by && !directBypass && (
                  <Pill tone="good">{ins.resolved_by}</Pill>
                )}
              </div>
            </>
          )}
        </div>
      </div>

      <div className="grid gap-4 border-t border-border px-6 py-5">
        {stage.kind === "login" && (
          <form onSubmit={login} className="grid gap-3">
            <div className="flex items-start gap-3">
              <span className="grid size-8 shrink-0 place-items-center rounded-xl bg-secondary text-secondary-foreground"><KeyRound className="size-4" aria-hidden /></span>
              <p className="text-sm">
                <span className="font-medium">{host}</span> {t("giriş istiyor.", "requires sign-in.")}
                <span className="block text-xs text-muted-foreground">{t("Parola Anahtar Zinciri'nde saklanır ve yalnızca bu siteye, şifreli bağlantıyla gönderilir.", "The password is stored in Keychain and sent only to this site over an encrypted connection.")}</span>
              </p>
            </div>
            <Row label={t("Kullanıcı", "Username")} htmlFor={ids.user}>
              <input id={ids.user} className={field} autoFocus autoComplete="username" value={stage.user} onChange={(e) => setStage({ ...stage, user: e.target.value })} />
            </Row>
            <Row label={t("Parola", "Password")} htmlFor={ids.pass}>
              <input id={ids.pass} className={field} type="password" autoComplete="current-password" value={password} onChange={(e) => setPassword(e.target.value)} />
            </Row>
            {stage.error && <Note tone="error">{stage.error}</Note>}
            <div className="flex justify-end gap-2">
              <Button type="button" variant="ghost" onClick={onClose}>{t("Vazgeç", "Cancel")}</Button>
              <Button type="submit" disabled={!stage.user.trim() || !password}>{t("Giriş yap ve devam et", "Sign in and continue")}</Button>
            </div>
          </form>
        )}

        {stage.kind === "failed" && (
          <div className="grid gap-3">
            <Note tone="error">{t("Dosya bilgisi alınamadı:", "Couldn't get file info:")} {stage.error}</Note>
            {httpBlocked && (
              <div className="flex flex-wrap items-center gap-2">
                <Button type="button" size="sm" variant="secondary" autoFocus onClick={() => void allowHttp(false)} title={t("Yalnızca bu siteye izin verilir; Ayarlar > Bağlantılar'daki site kuralından geri alabilirsiniz.", "Only this site is allowed; undo it in the site rule under Settings > Connections.")}>
                  {t("Bu siteye izin ver", "Allow this site")}
                </Button>
                <Button type="button" size="sm" variant="ghost" onClick={() => void allowHttp(true)} title={t("Ayarlar > Bağlantılar ve site kuralları'ndan yeniden kapatabilirsiniz.", "You can turn it off again in Settings > Connections & site rules.")}>
                  {t("Hepsine izin ver", "Allow all")}
                </Button>
              </div>
            )}
            {stage.retryable && <p className="text-xs text-muted-foreground">{t("Yine de ekleyebilirsiniz; indirme başlarken yeniden denenir.", "You can still add it; it will be retried when the download starts.")}</p>}
          </div>
        )}

        {(stage.kind === "ready" || stage.kind === "failed") && (
          <>
            {ins?.info.html && <Note>{t("Sunucu dosya yerine bir web sayfası gönderiyor. Bağlantının süresi dolmuş ya da giriş gerekiyor olabilir.", "The server is sending a web page instead of a file. The link may have expired or may require sign-in.")}</Note>}
            {ins?.resolved_by && (
              <label className="flex items-center gap-2 text-xs text-muted-foreground">
                <input type="checkbox" checked={directBypass} onChange={(e) => setDirectBypass(e.target.checked)} />
                <span>
                  {t(
                    `${ins.resolved_by} yerine bağlantıyı doğrudan indir`,
                    `Download directly instead of using ${ins.resolved_by}`,
                  )}
                </span>
              </label>
            )}
            {ins?.duplicate && <Note tone="info">{t("Bu bağlantı listede zaten var; eklerken ne yapılacağı sorulur.", "This link is already in the list; you'll be asked what to do when adding it.")}</Note>}

            <Row label={t("Kategori", "Category")} htmlFor={ids.cat}>
              {newCat === null ? (
                <div className="flex gap-1">
                  <select id={ids.cat} className={cn(field, "h-9 rounded-lg")} value={category} onChange={(e) => changeCategory(e.target.value)}>
                    <option value="">{t("Kategorisiz", "No category")}</option>
                    {categories.map((c) => (
                      <option key={c.id} value={c.id}>{categoryName(c)}</option>
                    ))}
                  </select>
                  <Button type="button" variant="ghost" size="icon" className="size-9 shrink-0" aria-label={t("Yeni kategori", "New category")} title={t("Yeni kategori", "New category")} onClick={() => setNewCat("")}><Plus /></Button>
                </div>
              ) : (
                <div className="flex gap-1">
                  <input id={ids.cat} className={cn(field, "h-9 rounded-lg")} autoFocus placeholder={t("Yeni kategori adı", "New category name")} value={newCat} onChange={(e) => setNewCat(e.target.value)} onKeyDown={(e) => e.key === "Escape" && (e.stopPropagation(), setNewCat(null))} />
                  <Button type="button" variant="ghost" size="sm" className="h-9" onClick={() => setNewCat(null)}>{t("Vazgeç", "Cancel")}</Button>
                </div>
              )}
            </Row>

            <Row label={t("Klasör", "Folder")} htmlFor={ids.dir}>
              <FolderField
                id={ids.dir}
                value={dir}
                recent={recentDirs}
                onChange={(d) => {
                  pickedDir.current = true;
                  setDir(d);
                  setConfirmMkdir(false);
                }}
              />
            </Row>

            {target && (
              <div className="grid gap-2 pl-[6.25rem]">
                <DiskMeter size={size} free={target.free} enough={target.enough} />
                {target.exists && <p className="text-xs text-muted-foreground">{t("Bu klasörde aynı adda dosya var; yenisi numaralı adla kaydedilir.", "A file with the same name exists in this folder; the new one will be saved with a numbered name.")}</p>}
                {target.problem && <Note tone="error">{target.problem}</Note>}
                {confirmMkdir && <Note>{t("Bu klasör henüz yok; başlatınca oluşturulacak. Onaylamak için yeniden bas.", "This folder doesn't exist yet; it will be created when you start. Press again to confirm.")}</Note>}
              </div>
            )}

            <Row label={t("Ne zaman", "When")}>
              <WhenPicker value={when} onChange={setWhen} />
            </Row>

            <AnimatePresence initial={false}>
              {note === null ? (
                <motion.button key="b" type="button" exit={{ opacity: 0 }} onClick={() => setNote("")} className="flex w-fit items-center gap-1.5 pl-[6.25rem] text-xs text-muted-foreground hover:text-foreground">
                  <StickyNote className="size-3.5" aria-hidden /> {t("Not ekle", "Add note")}
                </motion.button>
              ) : (
                <motion.div key="n" initial={{ opacity: 0, height: 0 }} animate={{ opacity: 1, height: "auto" }} className="overflow-hidden">
                  <Row label={t("Not", "Note")} htmlFor={ids.note}>
                    <textarea id={ids.note} autoFocus rows={2} className="w-full resize-none rounded-lg border border-border bg-transparent px-3 py-2 text-sm outline-none focus-visible:ring-2 focus-visible:ring-ring" value={note} onChange={(e) => setNote(e.target.value)} placeholder={t("Bu dosya ne için?", "What is this file for?")} />
                  </Row>
                </motion.div>
              )}
            </AnimatePresence>
          </>
        )}
      </div>

      {(stage.kind === "ready" || stage.kind === "failed" || stage.kind === "loading") && (
        <footer className="flex flex-wrap items-center gap-2 rounded-b-2xl border-t border-border bg-muted/40 px-6 py-3.5">
          <label htmlFor={ids.skip} className="mr-auto flex items-center gap-2 text-xs text-muted-foreground">
            <input id={ids.skip} type="checkbox" checked={skipNext} onChange={(e) => setSkipNext(e.target.checked)} />
            {t("Bir daha gösterme", "Don't show again")}
          </label>
          {error && <span role="alert" className="w-full text-xs text-destructive">{error}</span>}
          <div className="flex items-center rounded-lg border border-border bg-background">
            <Button type="button" variant="ghost" size="sm" className={simple ? undefined : "rounded-r-none"} disabled={stage.kind === "loading" || (stage.kind === "failed" && !stage.retryable) || busy || !!target?.problem} onClick={() => submit(true)} title={simple ? t("Listeye ekle, şimdi başlatma", "Add to the list, don't start now") : t("Seçilen kuyruğa ekle, şimdi başlatma", "Add to the selected queue, don't start now")}>
              <Clock3 aria-hidden /> {t("Sonra", "Later")}
            </Button>
            {!simple && <label htmlFor={ids.later} className="sr-only">{t("Kuyruk", "Queue")}</label>}
            {!simple && <select id={ids.later} value={later} onChange={(e) => setLater(Number(e.target.value))} className="h-8 max-w-32 rounded-r-lg border-l border-border bg-transparent px-2 text-xs outline-none focus-visible:ring-2 focus-visible:ring-ring">
              {userQueues.map((q) => (
                <option key={q.id} value={q.id}>{queueName(q)}</option>
              ))}
            </select>}
          </div>
          <Button
            ref={startRef}
            type="button"
            size="sm"
            className="px-4"
            disabled={stage.kind === "loading" || (stage.kind === "failed" && !stage.retryable) || busy || !!target?.problem || (when.kind !== "now" && !startAt)}
            onClick={() => submit(false)}
            title={startAt ? t(`Kuyruğa ekle, ${dayTime(startAt)} başlat (⌘↵)`, `Add to a queue, start ${dayTime(startAt)} (⌘↵)`) : t("Hemen başlat (⌘↵)", "Start now (⌘↵)")}
          >
            {busy ? <Loader2 className="animate-spin" aria-hidden /> : startAt ? <Clock3 aria-hidden /> : <ArrowRight aria-hidden />} {startAt ? t("Zamanla", "Schedule") : t("Başlat", "Start")}
          </Button>
        </footer>
      )}
    </Dialog>
  );
}
