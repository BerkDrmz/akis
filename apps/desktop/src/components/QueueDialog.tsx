import { useEffect, useId, useState } from "react";
import { Button } from "@/components/ui/button";
import { Dialog, field } from "@/components/ui/dialog";
import { emptySchedule, engine, errorText, type AfterQueue, type Queue, type Repeat, type Schedule, type Trigger } from "@/lib/engine";
import { cn } from "@/lib/utils";
import { t, locale } from "@/lib/i18n";

const DAYS = [t("Pzt", "Mon"), t("Sal", "Tue"), t("Çar", "Wed"), t("Per", "Thu"), t("Cum", "Fri"), t("Cmt", "Sat"), t("Paz", "Sun")];
const DAY_NAMES = [t("Pazartesi", "Monday"), t("Salı", "Tuesday"), t("Çarşamba", "Wednesday"), t("Perşembe", "Thursday"), t("Cuma", "Friday"), t("Cumartesi", "Saturday"), t("Pazar", "Sunday")];

const pad = (n: number) => String(n).padStart(2, "0");
const toClock = (m: number) => `${pad(Math.floor(m / 60))}:${pad(m % 60)}`;
const fromClock = (s: string) => {
  const [h, m] = s.split(":").map(Number);
  return Number.isFinite(h) && Number.isFinite(m) ? h * 60 + m : 0;
};
const today = () => {
  const d = new Date();
  return `${d.getFullYear()}-${pad(d.getMonth() + 1)}-${pad(d.getDate())}`;
};

/** "Pzt 7 Ara 03:00" gibi kısa yerel zaman. */
export function whenText(ms: number | null) {
  if (ms === null) return null;
  const d = new Date(ms);
  return d.toLocaleString(locale(), { weekday: "short", day: "numeric", month: "short", hour: "2-digit", minute: "2-digit" });
}

const AFTER: { kind: AfterQueue["kind"]; label: string }[] = [
  { kind: "nothing", label: t("Hiçbir şey yapma", "Do nothing") },
  { kind: "open", label: t("Bir dosya aç", "Open a file") },
  { kind: "quit", label: t("Akış'tan çık", "Quit Akış") },
  { kind: "sleep", label: t("Bilgisayarı uyut", "Put the computer to sleep") },
  { kind: "hibernate", label: t("Hazırda beklet", "Hibernate") },
  { kind: "shutdown", label: t("Bilgisayarı kapat", "Shut down the computer") },
];

function TriggerEditor({ label, value, fallback, onChange }: { label: string; value: Trigger | null; fallback: number; onChange: (t: Trigger | null) => void }) {
  const ids = { on: useId(), time: useId(), repeat: useId(), date: useId() };
  const trig = value;
  const setRepeat = (kind: Repeat["kind"]) => {
    if (!trig) return;
    const repeat: Repeat = kind === "once" ? { kind, date: today() } : kind === "days" ? { kind, days: [1, 2, 3, 4, 5] } : { kind };
    onChange({ ...trig, repeat });
  };
  return (
    <fieldset className="grid gap-2 rounded-md border border-border p-3">
      <legend className="sr-only">{label}</legend>
      <div className="flex flex-wrap items-center gap-2">
        <label htmlFor={ids.on} className="flex items-center gap-2 text-sm">
          <input id={ids.on} type="checkbox" checked={!!trig} onChange={(e) => onChange(e.target.checked ? { at: fallback, repeat: { kind: "daily" } } : null)} />
          {label}
        </label>
        {trig && (
          <>
            <label htmlFor={ids.time} className="sr-only">{t(`${label} saati`, `${label} time`)}</label>
            <input id={ids.time} type="time" className={cn(field, "h-8 w-28 text-xs")} value={toClock(trig.at)} onChange={(e) => onChange({ ...trig, at: fromClock(e.target.value) })} />
            <label htmlFor={ids.repeat} className="sr-only">{t(`${label} tekrarı`, `${label} repeat`)}</label>
            <select id={ids.repeat} className={cn(field, "h-8 w-auto text-xs")} value={trig.repeat.kind} onChange={(e) => setRepeat(e.target.value as Repeat["kind"])}>
              <option value="daily">{t("Her gün", "Every day")}</option>
              <option value="days">{t("Seçili günler", "Selected days")}</option>
              <option value="once">{t("Bir kez", "Once")}</option>
            </select>
          </>
        )}
      </div>
      {trig?.repeat.kind === "once" && (
        <div className="flex items-center gap-2">
          <label htmlFor={ids.date} className="text-xs text-muted-foreground">{t("Tarih", "Date")}</label>
          <input id={ids.date} type="date" className={cn(field, "h-8 w-40 text-xs")} value={trig.repeat.date} onChange={(e) => onChange({ ...trig, repeat: { kind: "once", date: e.target.value } })} />
        </div>
      )}
      {trig?.repeat.kind === "days" && (
        <div role="group" aria-label={t(`${label} günleri`, `${label} days`)} className="flex flex-wrap gap-1">
          {DAYS.map((d, i) => {
            const day = i + 1;
            const days = trig.repeat.kind === "days" ? trig.repeat.days : [];
            const on = days.includes(day);
            return (
              <button
                key={d}
                type="button"
                aria-pressed={on}
                aria-label={DAY_NAMES[i]}
                className={cn("h-7 min-w-10 rounded-md border px-2 text-xs", on ? "border-primary bg-primary text-primary-foreground" : "border-border hover:bg-accent")}
                onClick={() => onChange({ ...trig, repeat: { kind: "days", days: on ? days.filter((x) => x !== day) : [...days, day].sort() } })}
              >
                {d}
              </button>
            );
          })}
        </div>
      )}
    </fieldset>
  );
}

/** Kuyruk: ad, aynı anda indirme (E01, E06) ve zamanlama (E03–E05). */
export function QueueDialog({ queue, onClose }: { queue: Queue | null; onClose: () => void }) {
  const [name, setName] = useState(queue?.name ?? "");
  const [max, setMax] = useState(String(queue?.max_active ?? 3));
  const [s, setS] = useState<Schedule>(queue?.schedule ?? emptySchedule());
  const [hibernate, setHibernate] = useState(false);
  const [wakePlan, setWakePlan] = useState<{ when: string; requires_elevation: boolean } | null>(null);
  const [ownWakes, setOwnWakes] = useState<string[]>([]);
  const [wakeBusy, setWakeBusy] = useState(false);
  const [wakeError, setWakeError] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);
  const ids = { name: useId(), max: useId(), launch: useId(), retries: useId(), awake: useId(), after: useId(), path: useId() };
  useEffect(() => {
    engine.canHibernate().then(setHibernate);
    if (queue?.next_start != null) {
      // Başlamadan 1 dakika önce uyandırılır (wake.rs ile aynı).
      const secs = Math.floor(queue.next_start / 1000) - 60;
      void import("@/lib/engineExtra").then(async (m) => {
        try {
          const p = await m.powerApi.planWake(secs);
          setWakePlan({ when: p.args[p.args.length - 1] ?? "", requires_elevation: p.requires_elevation });
          setOwnWakes(await m.powerApi.ownWakes());
        } catch {
          setWakePlan(null);
        }
      });
    }
  }, [queue?.next_start]);

  async function wake(arm: boolean) {
    if (queue?.next_start == null) return;
    setWakeBusy(true);
    setWakeError(null);
    try {
      const m = await import("@/lib/engineExtra");
      setOwnWakes(arm ? await m.powerApi.scheduleWake(queue.next_start) : await m.powerApi.cancelWakes());
    } catch (err) {
      setWakeError(errorText(err));
    } finally {
      setWakeBusy(false);
    }
  }

  async function save(e: React.FormEvent) {
    e.preventDefault();
    setError(null);
    const n = Math.min(32, Math.max(1, Number(max) || 1));
    try {
      const q = queue ? await engine.updateQueue(queue.id, name, n) : await engine.createQueue(name, n);
      await engine.setQueueSchedule(q.id, s);
      onClose();
    } catch (err) {
      setError(errorText(err));
    }
  }

  async function remove() {
    if (!queue) return;
    try {
      await engine.deleteQueue(queue.id);
      onClose();
    } catch (err) {
      setError(errorText(err));
    }
  }

  const after = s.when_done;
  const countdown = after.kind === "quit" || after.kind === "sleep" || after.kind === "hibernate" || after.kind === "shutdown";
  const next = [queue?.next_start != null && t(`başlatma ${whenText(queue.next_start)}`, `start ${whenText(queue.next_start)}`), queue?.next_stop != null && t(`durdurma ${whenText(queue.next_stop)}`, `stop ${whenText(queue.next_stop)}`)].filter(Boolean).join(" · ");

  return (
    <Dialog title={queue ? t("Kuyruğu düzenle", "Edit queue") : t("Yeni kuyruk", "New queue")} onClose={onClose} className="max-w-md">
      <form onSubmit={save} className="grid gap-3">
        <div className="grid grid-cols-[1fr_auto] gap-3">
          <div>
            <label htmlFor={ids.name} className="mb-1 block text-xs font-medium">{t("Ad", "Name")}</label>
            <input id={ids.name} className={field} autoFocus value={name} onChange={(e) => setName(e.target.value)} placeholder={t("Gece indirmeleri", "Overnight downloads")} />
          </div>
          <div>
            <label htmlFor={ids.max} className="mb-1 block text-xs font-medium">{t("Aynı anda", "At a time")}</label>
            <input id={ids.max} className={`${field} w-20`} type="number" min={1} max={32} value={max} onChange={(e) => setMax(e.target.value)} />
          </div>
        </div>
        {queue?.kind === "sync" && <p className="text-xs text-muted-foreground">{t("Senkronizasyon kuyruğunda bitmiş indirmeler de listede kalır.", "Finished downloads also stay in the list in the Synchronization queue.")}</p>}

        <h3 className="mt-1 text-xs font-semibold tracking-wide text-muted-foreground uppercase">{t("Zamanlama", "Schedule")}</h3>
        <label htmlFor={ids.launch} className="flex items-center gap-2 text-sm">
          <input id={ids.launch} type="checkbox" checked={s.on_launch} onChange={(e) => setS({ ...s, on_launch: e.target.checked })} />
          {t("Akış açılınca başlat", "Start when Akış opens")}
        </label>
        <TriggerEditor label={t("Başlat", "Start")} value={s.start} fallback={3 * 60} onChange={(start) => setS({ ...s, start })} />
        <TriggerEditor label={t("Durdur", "Stop")} value={s.stop} fallback={7 * 60} onChange={(stop) => setS({ ...s, stop })} />
        {next && <p className="text-xs text-muted-foreground">{t("Sonraki", "Next")}: {next}</p>}
        {wakePlan && queue?.next_start != null && (() => {
          const armed = ownWakes.includes(wakePlan.when);
          // Windows: yönetici onayı yok, ama zamanlayıcı Akış açıkken yaşar (wake.rs).
          const elevated = wakePlan.requires_elevation;
          const at = whenText(queue.next_start - 60_000);
          return (
            <div className="grid gap-1.5 rounded-md border border-border px-2.5 py-2 text-xs">
              <div className="flex items-center gap-2">
                <div className="min-w-0 flex-1">
                  <div className="font-medium">{t("Uykudan uyandır", "Wake from sleep")}</div>
                  <div role="status" className="text-muted-foreground">
                    {armed
                      ? t(`Ayarlı: ${at} (başlamadan 1 dk önce).`, `Set: ${at} (1 min before start).`)
                      : elevated
                        ? t("Bilgisayar uykudaysa kuyruk başlamaz. Uyandırmayı ayarlamak sistemden yönetici onayı ister.", "The queue can't start while the computer sleeps. Setting a wake-up asks the system for administrator approval.")
                        : t("Bilgisayar uykudaysa kuyruk başlamaz. Akış açıkken (tepside de) uyandırır; Windows güç seçeneklerinde uyandırma zamanlayıcıları açık olmalı.", "The queue can't start while the computer sleeps. Akış wakes it while running (also from the tray); wake timers must be allowed in Windows power options.")}
                  </div>
                </div>
                <Button type="button" size="sm" variant="secondary" className="shrink-0" disabled={wakeBusy} onClick={() => void wake(!armed)}>
                  {armed ? t("Kaldır", "Remove") : elevated ? t("Ayarla…", "Set…") : t("Ayarla", "Set")}
                </Button>
              </div>
              {!armed && ownWakes.length > 0 && (
                <p className="text-muted-foreground">{t("Akış'ın önceden kurduğu uyandırma bunun yerine geçer.", "This replaces the wake-up Akış set earlier.")}</p>
              )}
              {wakeError && <p role="alert" className="text-destructive">{wakeError}</p>}
            </div>
          );
        })()}

        <div className="flex items-center gap-2 text-sm">
          <label htmlFor={ids.retries}>{t("Başarısız dosyayı", "Retry a failed file")}</label>
          <input id={ids.retries} type="number" min={0} max={10} className={cn(field, "h-8 w-16 text-xs")} value={s.retries} onChange={(e) => setS({ ...s, retries: Math.min(10, Math.max(0, Number(e.target.value) || 0)) })} />
          <span>{t("kez yeniden dene", "times")}</span>
        </div>
        <label htmlFor={ids.awake} className="flex items-start gap-2 text-sm">
          <input id={ids.awake} type="checkbox" className="mt-1" checked={s.keep_awake} onChange={(e) => setS({ ...s, keep_awake: e.target.checked })} />
          <span>
            {t("Kuyruk sürerken bilgisayar uyumasın", "Keep the computer awake while the queue runs")}
            <span className="block text-xs text-muted-foreground">{t("Ekran kapanabilir; kapağı kapatırsanız yine uyur.", "The display may turn off; the computer still sleeps if you close the lid.")}</span>
          </span>
        </label>

        <div className="grid grid-cols-[auto_1fr] items-center gap-2">
          <label htmlFor={ids.after} className="text-sm">{t("Kuyruk bitince", "When the queue finishes")}</label>
          <select
            id={ids.after}
            className={cn(field, "h-8 text-xs")}
            value={after.kind}
            onChange={(e) => {
              const kind = e.target.value as AfterQueue["kind"];
              setS({ ...s, when_done: kind === "open" ? { kind, path: "" } : ({ kind } as AfterQueue) });
            }}
          >
            {AFTER.filter((a) => a.kind !== "hibernate" || hibernate || after.kind === "hibernate").map((a) => (
              <option key={a.kind} value={a.kind}>{a.label}</option>
            ))}
          </select>
        </div>
        {after.kind === "open" && (
          <div>
            <label htmlFor={ids.path} className="mb-1 block text-xs font-medium">{t("Açılacak dosya", "File to open")} <span className="font-normal text-muted-foreground">{t("(tam yol)", "(full path)")}</span></label>
            <input id={ids.path} className={cn(field, "h-8 text-xs")} spellCheck={false} value={after.path} placeholder="/Users/…/script.command" onChange={(e) => setS({ ...s, when_done: { kind: "open", path: e.target.value } })} />
          </div>
        )}
        {countdown && <p className="text-xs text-muted-foreground">{t("Kuyruk bitince 60 saniyelik geri sayım çıkar; vazgeçebilirsiniz. Kuyrukta hiç indirme başlamadıysa yapılmaz.", "When the queue finishes, a 60-second countdown appears; you can cancel it. It does not run if no download in the queue started.")}</p>}

        <div aria-live="polite" className="min-h-5 text-sm">{error && <span role="alert" className="text-destructive">{error}</span>}</div>
        <div data-dialog-footer className="flex gap-2 py-2">
          {queue?.kind === "user" && (
            <Button type="button" variant="ghost" className="text-destructive" onClick={remove} title={t("İçindeki indirmeler ana kuyruğa geçer", "Its downloads move to the main queue")}>{t("Sil", "Delete")}</Button>
          )}
          <Button type="button" variant="ghost" className="ml-auto" onClick={onClose}>{t("Vazgeç", "Cancel")}</Button>
          <Button type="submit" disabled={!name.trim()}>{t("Kaydet", "Save")}</Button>
        </div>
      </form>
    </Dialog>
  );
}
