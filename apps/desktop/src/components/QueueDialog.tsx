import { useEffect, useId, useState } from "react";
import { Button } from "@/components/ui/button";
import { Dialog, field } from "@/components/ui/dialog";
import { emptySchedule, engine, errorText, type AfterQueue, type Queue, type Repeat, type Schedule, type Trigger } from "@/lib/engine";
import { cn } from "@/lib/utils";

const DAYS = ["Pzt", "Sal", "Çar", "Per", "Cum", "Cmt", "Paz"];
const DAY_NAMES = ["Pazartesi", "Salı", "Çarşamba", "Perşembe", "Cuma", "Cumartesi", "Pazar"];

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
  return d.toLocaleString("tr-TR", { weekday: "short", day: "numeric", month: "short", hour: "2-digit", minute: "2-digit" });
}

const AFTER: { kind: AfterQueue["kind"]; label: string }[] = [
  { kind: "nothing", label: "Hiçbir şey yapma" },
  { kind: "open", label: "Bir dosya aç" },
  { kind: "quit", label: "Akış'tan çık" },
  { kind: "sleep", label: "Bilgisayarı uyut" },
  { kind: "hibernate", label: "Hazırda beklet" },
  { kind: "shutdown", label: "Bilgisayarı kapat" },
];

function TriggerEditor({ label, value, fallback, onChange }: { label: string; value: Trigger | null; fallback: number; onChange: (t: Trigger | null) => void }) {
  const ids = { on: useId(), time: useId(), repeat: useId(), date: useId() };
  const t = value;
  const setRepeat = (kind: Repeat["kind"]) => {
    if (!t) return;
    const repeat: Repeat = kind === "once" ? { kind, date: today() } : kind === "days" ? { kind, days: [1, 2, 3, 4, 5] } : { kind };
    onChange({ ...t, repeat });
  };
  return (
    <fieldset className="grid gap-2 rounded-md border border-border p-3">
      <legend className="sr-only">{label}</legend>
      <div className="flex flex-wrap items-center gap-2">
        <label htmlFor={ids.on} className="flex items-center gap-2 text-sm">
          <input id={ids.on} type="checkbox" checked={!!t} onChange={(e) => onChange(e.target.checked ? { at: fallback, repeat: { kind: "daily" } } : null)} />
          {label}
        </label>
        {t && (
          <>
            <label htmlFor={ids.time} className="sr-only">{label} saati</label>
            <input id={ids.time} type="time" className={cn(field, "h-8 w-28 text-xs")} value={toClock(t.at)} onChange={(e) => onChange({ ...t, at: fromClock(e.target.value) })} />
            <label htmlFor={ids.repeat} className="sr-only">{label} tekrarı</label>
            <select id={ids.repeat} className={cn(field, "h-8 w-auto text-xs")} value={t.repeat.kind} onChange={(e) => setRepeat(e.target.value as Repeat["kind"])}>
              <option value="daily">Her gün</option>
              <option value="days">Seçili günler</option>
              <option value="once">Bir kez</option>
            </select>
          </>
        )}
      </div>
      {t?.repeat.kind === "once" && (
        <div className="flex items-center gap-2">
          <label htmlFor={ids.date} className="text-xs text-muted-foreground">Tarih</label>
          <input id={ids.date} type="date" className={cn(field, "h-8 w-40 text-xs")} value={t.repeat.date} onChange={(e) => onChange({ ...t, repeat: { kind: "once", date: e.target.value } })} />
        </div>
      )}
      {t?.repeat.kind === "days" && (
        <div role="group" aria-label={`${label} günleri`} className="flex flex-wrap gap-1">
          {DAYS.map((d, i) => {
            const day = i + 1;
            const days = t.repeat.kind === "days" ? t.repeat.days : [];
            const on = days.includes(day);
            return (
              <button
                key={d}
                type="button"
                aria-pressed={on}
                aria-label={DAY_NAMES[i]}
                className={cn("h-7 min-w-10 rounded-md border px-2 text-xs", on ? "border-primary bg-primary text-primary-foreground" : "border-border hover:bg-accent")}
                onClick={() => onChange({ ...t, repeat: { kind: "days", days: on ? days.filter((x) => x !== day) : [...days, day].sort() } })}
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
  const [error, setError] = useState<string | null>(null);
  const ids = { name: useId(), max: useId(), launch: useId(), retries: useId(), awake: useId(), after: useId(), path: useId() };
  useEffect(() => {
    engine.canHibernate().then(setHibernate);
  }, []);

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
  const next = [queue?.next_start != null && `başlatma ${whenText(queue.next_start)}`, queue?.next_stop != null && `durdurma ${whenText(queue.next_stop)}`].filter(Boolean).join(" · ");

  return (
    <Dialog title={queue ? "Kuyruğu düzenle" : "Yeni kuyruk"} onClose={onClose} className="max-w-md">
      <form onSubmit={save} className="grid gap-3">
        <div className="grid grid-cols-[1fr_auto] gap-3">
          <div>
            <label htmlFor={ids.name} className="mb-1 block text-xs font-medium">Ad</label>
            <input id={ids.name} className={field} autoFocus value={name} onChange={(e) => setName(e.target.value)} placeholder="Gece indirmeleri" />
          </div>
          <div>
            <label htmlFor={ids.max} className="mb-1 block text-xs font-medium">Aynı anda</label>
            <input id={ids.max} className={`${field} w-20`} type="number" min={1} max={32} value={max} onChange={(e) => setMax(e.target.value)} />
          </div>
        </div>
        {queue?.kind === "sync" && <p className="text-xs text-muted-foreground">Senkronizasyon kuyruğunda bitmiş indirmeler de listede kalır.</p>}

        <h3 className="mt-1 text-xs font-semibold tracking-wide text-muted-foreground uppercase">Zamanlama</h3>
        <label htmlFor={ids.launch} className="flex items-center gap-2 text-sm">
          <input id={ids.launch} type="checkbox" checked={s.on_launch} onChange={(e) => setS({ ...s, on_launch: e.target.checked })} />
          Akış açılınca başlat
        </label>
        <TriggerEditor label="Başlat" value={s.start} fallback={3 * 60} onChange={(start) => setS({ ...s, start })} />
        <TriggerEditor label="Durdur" value={s.stop} fallback={7 * 60} onChange={(stop) => setS({ ...s, stop })} />
        {next && <p className="text-xs text-muted-foreground">Sonraki: {next}</p>}

        <div className="flex items-center gap-2 text-sm">
          <label htmlFor={ids.retries}>Başarısız dosyayı</label>
          <input id={ids.retries} type="number" min={0} max={10} className={cn(field, "h-8 w-16 text-xs")} value={s.retries} onChange={(e) => setS({ ...s, retries: Math.min(10, Math.max(0, Number(e.target.value) || 0)) })} />
          <span>kez yeniden dene</span>
        </div>
        <label htmlFor={ids.awake} className="flex items-start gap-2 text-sm">
          <input id={ids.awake} type="checkbox" className="mt-1" checked={s.keep_awake} onChange={(e) => setS({ ...s, keep_awake: e.target.checked })} />
          <span>
            Kuyruk sürerken bilgisayar uyumasın
            <span className="block text-xs text-muted-foreground">Ekran kapanabilir; kapağı kapatırsan yine uyur.</span>
          </span>
        </label>

        <div className="grid grid-cols-[auto_1fr] items-center gap-2">
          <label htmlFor={ids.after} className="text-sm">Kuyruk bitince</label>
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
            <label htmlFor={ids.path} className="mb-1 block text-xs font-medium">Açılacak dosya <span className="font-normal text-muted-foreground">(tam yol)</span></label>
            <input id={ids.path} className={cn(field, "h-8 text-xs")} spellCheck={false} value={after.path} placeholder="/Users/…/script.command" onChange={(e) => setS({ ...s, when_done: { kind: "open", path: e.target.value } })} />
          </div>
        )}
        {countdown && <p className="text-xs text-muted-foreground">Kuyruk bitince 60 saniyelik geri sayım çıkar; vazgeçebilirsin. Kuyrukta hiç indirme başlamadıysa yapılmaz.</p>}

        <div aria-live="polite" className="min-h-5 text-sm">{error && <span role="alert" className="text-destructive">{error}</span>}</div>
        <div className="flex gap-2">
          {queue?.kind === "user" && (
            <Button type="button" variant="ghost" className="text-destructive" onClick={remove} title="İçindeki indirmeler ana kuyruğa geçer">Sil</Button>
          )}
          <Button type="button" variant="ghost" className="ml-auto" onClick={onClose}>Vazgeç</Button>
          <Button type="submit" disabled={!name.trim()}>Kaydet</Button>
        </div>
      </form>
    </Dialog>
  );
}
