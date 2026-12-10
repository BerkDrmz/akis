import { useEffect, useState } from "react";
import { engine, errorText, type ServerLocation } from "@/lib/engine";
import { locale, t } from "@/lib/i18n";

/** Aynı indirme için 5 dakika içinde yeniden ölçülmez (seçim değiştikçe sunucu yoklanmasın). */
const cache = new Map<string, { at: number; loc: ServerLocation }>();
const TTL = 5 * 60_000;

let names: Intl.DisplayNames | null = null;
/** "DE" → "Almanya". */
export function countryName(code: string): string {
  try {
    names ??= new Intl.DisplayNames([locale()], { type: "region" });
    return names.of(code) ?? code;
  } catch {
    return code;
  }
}

/** "DE" → bayrak (bölge gösterge harfleri). */
export const flagOf = (code: string) => String.fromCodePoint(...[...code.toUpperCase()].map((c) => 0x1f1e6 + c.charCodeAt(0) - 65));

const DISTANCE = { local: t("yerel ağ", "local network"), near: t("yakın", "near"), medium: t("orta", "medium"), far: t("uzak", "far") } as const;

function distanceText(l: ServerLocation): string {
  const d = l.distance ? DISTANCE[l.distance] : null;
  if (l.rtt_ms === null) return d ? `${d}, ${t("süre ölçülemedi", "latency unavailable")}` : t("süre ölçülemedi", "latency unavailable");
  return `${d ?? "?"} (${l.rtt_ms} ms)`;
}

/** Tek satırlık özet ve bayrak. CDN'de ülke şirketin kayıt yeri olduğundan gösterilmez. */
export function describe(l: ServerLocation): { flag: string | null; text: string } {
  const place = l.country ? countryName(l.country) : null;
  if (l.proxy) return { flag: l.country, text: [t("Proxy üzerinden", "Via proxy"), place, distanceText(l)].filter(Boolean).join(" · ") };
  if (l.distance === "local") return { flag: null, text: l.rtt_ms === null ? t("Yerel ağ", "Local network") : `${t("Yerel ağ", "Local network")} (${l.rtt_ms} ms)` };
  if (l.cdn) return { flag: null, text: `${l.cdn} CDN · ${distanceText(l)}` };
  return { flag: l.country, text: `${place ?? t("Bilinmiyor", "Unknown")} · ${distanceText(l)}` };
}

type State = { loc: ServerLocation } | { error: string } | null;

/** Sunucunun yeri (C03): ülke ve bayrak, yakın / orta / uzak, yerel ağ, proxy, CDN. */
export function ServerPlace({ id, url }: { id: number; url: string }) {
  const key = `${id} ${url}`;
  const fresh = () => {
    const c = cache.get(key);
    return c && Date.now() - c.at < TTL ? { loc: c.loc } : null;
  };
  const [state, setState] = useState<State>(fresh);

  useEffect(() => {
    const hit = fresh();
    setState(hit);
    if (hit) return;
    let live = true;
    engine.serverLocation(id).then(
      (loc) => {
        cache.set(key, { at: Date.now(), loc });
        if (live) setState({ loc });
      },
      (e) => live && setState({ error: errorText(e) }),
    );
    return () => {
      live = false;
    };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [key]);

  if (!state) return <span className="text-muted-foreground">{t("Ölçülüyor…", "Measuring…")}</span>;
  if ("error" in state) return <span className="text-muted-foreground" title={state.error}>{t("Bulunamadı", "Not found")}</span>;
  const { loc } = state;
  const { flag, text } = describe(loc);
  const detail = [
    loc.proxy ? `${t("Proxy", "Proxy")}: ${loc.proxy}` : null,
    loc.ip ? `${t("Adres", "Address")}: ${loc.ip}` : null,
    loc.cdn && loc.country ? t(`Adres bloğunun kayıtlı olduğu ülke: ${countryName(loc.country)}`, `Country the address block is registered in: ${countryName(loc.country)}`) : null,
    t("Konum verisi: IP Geolocation by DB-IP", "Location data: IP Geolocation by DB-IP"),
  ].filter(Boolean);
  return (
    <span className="inline-flex min-w-0 items-baseline gap-1" title={detail.join("\n")}>
      {flag && <span aria-hidden>{flagOf(flag)}</span>}
      <span className="min-w-0 break-words">{text}</span>
    </span>
  );
}
