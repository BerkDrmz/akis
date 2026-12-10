import { useSyncExternalStore } from "react";
import { engine, type RenderInfo } from "@/lib/engine";
import { t } from "@/lib/i18n";

/**
 * Çizim (P08). Yazılımsal çizimde saydamlık bulanıklığı ve canlandırmalar her karede işlemciye
 * yük bindirir; "hafif" kipte kapatılır (`html[data-hafif]`, Motion'da azaltılmış hareket).
 *
 * macOS dışında WebView'in kullandığı çizici WebGL'den okunur: grafik kartı olmayan Windows'ta
 * WebView2 "Microsoft Basic Render Driver" / SwiftShader, Linux'ta llvmpipe bildirir.
 */

const mac = typeof navigator !== "undefined" && navigator.platform.includes("Mac");
const SOFTWARE = /swiftshader|llvmpipe|softpipe|basic render|software|warp/i;

let light = false;
let info: RenderInfo | null = null;
let probed: { name: string; software: boolean } | null = null;
const subs = new Set<() => void>();

function publish() {
  // macOS'ta yalnızca efektler değişir: kayıtlı tercih hemen geçerli olur.
  const next = !!info && (info.can_disable ? info.software || !info.hardware || probed?.software === true : !info.hardware);
  if (next !== light) {
    light = next;
    document.documentElement.toggleAttribute("data-hafif", light);
  }
  subs.forEach((f) => f());
}

function subscribe(f: () => void) {
  subs.add(f);
  return () => void subs.delete(f);
}

/** Hafif efekt kipi açık mı. */
export function useLightEffects(): boolean {
  return useSyncExternalStore(subscribe, () => light);
}

/** Çizim bilgisi (ayar satırı için). */
export function useRenderInfo(): [RenderInfo | null, { name: string; software: boolean } | null] {
  useSyncExternalStore(subscribe, () => info);
  return [info, probed];
}

export function setRenderInfo(next: RenderInfo) {
  info = next;
  publish();
}

/** WebView'in çizicisi; WebGL yoksa grafik hızlandırma da yoktur. */
function probe(): { name: string; software: boolean } {
  try {
    const gl = document.createElement("canvas").getContext("webgl", { failIfMajorPerformanceCaveat: false });
    if (!gl) return { name: t("WebGL yok", "No WebGL"), software: true };
    const ext = gl.getExtension("WEBGL_debug_renderer_info");
    const name = String(gl.getParameter(ext ? ext.UNMASKED_RENDERER_WEBGL : gl.RENDERER) ?? "");
    gl.getExtension("WEBGL_lose_context")?.loseContext();
    return { name, software: SOFTWARE.test(name) };
  } catch {
    return { name: t("WebGL yok", "No WebGL"), software: true };
  }
}

/**
 * Ana pencerede arayüz ilk kez çizilince: arka uç açılışı başarılı sayar. Çizici, açılışı
 * yavaşlatmasın diye biraz sonra okunur.
 */
export function startRender() {
  engine.renderReady().then(setRenderInfo).catch(() => {});
  if (mac) return;
  window.setTimeout(() => {
    probed = probe();
    engine
      .renderReady(probed.name, probed.software)
      .then(setRenderInfo)
      .catch(() => {});
  }, 2000);
}

/** Yan pencereler (panel): yalnızca kipi uygular. */
export function followRender() {
  engine.renderInfo().then(setRenderInfo).catch(() => {});
}
