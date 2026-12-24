import { useEffect, useId, useMemo, useRef, useState } from "react";
import { AnimatePresence, motion } from "motion/react";
import { Check as CheckIcon, Copy, Loader2, Pause, Save, ShieldCheck, ShieldX } from "lucide-react";
import { DownloadSettingsForm } from "@/components/DownloadDialogs";
import { FileGlyph, FolderField, Note, Pill, Row, Segmented, typeLabel } from "@/components/add/parts";
import { Button } from "@/components/ui/button";
import { Dialog, field } from "@/components/ui/dialog";
import { algoLabel, ALGOS, engine, errorText, type Check, type LogEntry, type Sum, type TimelineEvent } from "@/lib/engine";
import { canKeep, displayName, formatDate, hostOf, statusText, type Item } from "@/lib/view";
import { cn, formatBytes } from "@/lib/utils";
import { ServerPlace } from "@/components/ServerPlace";
import { locale, t } from "@/lib/i18n";

export type PropTab = "general" | "connection" | "checksum" | "history";

type Props = {
  item: Item;
  tab?: PropTab;
  /** Açılınca ad alanı seçili gelsin (Yeniden adlandır, F2). */
  focusName?: boolean;
  /** Açılınca yeni adres alanına odaklansın (İndirme adresini yenile). */
  focusLink?: boolean;
  onClose: () => void;
};

const TABS: { value: PropTab; label: string }[] = [
  { value: "general", label: t("Genel", "General") },
  { value: "connection", label: t("Bağlantı", "Connection") },
  { value: "checksum", label: t("Sağlama", "Checksum") },
  { value: "history", label: t("Geçmiş", "History") },
];

/** Olay günlüğündeki türlerin okunur adları. */
const KINDS: Record<string, string> = {
  added: t("Eklendi", "Added"),
  running: t("Başladı", "Started"),
  paused: t("Durdu", "Paused"),
  queued: t("Sıraya girdi", "Queued"),
  done: t("Bitti", "Finished"),
  failed: t("Başarısız oldu", "Failed"),
  restart: t("Baştan başlatıldı", "Restarted from the beginning"),
  needs_link: t("Bağlantının süresi doldu", "Link expired"),
  link: t("Yeni bağlantı verildi", "New link provided"),
  settings: t("Bağlantı ayarları değişti", "Connection settings changed"),
  mirror: t("Ayna", "Mirror"),
  server_limit: t("Sunucu sınırı öğrenildi", "Server limit detected"),
  reopened: t("Bağlantılar yenilendi", "Connections renewed"),
  moved: t("Taşındı", "Moved"),
  rename_pending: t("Yeni ad bitince uygulanacak", "New name will be applied when finished"),
  rename_failed: t("Yeni ad uygulanamadı", "Could not apply the new name"),
  checksum: t("Özet doğrulandı", "Checksum verified"),
  checksum_mismatch: t("Özet uyuşmuyor", "Checksum mismatch"),
  redownload: t("Yeniden indirme başladı", "Download started again"),
  replace_failed: t("Eski dosya değiştirilemedi", "Could not replace the old file"),
};

const time = new Intl.DateTimeFormat(locale(), { day: "numeric", month: "short", hour: "2-digit", minute: "2-digit", second: "2-digit" });

/** Son deneme: son "Başladı" (hemen başlatılan için "Eklendi") ve ondan sonraki sonuç. */
function lastAttempt(log: LogEntry[]): { at: number; result: string; tone: "good" | "warn" | "muted" } | null {
  const kinds = log.map((e) => e.kind);
  const start = Math.max(kinds.lastIndexOf("running"), kinds.lastIndexOf("added"));
  if (start < 0) return null;
  const end = log.slice(start + 1).find((e) => ["done", "failed", "paused", "queued", "needs_link"].includes(e.kind));
  if (!end) return log[start].kind === "added" ? null : { at: log[start].at, result: t("Sürüyor", "In progress"), tone: "muted" };
  const tone = end.kind === "done" ? "good" : end.kind === "failed" || end.kind === "needs_link" ? "warn" : "muted";
  return { at: log[start].at, result: end.detail && end.kind !== "done" ? `${KINDS[end.kind]}: ${end.detail}` : KINDS[end.kind], tone };
}

function CopyButton({ text, label }: { text: string; label: string }) {
  const [done, setDone] = useState(false);
  return (
    <button
      type="button"
      aria-label={label}
      title={label}
      onClick={() => {
        navigator.clipboard.writeText(text).then(() => {
          setDone(true);
          setTimeout(() => setDone(false), 1200);
        });
      }}
      className="grid size-7 shrink-0 place-items-center rounded-md text-muted-foreground transition-colors hover:bg-accent hover:text-foreground focus-visible:ring-2 focus-visible:ring-ring focus-visible:outline-none"
    >
      {done ? <CheckIcon className="size-3.5 text-success" /> : <Copy className="size-3.5" />}
    </button>
  );
}

/** İndirmenin özellikleri (B10): ad ve klasör, adres, bağlantı ayarları, özetler, geçmiş. */
export function PropertiesDialog({ item, tab: initial = "general", focusName, focusLink, onClose }: Props) {
  const [tab, setTab] = useState<PropTab>(initial);
  const [log, setLog] = useState<LogEntry[]>([]);
  const [timeline, setTimeline] = useState<TimelineEvent[]>([]);
  useEffect(() => {
    engine.history(item.id).then(setLog, () => setLog([]));
    engine.downloadTimeline(item.id).then(setTimeline, () => setTimeline([]));
  }, [item.id, item.updated_at, item.status]);
  const last = useMemo(() => lastAttempt(log), [log]);
  const name = displayName(item);
  const kind = typeLabel(null, name);
  const pct = item.size ? Math.min(100, (item.downloaded / item.size) * 100) : null;
  const mismatch = item.checks.some((c) => !c.ok);

  return (
    <Dialog title={t(`${name} — özellikler`, `${name} — properties`)} onClose={onClose} bare className="max-w-2xl p-0">
      <header className="flex items-start gap-4 border-b border-border px-6 pt-6 pb-5">
        <FileGlyph category={item.category} />
        <div className="min-w-0 flex-1 pr-8">
          <p className="truncate text-15 font-semibold tracking-tight" title={name}>{name}</p>
          <p className={cn("mt-0.5 truncate text-xs", item.status === "failed" ? "text-destructive" : "text-muted-foreground")}>{statusText(item)}</p>
          <div className="mt-2 flex flex-wrap gap-1.5">
            {item.size !== null && <Pill>{formatBytes(item.size)}</Pill>}
            {kind && <Pill>{kind}</Pill>}
            {item.checks.length > 0 && (mismatch ? <Pill tone="warn">{t("Özet uyuşmuyor", "Checksum mismatch")}</Pill> : <Pill tone="good">{t("Özet doğrulandı", "Checksum verified")}</Pill>)}
            {item.pending_name && <Pill tone="warn" title={item.pending_name}>{t("Bitince yeni ad", "Renamed when finished")}</Pill>}
            {item.replaces && <Pill>{t("Eski dosyanın yerine geçecek", "Will replace the old file")}</Pill>}
          </div>
          {pct !== null && item.status !== "done" && (
            <div className="mt-3 h-1 overflow-hidden rounded-full bg-muted" role="progressbar" aria-label={t("İlerleme", "Progress")} aria-valuemin={0} aria-valuemax={100} aria-valuenow={Math.round(pct)}>
              <motion.div className={cn("h-full rounded-full", item.status === "running" ? "bg-primary" : "bg-muted-foreground")} animate={{ width: `${pct}%` }} transition={{ type: "spring", stiffness: 120, damping: 24 }} />
            </div>
          )}
        </div>
      </header>

      <div className="px-6 pt-4">
        <Segmented label={t("Bölüm", "Section")} value={tab} options={item.settings.gallery ? TABS.filter((x) => x.value === "general" || x.value === "history") : TABS} onChange={setTab} />
      </div>

      <div className="min-h-[19rem] px-6 pt-4 pb-6">
        <AnimatePresence mode="wait" initial={false}>
          <motion.div key={tab} initial={{ opacity: 0, y: 4 }} animate={{ opacity: 1, y: 0 }} exit={{ opacity: 0, y: -4 }} transition={{ duration: 0.14 }}>
            {tab === "general" && <General item={item} last={last} focusName={focusName} focusLink={focusLink} onClose={onClose} />}
            {tab === "connection" && <Connection item={item} />}
            {tab === "checksum" && <Checksums item={item} />}
            {tab === "history" && <History timeline={timeline} />}
          </motion.div>
        </AnimatePresence>
      </div>
    </Dialog>
  );
}

function General({ item, last, focusName, focusLink, onClose }: { item: Item; last: ReturnType<typeof lastAttempt>; focusName?: boolean; focusLink?: boolean; onClose: () => void }) {
  const current = displayName(item);
  const [name, setName] = useState(item.pending_name ?? current);
  const [dir, setDir] = useState(item.dir);
  const [recent, setRecent] = useState<string[]>([]);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [info, setInfo] = useState<string | null>(null);
  const [link, setLink] = useState("");
  const [linkBusy, setLinkBusy] = useState(false);
  const [linkError, setLinkError] = useState<string | null>(null);
  const nameRef = useRef<HTMLInputElement>(null);
  const linkRef = useRef<HTMLInputElement>(null);
  const ids = { name: useId(), dir: useId(), url: useId(), link: useId() };
  const running = item.status === "running";
  // Galeri bir dosya değil: adresi yenilenmez, yeniden taranır.
  const stopped = item.status !== "running" && item.status !== "done" && !item.settings.gallery;

  useEffect(() => {
    engine.recent().then((r) => setRecent(r.dirs), () => {});
  }, []);
  useEffect(() => {
    if (focusName && nameRef.current) {
      const el = nameRef.current;
      el.focus();
      // Uzantı dışındaki kısım seçilir.
      const dot = el.value.lastIndexOf(".");
      el.setSelectionRange(0, dot > 0 ? dot : el.value.length);
    } else if (focusLink) linkRef.current?.focus();
  }, [focusName, focusLink]);

  const nameChanged = name.trim() !== "" && name.trim() !== (item.pending_name ?? current);
  const dirChanged = dir !== item.dir;

  async function save(e: React.FormEvent) {
    e.preventDefault();
    if (!nameChanged && !dirChanged) return onClose();
    setBusy(true);
    setError(null);
    setInfo(null);
    try {
      const r = await engine.relocate(item.id, dirChanged ? dir : null, nameChanged ? name.trim() : null);
      if (r.pending_name) setInfo(t("İndirme sürüyor; yeni ad bitince uygulanacak.", "The download is in progress; the new name will be applied when it finishes."));
      else onClose();
    } catch (err) {
      setError(errorText(err));
    } finally {
      setBusy(false);
    }
  }

  async function submitLink(e: React.FormEvent) {
    e.preventDefault();
    setLinkError(null);
    setLinkBusy(true);
    try {
      await engine.refreshLink(item.id, link.trim());
      setLink("");
    } catch (err) {
      setLinkError(errorText(err));
    } finally {
      setLinkBusy(false);
    }
  }

  const facts: [string, React.ReactNode][] = [
    [t("Site", "Site"), hostOf(item.url)],
    [t("Sunucu", "Server"), <ServerPlace id={item.id} url={item.url} />],
    [t("Eklendi", "Added"), formatDate(item.created_at)],
    ...(item.finished_at ? ([[t("Bitti", "Finished"), formatDate(item.finished_at)]] as [string, string][]) : []),
  ];

  return (
    <div className="grid gap-4">
      <form onSubmit={save} className="grid gap-3">
        <Row label={t("Ad", "Name")} htmlFor={ids.name}>
          <input ref={nameRef} id={ids.name} className={field} value={name} spellCheck={false} onChange={(e) => setName(e.target.value)} />
        </Row>
        <Row label={t("Klasör", "Folder")} htmlFor={ids.dir}>
          {running ? (
            <p className="truncate rounded-lg border border-dashed border-border px-3 py-2 text-sm text-muted-foreground" title={item.dir}>
              {item.dir} <span className="block text-xs">{t("Sürerken klasör değişmez; durdurup taşıyabilirsiniz.", "The folder can't change while downloading; pause it to move it.")}</span>
            </p>
          ) : (
            <FolderField id={ids.dir} value={dir} recent={recent} onChange={setDir} />
          )}
        </Row>
        {running && nameChanged && <p className="text-xs text-muted-foreground">{t("Yeni ad indirme bitince uygulanır.", "The new name is applied when the download finishes.")}</p>}
        <div aria-live="polite" className="min-h-4 text-xs">
          {error && <span role="alert" className="text-destructive">{error}</span>}
          {info && <span className="text-muted-foreground">{info}</span>}
        </div>
        <div className="flex justify-end gap-2">
          <Button type="button" variant="ghost" onClick={onClose}>{t("Kapat", "Close")}</Button>
          <Button type="submit" disabled={busy || (!nameChanged && !dirChanged)}>
            {busy && <Loader2 className="animate-spin" aria-hidden />}
            {dirChanged ? t("Taşı", "Move") : t("Kaydet", "Save")}
          </Button>
        </div>
      </form>

      <div className="grid gap-2 border-t border-border pt-4">
        <Row label={t("Adres", "Address")} htmlFor={ids.url}>
          <div className="flex items-center gap-1">
            <input id={ids.url} readOnly className={cn(field, "font-mono text-xs text-muted-foreground")} value={item.url} />
            <CopyButton text={item.url} label={t("Adresi kopyala", "Copy address")} />
          </div>
        </Row>
        {stopped && (
          <form onSubmit={submitLink}>
            <Row label={t("Yenile", "Renew")} htmlFor={ids.link}>
              <div className="flex gap-2">
                <input ref={linkRef} id={ids.link} className={cn(field, "text-xs")} value={link} spellCheck={false} placeholder={t("Sayfadan yeniden alınan bağlantı", "Link copied again from the page")} onChange={(e) => setLink(e.target.value)} />
                <Button type="submit" variant="secondary" disabled={!link.trim() || linkBusy}>{linkBusy ? t("Denetleniyor…", "Checking…") : t("Doğrula", "Verify")}</Button>
              </div>
            </Row>
            <p className="mt-1 pl-[6.25rem] text-xs text-muted-foreground">{t("Aynı dosya olduğu denetlenir, sonra kaldığı yerden sürer.", "It's checked to be the same file, then resumes where it left off.")}</p>
            {linkError && <p role="alert" className="mt-1 pl-[6.25rem] text-xs text-destructive">{linkError}</p>}
          </form>
        )}
      </div>

      <dl className="grid grid-cols-[5.5rem_1fr] gap-x-3 gap-y-1.5 border-t border-border pt-4 text-13">
        {facts.map(([k, v]) => (
          <div key={k} className="contents">
            <dt className="text-muted-foreground">{k}</dt>
            <dd className="min-w-0 truncate select-text">{v}</dd>
          </div>
        ))}
        <dt className="text-muted-foreground">{t("Son deneme", "Last attempt")}</dt>
        <dd className="min-w-0">
          {last ? (
            <span className="flex items-center gap-2">
              <span className="text-muted-foreground tabular-nums">{time.format(last.at)}</span>
              <Pill tone={last.tone}>{last.result.length > 60 ? `${last.result.slice(0, 60)}…` : last.result}</Pill>
            </span>
          ) : (
            <span className="text-muted-foreground">{t("Henüz başlatılmadı", "Not started yet")}</span>
          )}
        </dd>
      </dl>
    </div>
  );
}

function Connection({ item }: { item: Item }) {
  if (item.status === "done") return <Note tone="info">{t("İndirme tamamlandı. Bağlantı ayarları yeniden indirirken de kullanılır; değiştirmek için önce yeniden indirmeyi başlatıp durdurun.", "Download completed. Connection settings are also used when downloading again; to change them, first start a redownload and pause it.")}</Note>;
  if (item.status === "running")
    return (
      <div className="grid justify-items-start gap-3">
        <Note tone="info">{t("Ayarlar indirme dururken değiştirilebilir. Durdurduğunuzda kaldığı yerden sürdürülür.", "Settings can be changed while the download is paused. When you pause it, it resumes where it left off.")}</Note>
        <div className="flex gap-1.5">
          <Button variant="secondary" size="sm" onClick={() => engine.pause(item.id)}><Pause aria-hidden /> {t("Durdur", "Pause")}</Button>
          {canKeep(item) && <Button variant="secondary" size="sm" onClick={() => engine.stopAndKeep(item.id)} title={t("Sonu olmayan akış: şimdiye kadar ineni dosya olarak saklar", "Endless stream: keeps what has been downloaded so far as a file")}><Save aria-hidden /> {t("Durdur ve sakla", "Stop and keep")}</Button>}
        </div>
      </div>
    );
  return <DownloadSettingsForm key={item.id} record={item} onSaved={() => {}} />;
}

function ChecksumRow({ c }: { c: Check }) {
  return (
    <li className="flex items-center gap-3 rounded-xl border border-border px-3 py-2">
      {c.ok ? <ShieldCheck className="size-4 shrink-0 text-success" aria-hidden /> : <ShieldX className="size-4 shrink-0 text-amber-500" aria-hidden />}
      <div className="min-w-0 flex-1">
        <p className="text-13">
          {algoLabel(c.algo)} <span className="text-muted-foreground">· {c.source === "server" ? t("sunucunun bildirdiği", "reported by the server") : t("sizin verdiğiniz", "provided by you")}</span>
        </p>
        <p className="truncate font-mono text-11 text-muted-foreground" title={c.expected}>{c.expected}</p>
      </div>
      <Pill tone={c.ok ? "good" : "warn"}>{c.ok ? t("Aynı", "Match") : t("Uyuşmuyor", "Mismatch")}</Pill>
    </li>
  );
}

function Checksums({ item }: { item: Item }) {
  const [sums, setSums] = useState<Sum[] | null>(null);
  const [busy, setBusy] = useState(false);
  const [value, setValue] = useState("");
  const [result, setResult] = useState<Check | null>(null);
  const [verifying, setVerifying] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const pasteId = useId();
  const ready = item.status === "done" && !item.missing;

  async function compute() {
    setBusy(true);
    setError(null);
    try {
      setSums(await engine.checksums(item.id, ALGOS.map((a) => a.id)));
    } catch (e) {
      setError(errorText(e));
    } finally {
      setBusy(false);
    }
  }

  async function verify(e: React.FormEvent) {
    e.preventDefault();
    setVerifying(true);
    setError(null);
    setResult(null);
    try {
      setResult(await engine.verify(item.id, value));
    } catch (err) {
      setError(errorText(err));
    } finally {
      setVerifying(false);
    }
  }

  if (!ready) return <Note tone="info">{item.status === "done" ? t("Dosya diskte yok; özet hesaplanamaz.", "The file is not on disk; the checksum can't be calculated.") : t("Özetler indirme bitince hesaplanır. Sunucu MD5, SHA-256 gibi bir özet bildirirse bitince kendiliğinden karşılaştırılır.", "Checksums are calculated when the download finishes. If the server reports a checksum such as MD5 or SHA-256, it is compared automatically when finished.")}</Note>;

  return (
    <div className="grid gap-4">
      {item.checks.length > 0 ? (
        <ul className="grid gap-1.5">
          {item.checks.map((c) => <ChecksumRow key={`${c.algo}-${c.source}`} c={c} />)}
        </ul>
      ) : (
        <p className="text-xs text-muted-foreground">{t("Sunucu bu dosya için özet bildirmedi. Sitede yayımlanan değeri aşağıya yapıştırarak doğrulayabilirsiniz.", "The server did not report a checksum for this file. You can verify it by pasting the value published on the site below.")}</p>
      )}
      {item.checks.some((c) => !c.ok && c.source === "server") && <Note>{t('Dosyanın özeti sunucunun bildirdiğiyle uyuşmuyor; dosya bozuk inmiş ya da sunucudaki değer eski olabilir. Sağ tıkta "Yeniden indir" ile eski dosya korunarak yeniden indirilir.', 'The file\'s checksum doesn\'t match the one reported by the server; the file may have downloaded corrupted, or the value on the server may be outdated. Use "Download again" in the right-click menu to download it again while keeping the old file.')}</Note>}

      <form onSubmit={verify} className="grid gap-1.5">
        <label htmlFor={pasteId} className="text-13 font-medium">{t("Yayımlanan özeti doğrula", "Verify a published checksum")}</label>
        <div className="flex gap-2">
          <input id={pasteId} className={cn(field, "font-mono text-xs")} value={value} spellCheck={false} placeholder={t("MD5, SHA-1, SHA-256, SHA-512 ya da CRC32 değeri", "MD5, SHA-1, SHA-256, SHA-512 or CRC32 value")} onChange={(e) => { setValue(e.target.value); setResult(null); }} />
          <Button type="submit" variant="secondary" disabled={!value.trim() || verifying}>
            {verifying && <Loader2 className="animate-spin" aria-hidden />}
            {t("Doğrula", "Verify")}
          </Button>
        </div>
        <div aria-live="polite">
          {result && (result.ok ? <Note tone="info">{t(`${algoLabel(result.algo)} aynı: dosya yayımlanan değerle birebir uyuşuyor.`, `${algoLabel(result.algo)} matches: the file is identical to the published value.`)}</Note> : <Note tone="error">{t(`${algoLabel(result.algo)} uyuşmuyor: dosya yayımlanandan farklı.`, `${algoLabel(result.algo)} doesn't match: the file differs from the published value.`)}</Note>)}
          {error && <p role="alert" className="text-xs text-destructive">{error}</p>}
        </div>
      </form>

      <div className="grid gap-2 border-t border-border pt-4">
        <div className="flex items-center">
          <p className="text-13 font-medium">{t("Dosyanın özetleri", "File checksums")}</p>
          <Button className="ml-auto" size="sm" variant="ghost" onClick={compute} disabled={busy}>
            {busy && <Loader2 className="animate-spin" aria-hidden />}
            {sums ? t("Yeniden hesapla", "Recalculate") : t("Hesapla", "Calculate")}
          </Button>
        </div>
        {sums && (
          <ul className="grid gap-1">
            {sums.map((s) => (
              <li key={s.algo} className="grid grid-cols-[4.5rem_1fr_auto] items-center gap-2">
                <span className="text-xs text-muted-foreground">{s.label}</span>
                <code className="truncate font-mono text-11 select-text" title={s.value}>{s.value}</code>
                <CopyButton text={s.value} label={t(`${s.label} değerini kopyala`, `Copy ${s.label} value`)} />
              </li>
            ))}
          </ul>
        )}
      </div>
    </div>
  );
}

function fmtDelta(ms: number | null): string | null {
  if (ms == null || ms <= 0) return null;
  if (ms < 1000) return `+${ms} ms`;
  const secs = ms / 1000;
  if (secs < 60) return `+${secs.toFixed(1)} s`;
  const mins = Math.floor(secs / 60);
  const rem = Math.round(secs % 60);
  return `+${mins}m ${rem}s`;
}

function History({ timeline }: { timeline: TimelineEvent[] }) {
  if (!timeline.length)
    return (
      <div className="grid justify-items-center gap-1 rounded-lg border border-dashed border-border px-4 py-6 text-center text-muted-foreground">
        <p className="text-sm font-medium text-foreground/80">{t("Henüz geçmiş kaydı yok", "No history entries yet")}</p>
        <p className="max-w-xs text-xs">{t("İndirme başladığında bağlantı denemeleri, yönlendirmeler, işlem hattı adımları ve durum değişiklikleri burada görünür.", "Connection attempts, redirects, pipeline actions, and status changes appear here once the download starts.")}</p>
      </div>
    );
  const list = [...timeline].reverse();
  return (
    <ol className="relative grid max-h-80 gap-0 overflow-y-auto pr-1">
      {list.map((e, i) => {
        const bad = e.tone === "warn";
        const good = e.tone === "good";
        const delta = fmtDelta(e.delta_ms);
        return (
          <li key={`${e.at}-${i}`} className="grid grid-cols-[7.5rem_1rem_1fr] gap-2 py-1.5">
            <span className="pt-px text-right text-11 text-muted-foreground tabular-nums">
              {time.format(e.at)}
              {delta && <span className="block text-[10px] opacity-70">{delta}</span>}
            </span>
            <span className="relative flex justify-center">
              <span className={cn("mt-1.5 size-1.5 rounded-full", bad ? "bg-amber-500" : good ? "bg-success" : "bg-muted-foreground/60")} aria-hidden />
              {i < list.length - 1 && <span className="absolute top-4 -bottom-3 w-px bg-border" aria-hidden />}
            </span>
            <span className="min-w-0 text-13">
              {KINDS[e.kind] ?? e.kind}
              {e.source === "pipeline" && (
                <span className="ml-1.5 rounded bg-primary/10 px-1 py-0.5 text-[10px] text-primary">
                  {t("kural", "rule")}
                </span>
              )}
              {e.detail && e.kind !== "added" && <span className="block truncate text-xs text-muted-foreground select-text" title={e.detail}>{e.detail}</span>}
            </span>
          </li>
        );
      })}
    </ol>
  );
}
