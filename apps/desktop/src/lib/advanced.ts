import { engine } from "@/lib/engine";
import { pluginsApi, syncApi } from "@/lib/engineExtra";

/**
 * Sadeleştirme Aşama 5: gelişmiş özellikler. "Gelişmiş özellikleri göster" kapalıyken menülerde,
 * ⌘K paletinde ve Ayarlar'da görünmezler; ama kullanılan bir özellik (ör. eklenmiş bir torrent,
 * açık API) kapalıyken de görünür. Yalnızca arayüz sadeleşir; açık olan her şey çalışmayı sürdürür.
 */
export type AdvancedFeature = "torrent" | "automation" | "remote" | "pipeline" | "plugins" | "sync" | "stats" | "servermap";

export const ADVANCED_FEATURES: AdvancedFeature[] = ["torrent", "automation", "remote", "pipeline", "plugins", "sync", "stats", "servermap"];

/** Ayarlar sayfasının özelliği; gelişmiş olmayan sayfalar burada yok. */
export const PAGE_FEATURE: { [page: string]: AdvancedFeature } = {
  automation: "automation",
  remote: "remote",
  pipeline: "pipeline",
  plugins: "plugins",
  sync: "sync",
  stats: "stats",
  servermap: "servermap",
};

/** ⌘K komutunun özelliği. */
export const COMMAND_FEATURE: { [id: string]: AdvancedFeature } = {
  torrent: "torrent",
  stats: "stats",
  pipeline: "pipeline",
  remote: "remote",
  automation: "automation",
  "encrypted-sync": "sync",
  "server-map-3d": "servermap",
  "wasm-plugins": "plugins",
};

const ok = <T>(p: Promise<T>) => p.then((v): T | null => v).catch(() => null);

/**
 * Bu makinede kullanılan gelişmiş özellikler. Yalnızca okuyan durum çağrıları; biri hata verirse
 * o özellik kullanılmıyor sayılır (gizli kalır, çalışmasına dokunulmaz).
 * İstatistikler ve sunucu haritası yalnızca görünümdür; "kullanılmış" sayılmazlar.
 */
export async function advancedInUse(): Promise<Set<AdvancedFeature>> {
  const [torrents, rss, torrentCfg, auto, remote, pipeline, plug, syncStatus] = await Promise.all([
    ok(engine.torrentList()),
    ok(engine.torrentRssState()),
    ok(engine.torrentSettings()),
    // automationStatus değil: o jetonları anahtar zincirinden okur, yoksa üretip yazar; açılışta
    // macOS erişim sorusu çıkarır ve yeni kurulumda gereksiz sır yaratırdı.
    ok(engine.automationInUse()),
    ok(engine.remoteInUse()), // remoteStatus değil: o da sunucu anahtarını anahtar zincirinden okur
    ok(engine.pipelineState()),
    ok(pluginsApi.snapshot()),
    ok(syncApi.status()),
  ]);
  const used = new Set<AdvancedFeature>();
  if ((torrents?.length ?? 0) > 0 || (rss?.feeds.length ?? 0) > 0 || torrentCfg?.watch_dir) used.add("torrent");
  if (auto) used.add("automation");
  if (remote) used.add("remote");
  if (pipeline && (pipeline.rules.length > 0 || pipeline.channels.length > 0 || pipeline.antivirus.enabled)) used.add("pipeline");
  if ((plug?.installed.length ?? 0) > 0) used.add("plugins");
  if (syncStatus && (syncStatus.last_exported_at > 0 || syncStatus.last_applied_at > 0)) used.add("sync");
  return used;
}

/** Tercih başka bir pencereden değişince (Genel sayfası, "Göster" düğmesi) haber verir. */
const EVENT = "akis:gelismis";

export function announceShowAdvanced(on: boolean) {
  window.dispatchEvent(new CustomEvent<boolean>(EVENT, { detail: on }));
}

export function onShowAdvanced(f: (on: boolean) => void) {
  const h = (e: Event) => f((e as CustomEvent<boolean>).detail);
  window.addEventListener(EVENT, h);
  return () => window.removeEventListener(EVENT, h);
}

/** Gelişmiş görünümü açar ya da sade görünüme döner (menüler, Ayarlar, ⌘K). */
export async function showAdvanced(on = true) {
  const p = await engine.getPreferences();
  if (p.show_advanced !== on) await engine.setPreferences({ ...p, show_advanced: on });
  announceShowAdvanced(on);
}
