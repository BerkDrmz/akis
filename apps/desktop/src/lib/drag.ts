import { engine } from "@/lib/engine";

/**
 * Listeden dışarı sürükleme (B08). Sürükleme sistemin kendi sürüklemesidir (Finder, Gezgin,
 * masaüstü, e-posta dosyayı alır); pencereye geri bırakılırsa "dosya bırakıldı" olayı gelir,
 * onu ekleme sanmamak için sürüklenen kimlikler sürerken tutulur.
 */
let outgoing: number[] | null = null;

/** Sürüklenmekte olan indirmeler; sürükleme yoksa `null`. */
export const draggingOut = () => outgoing;

export function dragOut(ids: number[]): Promise<number> {
  outgoing = ids;
  return engine.dragOut(ids).catch((e) => {
    outgoing = null;
    throw e;
  });
}

/** Sistem sürüklemeyi bitirdi; pencerenin bırakma olayı biraz sonra da gelebilir. */
export function dragOutEnded() {
  setTimeout(() => (outgoing = null), 400);
}
