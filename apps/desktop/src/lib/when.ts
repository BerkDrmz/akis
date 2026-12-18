import { engine, emptySchedule, MAIN_QUEUE, type Queue } from "@/lib/engine";
import { locale, t } from "@/lib/i18n";

/**
 * "Ne zaman" seçimi (Sadeleştirme Aşama 3): dosya bilgisi ve toplu ekleme pencerelerinde
 * Şimdi / Bu gece / Saat seç… Arkasında kuyruk zamanlaması çalışır: seçilen saat için
 * "Saat 02:00" adlı bir kuyruk bulunur ya da açılır, başlatma tetikleyicisi o güne kurulur.
 */
export type When = { kind: "now" } | { kind: "tonight" } | { kind: "at"; time: string };

/** "Bu gece" saati: 02:00 (gece yarısından beri dakika). */
export const TONIGHT = 2 * 60;

const pad = (n: number) => String(n).padStart(2, "0");

/** "21:30" → 1290; geçersizse null. */
export function parseTime(s: string): number | null {
  const m = /^(\d{1,2}):(\d{2})$/.exec(s.trim());
  if (!m) return null;
  const h = Number(m[1]);
  const min = Number(m[2]);
  return h < 24 && min < 60 ? h * 60 + min : null;
}

/** Saatin bir sonraki gelişi: bugün henüz gelmediyse bugün, geldiyse yarın. */
export function nextAt(minutes: number, now = new Date()): Date {
  const d = new Date(now);
  d.setHours(Math.floor(minutes / 60), minutes % 60, 0, 0);
  if (d.getTime() <= now.getTime()) d.setDate(d.getDate() + 1);
  return d;
}

/** Seçimin başlama anı; "Şimdi" ya da geçersiz saat için null. */
export function whenDate(w: When, now = new Date()): Date | null {
  if (w.kind === "tonight") return nextAt(TONIGHT, now);
  if (w.kind === "at") {
    const m = parseTime(w.time);
    return m === null ? null : nextAt(m, now);
  }
  return null;
}

const hhmm = (d: Date) => `${pad(d.getHours())}:${pad(d.getMinutes())}`;
const ymd = (d: Date) => `${d.getFullYear()}-${pad(d.getMonth() + 1)}-${pad(d.getDate())}`;

/** "bugün 21:30" / "yarın 02:00" (Türkçe ek sorunu olmasın diye yalnızca gün ve saat). */
export function dayTime(d: Date, now = new Date()): string {
  const today = ymd(now) === ymd(d);
  return today ? t(`bugün ${hhmm(d)}`, `today ${hhmm(d)}`) : t(`yarın ${hhmm(d)}`, `tomorrow ${hhmm(d)}`);
}

/** Bu saat için kullanılan kuyruğun adı. */
export const scheduledQueueName = (d: Date) => t(`Saat ${hhmm(d)}`, `At ${hhmm(d)}`);

/**
 * `at` anında başlayacak kuyruğu döndürür. Aynı gün ve saate kurulu bir kuyruk varsa o; yoksa
 * aynı adlı ve başka bir güne bekleyen işi olmayan kuyruk o güne kurulur; o da yoksa yeni kuyruk
 * açılır (aynı anda indirme sayısı Ana kuyruktan alınır). Kuyruğun diğer ayarlarına dokunulmaz.
 */
export async function scheduledQueue(queues: Queue[], at: Date): Promise<Queue> {
  const minutes = at.getHours() * 60 + at.getMinutes();
  const date = ymd(at);
  const today = ymd(new Date());
  const user = queues.filter((q) => q.kind === "user");
  const same = user.find((q) => q.schedule.start?.at === minutes && q.schedule.start.repeat.kind === "once" && q.schedule.start.repeat.date === date);
  if (same) return same;
  const name = scheduledQueueName(at);
  const named = user.find((q) => {
    if (q.name !== name) return false;
    const s = q.schedule.start;
    // Başka bir güne kurulu, henüz gelmemiş tetikleyici bozulmasın (o günün indirmeleri bekliyor).
    return !s || (s.repeat.kind === "once" && s.repeat.date <= today);
  });
  const start = { at: minutes, repeat: { kind: "once" as const, date } };
  if (named) return engine.setQueueSchedule(named.id, { ...named.schedule, start });
  let unique = name;
  for (let i = 2; user.some((q) => q.name === unique); i++) unique = `${name} (${i})`;
  const main = queues.find((q) => q.id === MAIN_QUEUE);
  const q = await engine.createQueue(unique, main?.max_active ?? 3);
  return engine.setQueueSchedule(q.id, { ...emptySchedule(), start });
}

/** Saat kutusunun varsayılanı: bir sonraki tam saat. */
export function defaultTime(now = new Date()): string {
  return `${pad((now.getHours() + 1) % 24)}:00`;
}

/** Ekran okuyucu ve ipuçları için tam tarih ("18 Aralık Cuma 02:00"). */
export function longWhen(d: Date): string {
  return d.toLocaleString(locale(), { weekday: "long", day: "numeric", month: "long", hour: "2-digit", minute: "2-digit" });
}
