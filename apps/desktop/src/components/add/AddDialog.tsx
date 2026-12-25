import { useEffect, useId, useMemo, useRef, useState } from "react";
import { AnimatePresence, motion } from "motion/react";
import { ArrowRight, Braces, Check, ClipboardPaste, FileDown, History, KeyRound, Link2, Loader2, Upload } from "lucide-react";
import { Button } from "@/components/ui/button";
import { Dialog, field } from "@/components/ui/dialog";
import { engine, errorText, type AddSummary, type ImportedList, type ListEntry, type Queue, type Unsupported, type Wildcard } from "@/lib/engine";
import { cn } from "@/lib/utils";
import { isEn, locale, plural, t } from "@/lib/i18n";
import { queueName } from "@/lib/names";
import { dayTime, defaultTime, longWhen, scheduledQueue, whenDate, type When } from "@/lib/when";
import { FolderField, nameFromUrl, Note, Segmented } from "./parts";

export type AddTab = "links" | "template" | "file";

export interface AddDialogProps {
  queues: Queue[];
  /** Önceden doldurulacak metin (ör. bırakılan bağlantılar); yoksa pano denenir. */
  initialText?: string;
  initialList?: ImportedList;
  initialTab?: AddTab;
  /** Varsayılan "ne zaman": "now" ya da kuyruk kimliği. */
  initialWhen?: string;
  /** Tek bağlantı ve dosya bilgisi penceresi açık: o pencereye geçilir. */
  fileInfo: boolean;
  onSingle: (url: string, when: string) => void;
  onDone: (s: AddSummary) => void;
  onClose: () => void;
}

const MAX_ROWS = 300;

/** Şifresiz HTTP bağlantısı mı? Çekirdek bunları izin verilmedikçe reddeder (Ayarlar > Bağlantılar). */
const isPlainHttp = (u: string) => /^http:\/\//i.test(u);

function LinkRows({ urls, unsupported, checked, onToggle, httpOff }: { urls: string[]; unsupported: Unsupported[]; checked: Set<string>; onToggle: (u: string | null) => void; /** Şifresiz HTTP kapalı: bu satırlar işaretlenir. */ httpOff?: boolean }) {
  if (urls.length + unsupported.length === 0) return null;
  const all = urls.every((u) => checked.has(u));
  return (
    <div className="overflow-hidden rounded-xl border border-border">
      <div className="flex items-center gap-2 border-b border-border bg-muted/40 px-3 py-1.5 text-xs text-muted-foreground">
        <input type="checkbox" aria-label={t("Tümünü seç", "Select all")} checked={all} onChange={() => onToggle(null)} />
        <span className="tabular-nums">{t(`${checked.size} / ${urls.length} seçili`, `${checked.size} / ${urls.length} selected`)}</span>
        {unsupported.length > 0 && <span className="ml-auto">{t(`${unsupported.length} bağlantı eklenemez`, `${unsupported.length} ${plural(unsupported.length, "", "link", "links")} can't be added`)}</span>}
      </div>
      <ul className="max-h-56 overflow-y-auto py-1">
        {urls.slice(0, MAX_ROWS).map((u) => {
          const { name, host } = nameFromUrl(u);
          return (
            <li key={u}>
              <label className="flex cursor-default items-center gap-2.5 px-3 py-1 hover:bg-accent/50" title={u}>
                <input type="checkbox" checked={checked.has(u)} onChange={() => onToggle(u)} />
                <span className="min-w-0 truncate text-13">{name}</span>
                {httpOff && isPlainHttp(u) && <span className="ml-auto shrink-0 rounded-full bg-amber-500/10 px-1.5 text-11 text-amber-700 dark:text-amber-300">{t("şifresiz", "insecure")}</span>}
                <span className={cn("shrink-0 text-11 text-muted-foreground", !(httpOff && isPlainHttp(u)) && "ml-auto")}>{host}</span>
              </label>
            </li>
          );
        })}
        {urls.length > MAX_ROWS && <li className="px-3 py-1 text-xs text-muted-foreground">{t(`+${urls.length - MAX_ROWS} bağlantı daha`, `+${urls.length - MAX_ROWS} more ${plural(urls.length - MAX_ROWS, "", "link", "links")}`)}</li>}
        {unsupported.slice(0, 50).map((u) => (
          <li key={u.link} className="flex items-center gap-2.5 px-3 py-1 opacity-60" title={u.link}>
            <input type="checkbox" disabled aria-label={t("Eklenemez", "Can't be added")} />
            <span className="min-w-0 truncate font-mono text-12">{u.link}</span>
            <span className="ml-auto shrink-0 text-11 text-muted-foreground">{u.reason}</span>
          </li>
        ))}
      </ul>
    </div>
  );
}

/** Ekleme penceresi (A01, A02, A09, A11, A12): metinden bağlantılar, şablon, liste dosyası. */
export function AddDialog({ queues, initialText, initialList, initialTab, initialWhen, fileInfo, onSingle, onDone, onClose }: AddDialogProps) {
  const [tab, setTab] = useState<AddTab>(initialTab ?? (initialList ? "file" : "links"));
  const [text, setText] = useState(initialText ?? "");
  const [fromClipboard, setFromClipboard] = useState(false);
  const [found, setFound] = useState<{ links: string[]; unsupported: Unsupported[] }>({ links: [], unsupported: [] });
  const [checked, setChecked] = useState<Set<string>>(new Set());
  const [template, setTemplate] = useState("");
  const [wild, setWild] = useState<Wildcard>({ from: "1", to: "10", width: 0 });
  const [expanded, setExpanded] = useState<{ urls: string[]; error: string | null }>({ urls: [], error: null });
  const [list, setList] = useState<ImportedList | null>(initialList ?? null);
  const [listChecked, setListChecked] = useState<Set<string>>(new Set(initialList?.entries.map((e) => e.url)));
  const [recentUrls, setRecentUrls] = useState<string[]>([]);
  const [recentDirs, setRecentDirs] = useState<string[]>([]);
  const [dir, setDir] = useState("");
  /** "now", "tonight", "at" (saat kutusu `atTime`) ya da kuyruk kimliği ("Sonra: …"). */
  const [when, setWhen] = useState(initialWhen ?? "now");
  const [atTime, setAtTime] = useState(defaultTime);
  const [keepDup, setKeepDup] = useState(false);
  const [auth, setAuth] = useState<{ open: boolean; user: string; pass: string; saved: string | null }>({ open: false, user: "", pass: "", saved: null });
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  /** Şifresiz HTTP izni; bilinene dek null. */
  const [httpOk, setHttpOk] = useState<boolean | null>(null);
  const ids = { text: useId(), tpl: useId(), from: useId(), to: useId(), width: useId(), dir: useId(), when: useId(), time: useId(), dup: useId(), user: useId(), pass: useId() };
  const area = useRef<HTMLTextAreaElement>(null);
  const seen = useRef<string[]>([]);

  useEffect(() => {
    engine.recent().then((r) => {
      setRecentUrls(r.urls);
      setRecentDirs(r.dirs);
      if (r.dirs[0]) setDir((d) => d || r.dirs[0]);
    });
    engine.defaultDir().then((d) => setDir((cur) => cur || d));
    engine.getPreferences().then((p) => setHttpOk(p.allow_insecure_http)).catch(() => setHttpOk(null));
    if (!initialText && !initialList) {
      // Pencere kullanıcı isteğiyle açıldı: panodaki bağlantılar önerilir (A01).
      engine.clipboardLinks().then((x) => {
        if (x.links.length) {
          setText(x.links.join("\n"));
          setFromClipboard(true);
          requestAnimationFrame(() => area.current?.select());
        }
      });
    }
  }, [initialText, initialList]);

  // Metin değişince bağlantılar ayıklanır; yeni bulunanlar seçili gelir.
  useEffect(() => {
    const timer = setTimeout(() => {
      engine.extractLinks(text).then((x) => {
        const prev = seen.current;
        seen.current = x.links;
        setChecked((c) => new Set(x.links.filter((u) => c.has(u) || !prev.includes(u))));
        setFound(x);
      });
    }, 120);
    return () => clearTimeout(timer);
  }, [text]);

  const hasStar = template.includes("*");
  useEffect(() => {
    if (!template.trim()) return setExpanded({ urls: [], error: null });
    const timer = setTimeout(() => {
      engine
        .expandTemplate(template.trim(), hasStar ? wild : null)
        .then((urls) => setExpanded({ urls, error: null }))
        .catch((e) => setExpanded({ urls: [], error: errorText(e) }));
    }, 150);
    return () => clearTimeout(timer);
  }, [template, wild, hasStar]);

  const entries: ListEntry[] = useMemo(() => {
    if (tab === "links") return found.links.filter((u) => checked.has(u)).map((url) => ({ url }));
    if (tab === "template") return expanded.urls.map((url) => ({ url }));
    return (list?.entries ?? []).filter((e) => listChecked.has(e.url));
  }, [tab, found, checked, expanded, list, listChecked]);

  // Şifresiz HTTP kapalıyken bu bağlantılar eklenmez; eklemeden önce söylenir, ekleme dışı bırakılır.
  // Site kuralı izin veren adresler (genel ayar kapalıyken de) engellenmez.
  const httpOff = httpOk === false;
  const [siteAllowed, setSiteAllowed] = useState<Set<string>>(new Set());
  const plainKey = httpOff ? entries.filter((e) => isPlainHttp(e.url)).map((e) => e.url).join("\n") : "";
  useEffect(() => {
    const plain = plainKey ? plainKey.split("\n") : [];
    if (!plain.length) return setSiteAllowed(new Set());
    let live = true;
    engine
      .httpAllowed(plain)
      .then((ok) => live && setSiteAllowed(new Set(plain.filter((_, i) => ok[i]))))
      .catch(() => {});
    return () => {
      live = false;
    };
  }, [plainKey]);
  const blocked = httpOff ? entries.filter((e) => isPlainHttp(e.url) && !siteAllowed.has(e.url)) : [];
  const addable = blocked.length ? entries.filter((e) => !isPlainHttp(e.url)) : entries;

  const single = tab === "links" && entries.length === 1 && fileInfo;

  /** Yalnızca engellenen bağlantıların sitelerine izin (site kuralı); genel ayar kapalı kalır. */
  async function allowSites() {
    const hosts = [...new Set(blocked.map((e) => { try { return new URL(e.url).hostname; } catch { return ""; } }).filter(Boolean))];
    try {
      for (const h of hosts) await engine.allowHttpSite(h);
      const plain = blocked.map((e) => e.url);
      const ok = await engine.httpAllowed(plain);
      setSiteAllowed((prev) => new Set([...prev, ...plain.filter((_, i) => ok[i])]));
    } catch (e) {
      setError(errorText(e));
    }
  }

  async function allowHttp() {
    try {
      const p = await engine.getPreferences();
      await engine.setPreferences({ ...p, allow_insecure_http: true });
      setHttpOk(true);
    } catch (e) {
      setError(errorText(e));
    }
  }

  function toggle(set: Set<string>, all: string[], u: string | null) {
    if (u === null) return all.every((x) => set.has(x)) ? new Set<string>() : new Set(all);
    const n = new Set(set);
    if (n.has(u)) n.delete(u);
    else n.add(u);
    return n;
  }

  async function importFile() {
    setError(null);
    try {
      const l = await engine.importList();
      if (l) {
        setList(l);
        setListChecked(new Set(l.entries.map((e) => e.url)));
      }
    } catch (e) {
      setError(errorText(e));
    }
  }

  async function saveAuth() {
    const first = entries[0]?.url;
    if (!first) return;
    try {
      const l = await engine.saveLogin(first, auth.user, auth.pass);
      setAuth({ open: false, user: "", pass: "", saved: `${l.user} · ${new URL(l.origin).host}` });
    } catch (e) {
      setError(errorText(e));
    }
  }

  async function submit(e: React.FormEvent) {
    e.preventDefault();
    if (!addable.length) return;
    // Tek bağlantıda dosya bilgisi penceresi kendi "Ne zaman"ını sorar; ona yalnızca kuyruk geçer.
    if (single) return onSingle(entries[0].url, /^\d+$/.test(when) ? when : "now");
    if (timed === null && (when === "tonight" || when === "at")) return;
    setBusy(true);
    setError(null);
    try {
      // "Bu gece" / "Saat seç…": o saate kurulu kuyruğa eklenir, kuyruk zamanı gelince başlar.
      const queueId = timed ? (await scheduledQueue(queues, timed)).id : when === "now" ? null : Number(when);
      const s = await engine.addMany(addable, { dir: dir || null, queue_id: queueId, start: when === "now", keep_duplicates: keepDup });
      if (tab === "links" && addable.length <= 3) for (const x of addable) await engine.rememberRecent(x.url, null);
      onDone(s);
    } catch (err) {
      setError(errorText(err));
      setBusy(false);
    }
  }

  const userQueues = queues.filter((q) => q.kind !== "sync");
  const timedWhen: When | null = when === "tonight" ? { kind: "tonight" } : when === "at" ? { kind: "at", time: atTime } : null;
  const timed = timedWhen ? whenDate(timedWhen) : null;
  const count = addable.length;
  const preview = expanded.urls.length > 4 ? [...expanded.urls.slice(0, 3), "…", expanded.urls[expanded.urls.length - 1]] : expanded.urls;

  return (
    <Dialog title={t("Bağlantı ekle", "Add link")} onClose={onClose} bare className="max-w-[40rem] p-0">
      <form onSubmit={submit}>
        <div className="flex items-center gap-3 px-6 pt-5 pb-4">
          <h2 className="text-17 font-semibold tracking-tight" aria-hidden>{t("Ekle", "Add")}</h2>
          <Segmented
            label={t("Ekleme biçimi", "Add method")}
            value={tab}
            onChange={setTab}
            options={[
              { value: "links", label: <><Link2 aria-hidden /> {t("Bağlantılar", "Links")}</> },
              { value: "template", label: <><Braces aria-hidden /> {t("Şablon", "Template")}</> },
              { value: "file", label: <><FileDown aria-hidden /> {t("Liste dosyası", "List file")}</> },
            ]}
          />
        </div>

        <div className="grid gap-3 px-6 pb-5">
          <AnimatePresence mode="wait" initial={false}>
            <motion.div key={tab} initial={{ opacity: 0, y: 4 }} animate={{ opacity: 1, y: 0 }} exit={{ opacity: 0, y: -4 }} transition={{ duration: 0.14 }} className="grid gap-3">
              {tab === "links" && (
                <>
                  <div className="relative">
                    <label htmlFor={ids.text} className="sr-only">{t("Bağlantılar", "Links")}</label>
                    <textarea
                      id={ids.text}
                      ref={area}
                      autoFocus
                      value={text}
                      onChange={(e) => (setText(e.target.value), setFromClipboard(false))}
                      spellCheck={false}
                      rows={5}
                      placeholder={t("Bağlantıları yapıştırın ya da buraya bırakın.\nDüz liste, forum iletisi, HTML — içindeki adresler bulunur.", "Paste links or drop them here.\nPlain list, forum post, HTML — addresses inside are found.")}
                      className="block w-full resize-none rounded-xl border border-border bg-muted/30 px-4 py-3 font-mono text-12h leading-relaxed outline-none placeholder:font-sans placeholder:text-13 focus-visible:border-primary/50 focus-visible:bg-background focus-visible:ring-4 focus-visible:ring-ring/25"
                    />
                    {fromClipboard && (
                      <span className="pointer-events-none absolute right-3 bottom-3 inline-flex items-center gap-1 rounded-full bg-background/90 px-2 py-0.5 text-11 text-muted-foreground ring-1 ring-border">
                        <ClipboardPaste className="size-3" aria-hidden /> {t("Panodan", "From clipboard")}
                      </span>
                    )}
                  </div>
                  {!text.trim() && recentUrls.length > 0 && (
                    <div className="grid gap-1">
                      <p className="flex items-center gap-1.5 text-11 font-medium tracking-wide text-muted-foreground uppercase"><History className="size-3" aria-hidden /> {t("Son eklenenler", "Recently added")}</p>
                      <ul className="grid">
                        {recentUrls.slice(0, 5).map((u) => (
                          <li key={u}>
                            <button type="button" onClick={() => setText(u)} title={u} className="flex w-full items-center gap-2 rounded-lg px-2 py-1 text-left text-13 hover:bg-accent/60">
                              <span className="truncate">{nameFromUrl(u).name}</span>
                              <span className="ml-auto shrink-0 text-11 text-muted-foreground">{nameFromUrl(u).host}</span>
                            </button>
                          </li>
                        ))}
                      </ul>
                    </div>
                  )}
                  {(found.links.length > 1 || found.unsupported.length > 0) && <LinkRows urls={found.links} unsupported={found.unsupported} checked={checked} httpOff={httpOff} onToggle={(u) => setChecked((c) => toggle(c, found.links, u))} />}
                </>
              )}

              {tab === "template" && (
                <>
                  <div>
                    <label htmlFor={ids.tpl} className="mb-1.5 block text-13 text-muted-foreground">{t("Adres şablonu", "URL template")}</label>
                    <input id={ids.tpl} autoFocus spellCheck={false} className={cn(field, "h-10 rounded-xl font-mono text-12h")} value={template} onChange={(e) => setTemplate(e.target.value)} placeholder="https://site.com/galeri/foto[001-120].jpg" />
                    <p className="mt-1.5 text-xs text-muted-foreground">
                      {isEn() ? (
                        <><code className="font-mono">[1-10]</code> number, <code className="font-mono">[001-120]</code> zero-padded, <code className="font-mono">[a-z]</code> letter range; for <code className="font-mono">*</code> give the range below.</>
                      ) : (
                        <><code className="font-mono">[1-10]</code> sayı, <code className="font-mono">[001-120]</code> sıfır dolgulu, <code className="font-mono">[a-z]</code> harf aralığı; <code className="font-mono">*</code> için aralığı aşağıda ver.</>
                      )}
                    </p>
                  </div>
                  <AnimatePresence initial={false}>
                    {hasStar && (
                      <motion.div initial={{ opacity: 0, height: 0 }} animate={{ opacity: 1, height: "auto" }} exit={{ opacity: 0, height: 0 }} className="flex items-end gap-2 overflow-hidden">
                        {([["from", t("Başlangıç", "From")], ["to", t("Bitiş", "To")]] as const).map(([k, l]) => (
                          <div key={k} className="w-28">
                            <label htmlFor={ids[k]} className="mb-1 block text-xs text-muted-foreground">{l}</label>
                            <input id={ids[k]} className={cn(field, "rounded-lg font-mono")} value={wild[k]} onChange={(e) => setWild({ ...wild, [k]: e.target.value })} />
                          </div>
                        ))}
                        <div className="w-28">
                          <label htmlFor={ids.width} className="mb-1 block text-xs text-muted-foreground">{t("Basamak", "Digits")}</label>
                          <input id={ids.width} type="number" min={0} max={12} className={cn(field, "rounded-lg")} value={wild.width} onChange={(e) => setWild({ ...wild, width: Math.max(0, Math.min(12, Number(e.target.value) || 0)) })} />
                        </div>
                      </motion.div>
                    )}
                  </AnimatePresence>
                  {expanded.error && template.trim() && <Note tone="error">{expanded.error}</Note>}
                  {expanded.urls.length > 0 && (
                    <div className="rounded-xl border border-border bg-muted/30 px-4 py-3">
                      <p className="mb-1.5 text-13">
                        <motion.span key={expanded.urls.length} initial={{ opacity: 0.4 }} animate={{ opacity: 1 }} className="text-22 font-semibold tracking-tight tabular-nums">{expanded.urls.length.toLocaleString(locale())}</motion.span>
                        <span className="ml-1.5 text-muted-foreground">{plural(expanded.urls.length, "adres", "address", "addresses")}</span>
                      </p>
                      <ul className="grid gap-0.5 font-mono text-11h text-muted-foreground">
                        {preview.map((u, i) => (
                          <li key={`${u}${i}`} className="truncate">{u}</li>
                        ))}
                      </ul>
                    </div>
                  )}
                </>
              )}

              {tab === "file" && (
                <>
                  {!list ? (
                    <button
                      type="button"
                      onClick={importFile}
                      className="group grid place-items-center gap-2 rounded-xl border border-dashed border-border px-6 py-10 text-center transition-colors hover:border-primary/50 hover:bg-primary/5 focus-visible:ring-2 focus-visible:ring-ring focus-visible:outline-none"
                    >
                      <span className="grid size-11 place-items-center rounded-2xl bg-muted text-muted-foreground transition-colors group-hover:bg-primary/10 group-hover:text-primary"><Upload className="size-5" aria-hidden /></span>
                      <span className="text-sm font-medium">{t("Liste dosyası seç", "Choose a list file")}</span>
                      <span className="text-xs text-muted-foreground">{isEn() ? <>IDM <code>.ef2</code> or a <code>.txt</code> with one address per line · you can also drop it on the window</> : <>IDM <code>.ef2</code> ya da her satırda bir adres olan <code>.txt</code> · pencereye de bırakabilirsiniz</>}</span>
                    </button>
                  ) : (
                    <>
                      <LinkRows urls={list.entries.map((e) => e.url)} unsupported={list.unsupported} checked={listChecked} httpOff={httpOff} onToggle={(u) => setListChecked((c) => toggle(c, list.entries.map((e) => e.url), u))} />
                      <button type="button" onClick={importFile} className="w-fit text-xs text-muted-foreground hover:text-foreground">{t("Başka dosya seç", "Choose another file")}</button>
                    </>
                  )}
                </>
              )}
            </motion.div>
          </AnimatePresence>

          {/* Site girişi (A11): şablon ve toplu eklemelerde parola isteyen siteler için. */}
          {!single && count > 0 && (
            <div>
              {auth.saved ? (
                <p className="flex items-center gap-1.5 text-xs text-muted-foreground"><Check className="size-3.5 text-success" aria-hidden /> {t("Giriş kaydedildi:", "Sign-in saved:")} {auth.saved}</p>
              ) : !auth.open ? (
                <button type="button" onClick={() => setAuth({ ...auth, open: true })} className="flex items-center gap-1.5 text-xs text-muted-foreground hover:text-foreground">
                  <KeyRound className="size-3.5" aria-hidden /> {t("Site giriş istiyor mu?", "Does the site require sign-in?")}
                </button>
              ) : (
                <div className="grid grid-cols-[1fr_1fr_auto] items-end gap-2">
                  <div>
                    <label htmlFor={ids.user} className="mb-1 block text-xs text-muted-foreground">{t("Kullanıcı", "Username")}</label>
                    <input id={ids.user} className={cn(field, "rounded-lg")} autoComplete="username" value={auth.user} onChange={(e) => setAuth({ ...auth, user: e.target.value })} />
                  </div>
                  <div>
                    <label htmlFor={ids.pass} className="mb-1 block text-xs text-muted-foreground">{t("Parola", "Password")}</label>
                    <input id={ids.pass} type="password" className={cn(field, "rounded-lg")} autoComplete="current-password" value={auth.pass} onChange={(e) => setAuth({ ...auth, pass: e.target.value })} />
                  </div>
                  <Button type="button" variant="secondary" disabled={!auth.user.trim() || !auth.pass} onClick={saveAuth}>{t("Kaydet", "Save")}</Button>
                  <p className="col-span-3 text-11 text-muted-foreground">{t(`Anahtar Zinciri'nde saklanır; yalnızca ${nameFromUrl(entries[0].url).host} sitesine HTTPS ile gönderilir.`, `Stored in Keychain; sent only to ${nameFromUrl(entries[0].url).host} over HTTPS.`)}</p>
                </div>
              )}
            </div>
          )}

          {blocked.length > 0 && (
            <div className="flex items-center gap-3 rounded-lg bg-amber-500/10 px-3 py-2 text-xs leading-relaxed text-amber-700 dark:text-amber-300" role="status">
              <span className="min-w-0">
                {blocked.length === entries.length
                  ? t(`${blocked.length === 1 ? "Bu bağlantı" : `${blocked.length} bağlantının hepsi`} şifresiz (http://). Şifresiz bağlantılar kapalı olduğu için eklenemez.`, `${blocked.length === 1 ? "This link is" : `All ${blocked.length} links are`} insecure (http://). Insecure links are off, so they can't be added.`)
                  : t(`${blocked.length} bağlantı şifresiz (http://); şifresiz bağlantılar kapalı olduğu için eklenmeyecek.`, `${blocked.length} insecure (http://) ${plural(blocked.length, "", "link", "links")} won't be added because insecure links are off.`)}
              </span>
              <span className="ml-auto flex shrink-0 gap-1.5">
                <Button type="button" size="sm" variant="secondary" onClick={allowSites} title={t("Yalnızca bu bağlantıların sitelerine izin verilir; Ayarlar > Bağlantılar'daki site kuralından geri alabilirsiniz.", "Only these links' sites are allowed; undo it in the site rule under Settings > Connections.")}>
                  {new Set(blocked.map((e) => { try { return new URL(e.url).hostname; } catch { return e.url; } })).size === 1 ? t("Bu siteye izin ver", "Allow this site") : t("Bu sitelere izin ver", "Allow these sites")}
                </Button>
                <Button type="button" size="sm" variant="ghost" onClick={allowHttp} title={t("Ayarlar > Bağlantılar ve site kuralları'ndan yeniden kapatabilirsiniz.", "You can turn it off again in Settings > Connections & site rules.")}>
                  {t("Hepsine izin ver", "Allow all")}
                </Button>
              </span>
            </div>
          )}
          {error && <Note tone="error">{error}</Note>}
        </div>

        <footer className="sticky bottom-0 z-10 grid gap-3 rounded-b-2xl border-t border-border bg-[color-mix(in_oklab,var(--color-muted)_40%,var(--color-background))] px-6 py-4">
          {!single && (
            <div className="grid grid-cols-[1fr_auto] items-center gap-2">
              <label htmlFor={ids.dir} className="sr-only">{t("Klasör", "Folder")}</label>
              <FolderField id={ids.dir} value={dir} recent={recentDirs} onChange={setDir} />
              <label htmlFor={ids.when} className="sr-only">{t("Ne zaman", "When")}</label>
              <select id={ids.when} value={when} onChange={(e) => setWhen(e.target.value)} className="h-9 rounded-lg border border-border bg-background px-2.5 text-sm outline-none focus-visible:ring-2 focus-visible:ring-ring">
                <option value="now">{t("Hemen başlat", "Start now")}</option>
                <option value="tonight">{t("Bu gece (02:00)", "Tonight (02:00)")}</option>
                <option value="at">{t("Saat seç…", "Pick a time…")}</option>
                <optgroup label={t("Kuyrukta beklesin", "Wait in a queue")}>
                  {userQueues.map((q) => (
                    <option key={q.id} value={q.id}>{t("Sonra:", "Later:")} {queueName(q)}</option>
                  ))}
                </optgroup>
              </select>
            </div>
          )}
          {!single && (when === "tonight" || when === "at") && (
            <div className="flex flex-wrap items-center gap-2 text-xs text-muted-foreground" aria-live="polite">
              {when === "at" && (
                <>
                  <label htmlFor={ids.time} className="sr-only">{t("Başlama saati", "Start time")}</label>
                  <input id={ids.time} type="time" required value={atTime} onChange={(e) => setAtTime(e.target.value)} className="h-8 rounded-lg border border-border bg-background px-2 text-sm text-foreground tabular-nums outline-none focus-visible:ring-2 focus-visible:ring-ring" />
                </>
              )}
              {timed ? (
                <span>
                  <span className="font-medium text-foreground" title={longWhen(timed)}>{t(`Başlama: ${dayTime(timed)}.`, `Starts ${dayTime(timed)}.`)}</span>{" "}
                  {t("Mac o saatte açık ve uyanık olmalı; Akış açık kalmalı.", "Your Mac must be on and awake then, with Akış open.")}
                </span>
              ) : (
                <span>{t("Saati 21:30 gibi yazın.", "Enter a time like 21:30.")}</span>
              )}
            </div>
          )}
          <div className="flex items-center gap-3">
            {!single && count > 1 && (
              <label htmlFor={ids.dup} className="flex items-center gap-2 text-xs text-muted-foreground">
                <input id={ids.dup} type="checkbox" checked={keepDup} onChange={(e) => setKeepDup(e.target.checked)} />
                {t("Listede olanları da ekle", "Add ones already in the list")}
              </label>
            )}
            <Button type="button" variant="ghost" className="ml-auto" onClick={onClose}>{t("Vazgeç", "Cancel")}</Button>
            <Button type="submit" disabled={!count || busy || (!single && (when === "tonight" || when === "at") && !timed)} className="min-w-32">
              {busy ? <Loader2 className="animate-spin" aria-hidden /> : <ArrowRight aria-hidden />}
              {single ? t("Devam", "Continue") : count > 1 ? t(`${count.toLocaleString(locale())} indirme ekle`, `Add ${count.toLocaleString(locale())} downloads`) : t("Ekle", "Add")}
            </Button>
          </div>
        </footer>
      </form>
    </Dialog>
  );
}
