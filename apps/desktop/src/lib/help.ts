import type { ErrorCode } from "@/lib/engine";

/** Sorun giderme rehberini herhangi bir yerden açar (App dinler). */
const EVENT = "akis:sorun-giderme";

export function openHelp(topic?: string) {
  window.dispatchEvent(new CustomEvent(EVENT, { detail: topic ?? null }));
}

export function onOpenHelp(f: (topic: string | null) => void) {
  const h = (e: Event) => f((e as CustomEvent<string | null>).detail);
  window.addEventListener(EVENT, h);
  return () => window.removeEventListener(EVENT, h);
}

/** Hata kodunun rehberdeki konusu. */
export function topicFor(code: ErrorCode): string {
  switch (code) {
    case "cert":
    case "cert_time":
      return "sertifika";
    case "checksum":
      return "hasarli";
    case "changed":
    case "bad_range":
    case "link_expired":
    case "link_mismatch":
      return "bastan";
    case "stalled":
    case "timeout":
    case "rate_limited":
      return "yavas";
    default:
      return "hata";
  }
}
