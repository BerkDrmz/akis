import type { ErrorCode } from "@/lib/engine";

/** Rehberler: sorun giderme (P09) ve kullanım kılavuzu (P12). */
export type HelpDoc = "sorun" | "kilavuz";
/** `heading`: konudaki `###` başlığı; verilirse yardım oraya kayar ve onu kısa süre vurgular. */
export type HelpOpen = { doc: HelpDoc; topic: string | null; heading?: string };

/** Rehberi herhangi bir yerden açar (App dinler). */
const EVENT = "akis:sorun-giderme";

export function openHelp(topic?: string, doc: HelpDoc = "sorun") {
  window.dispatchEvent(new CustomEvent<HelpOpen>(EVENT, { detail: { doc, topic: topic ?? null } }));
}

export function onOpenHelp(f: (h: HelpOpen) => void) {
  const h = (e: Event) => f((e as CustomEvent<HelpOpen>).detail);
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
    case "video_tool":
    case "video_login":
    case "video_unavailable":
    case "video_unsupported":
    case "video_failed":
      return "video";
    case "gallery_tool":
    case "gallery_login":
    case "gallery_empty":
    case "gallery_partial":
    case "gallery_failed":
      return "galeri";
    default:
      return "hata";
  }
}
