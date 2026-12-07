import { useSyncExternalStore } from "react";
import { engine, type ErrorCode, type Explanation } from "@/lib/engine";

/**
 * Hata açıklamaları (§13 madde 10). Metinler çekirdekte; açılışta bir kez alınır ve koddan
 * açıklamaya eşlenir. Liste ve panel aynı tablodan okur.
 */
let table = new Map<ErrorCode, Explanation>();
const subs = new Set<() => void>();

export async function loadExplanations() {
  const list = await engine.explanations();
  table = new Map(list.map((x) => [x.code, x]));
  subs.forEach((f) => f());
}

export const explanationOf = (code: ErrorCode | null | undefined): Explanation | null => (code ? (table.get(code) ?? null) : null);

/** Tablo yüklenince yeniden çizilsin diye. */
export function useExplanations() {
  return useSyncExternalStore(
    (f) => {
      subs.add(f);
      return () => subs.delete(f);
    },
    () => table,
  );
}
