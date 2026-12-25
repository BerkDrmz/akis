import type { EngineEvent } from "@/lib/engine";

type Progress = Extract<EngineEvent, { kind: "progress" }>;

/** İki çizim arasındaki en kısa süre. */
export const DRAW_EVERY = 1000;

/**
 * İlerleme olaylarını toplar: indirme başına yalnızca sonuncusu kalır, `apply` en çok `DRAW_EVERY`
 * ms'de bir çağrılır. Pencere gizliyken (küçültülmüş, örtülü) hiç çağrılmaz; görününce bir kez.
 */
export function progressBatch(apply: (batch: Map<number, Progress>) => void) {
  let batch = new Map<number, Progress>();
  let last = 0;
  let timer: ReturnType<typeof setTimeout> | null = null;
  const flush = () => {
    timer = null;
    if (!batch.size || document.hidden) return;
    const b = batch;
    batch = new Map();
    last = performance.now();
    apply(b);
  };
  const plan = () => {
    if (timer === null && !document.hidden && batch.size) timer = setTimeout(flush, Math.max(0, last + DRAW_EVERY - performance.now()));
  };
  document.addEventListener("visibilitychange", plan);
  return {
    push(e: Progress) {
      batch.set(e.id, e);
      plan();
    },
    /** Bu indirmenin bekleyen ilerlemesi artık geçersiz (bitti, durdu). */
    drop(id: number) {
      batch.delete(id);
    },
    stop() {
      if (timer !== null) clearTimeout(timer);
      document.removeEventListener("visibilitychange", plan);
    },
  };
}
